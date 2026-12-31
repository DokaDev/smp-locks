// SPDX-License-Identifier: GPL-2.0-or-later
//! The memory that the rules of the language allow: every write stays, in the order of its word, and
//! each flow has a view, which says how far it has seen each word. A read gets any write from there on,
//! a write goes anywhere behind it.
//!
//! The rules are those of N4861, which the language has taken over. Release and acquire hand on views.
//! For the sequentially consistent operations see `single.rs`.
//!
//! Left out: reads that get their value from a write that comes later. No order of steps shows them.
//!
//! An interrupt counts as a part of the program of its CPU, at the point where it has come: it sees
//! what that has written, and the other way round afterwards. The rules of the language promise that to
//! nobody. Only for plain words nothing is taken for granted: there the interrupt is somebody else, and
//! something has to order them, interrupts that were off for example. So that the compiler moves an
//! access past the point where the interrupt comes is not shown either.

use std::sync::atomic::Ordering::{self, SeqCst};

use crate::flows::{Op, What};
use crate::hash::Hasher;
use crate::model::{
    ALL_KNOWN, FLOWS, Known, Model, PLAINS, Refused, Rounds, Start, WORDS, access, acquires,
    forget_access, join_known, releases,
};
use crate::single::Single;

/// What has happened before a point in a flow.
#[derive(Clone, Copy)]
pub struct View {
    /// For each word 2 * the last write that is known, + 1 if a read of it is known too.
    pub at: [u8; WORDS],
    known: Known,
    /// Sequentially consistent fences, bits.
    pub fences: u64,
    /// All sequentially consistent operations that "strongly happen before" the next one, bits.
    pub strongly: u64,
}

impl View {
    const NOTHING: Self = Self {
        at: [0; WORDS],
        known: [0; PLAINS],
        fences: 0,
        strongly: 0,
    };

    fn join(&mut self, other: &Self) {
        for (at, other) in self.at.iter_mut().zip(&other.at) {
            *at = (*at).max(*other);
        }
        join_known(&mut self.known, &other.known);
        self.fences |= other.fences;
        self.strongly |= other.strongly;
    }

    fn see(&mut self, word: usize, at: u8) {
        self.at[word] = self.at[word].max(at);
    }
}

#[derive(Clone, Copy)]
struct Write {
    value: usize,
    /// What a flow learns that reads it with acquire.
    view: View,
    /// It belongs to an operation that has read the write before it: nothing comes in between.
    attached: bool,
}

pub struct Views {
    /// Of all words, one word after the other.
    writes: Vec<Write>,
    /// Where the writes of each word begin, and the end.
    begins: Vec<usize>,
    plains: Vec<usize>,
    now: Vec<View>,
    /// What an acquire fence would add. Kept only if there are fences, like the next one.
    acquired: Vec<View>,
    /// What was known at the last release fence.
    released: Vec<View>,
    rounds: Rounds,
    handed_on: Vec<View>,
    /// Bits.
    ended: u8,
    single: Option<Single>,
    cpus: Vec<usize>,
}

impl Clone for Views {
    fn clone(&self) -> Self {
        Self {
            writes: self.writes.clone(),
            begins: self.begins.clone(),
            plains: self.plains.clone(),
            now: self.now.clone(),
            acquired: self.acquired.clone(),
            released: self.released.clone(),
            rounds: self.rounds.clone(),
            handed_on: self.handed_on.clone(),
            ended: self.ended,
            single: self.single.clone(),
            cpus: self.cpus.clone(),
        }
    }

    fn clone_from(&mut self, other: &Self) {
        self.writes.clone_from(&other.writes);
        self.begins.clone_from(&other.begins);
        self.plains.clone_from(&other.plains);
        self.now.clone_from(&other.now);
        self.acquired.clone_from(&other.acquired);
        self.released.clone_from(&other.released);
        self.rounds.clone_from(&other.rounds);
        self.handed_on.clone_from(&other.handed_on);
        self.ended = other.ended;
        self.single.clone_from(&other.single);
        self.cpus.clone_from(&other.cpus);
    }
}

impl Views {
    fn count(&self, word: usize) -> usize {
        self.begins[word + 1] - self.begins[word]
    }

    /// The last write of the word that the flow knows.
    fn position(&self, flow: usize, word: usize) -> usize {
        usize::from(self.now[flow].at[word] / 2)
    }

    fn write_at(&self, word: usize, position: usize) -> &Write {
        &self.writes[self.begins[word] + position]
    }

    /// Whether the next write belongs to an operation that has read this one.
    fn taken(&self, word: usize, position: usize) -> bool {
        position + 1 < self.count(word) && self.write_at(word, position + 1).attached
    }

    fn all_views(&mut self) -> impl Iterator<Item = &mut View> {
        let flows = self.now.iter_mut().chain(&mut self.acquired);
        let flows = flows.chain(&mut self.released).chain(&mut self.handed_on);
        flows.chain(self.writes.iter_mut().map(|write| &mut write.view))
    }

    /// The flow has read this write.
    fn learn(&mut self, flow: usize, word: usize, position: usize, order: Ordering) {
        let view = self.write_at(word, position).view;
        let at = 2 * position as u8 + u8::from(self.single.is_some());
        self.now[flow].see(word, at);
        if acquires(order) {
            self.now[flow].join(&view);
        }
        if let Some(acquired) = self.acquired.get_mut(flow) {
            acquired.see(word, at);
            acquired.join(&view);
        }
    }

    /// An access takes its place in the single order. `from` and `to` say what follows it in the
    /// order of the word, and what it follows, in the numbers of `View::at`.
    fn order(
        &mut self,
        flow: usize,
        word: usize,
        [from, to]: [usize; 2],
        order: Ordering,
        strongly: u64,
    ) -> Result<(), Refused> {
        let Some(single) = &mut self.single else {
            return Ok(());
        };
        let fences = self.now[flow].fences;
        let event = (order == SeqCst).then(|| single.next(flow)).transpose()?;
        single.access(event, word, [from as u8, to as u8], fences, strongly)?;
        if let Some(event) = event {
            self.now[flow].strongly |= 1 << event;
            if let Some(acquired) = self.acquired.get_mut(flow) {
                acquired.strongly |= 1 << event;
            }
        }
        Ok(())
    }

    fn read(
        &mut self,
        flow: usize,
        word: usize,
        position: usize,
        order: Ordering,
    ) -> Result<usize, Refused> {
        let strongly = self.now[flow].strongly;
        self.learn(flow, word, position, order);
        let at = 2 * position + 1;
        self.order(flow, word, [at, at], order, strongly)?;
        let value = self.write_at(word, position).value;
        self.rounds.saw(flow, word, value);
        Ok(value)
    }

    /// The new write comes behind the one at `position`, which the operation has read or not.
    fn write(
        &mut self,
        flow: usize,
        word: usize,
        position: usize,
        value: usize,
        order: Ordering,
        reads: bool,
    ) -> Result<(), Refused> {
        if self.taken(word, position) {
            return Err(Refused::Impossible);
        }
        let strongly = self.now[flow].strongly;
        let before = *self.write_at(word, position);
        if reads {
            self.learn(flow, word, position, order);
        }
        let new = position + 1;
        if self.count(word) == 100 {
            return Err(Refused::TooMany);
        }
        let at = 2 * new as u8;
        for view in self.all_views() {
            if view.at[word] >= at {
                view.at[word] += 2;
            }
        }
        if let Some(single) = &mut self.single {
            single.moved(word, at);
        }
        self.now[flow].see(word, at);
        if let Some(acquired) = self.acquired.get_mut(flow) {
            acquired.see(word, at);
        }
        let mut view = if releases(order) {
            self.now[flow]
        } else {
            self.released.get(flow).copied().unwrap_or(View::NOTHING)
        };
        if reads {
            view.join(&before.view);
        }
        view.at[word] = at;
        self.writes.insert(
            self.begins[word] + new,
            Write {
                value,
                view,
                attached: reads,
            },
        );
        for begin in &mut self.begins[word + 1..] {
            *begin += 1;
        }
        self.rounds.new_round(flow);
        if reads && before.value == value {
            self.rounds.saw(flow, word, value);
        }
        let from = if reads { 2 * position + 1 } else { 2 * new };
        self.order(flow, word, [from, 2 * new], order, strongly)
    }

    fn fence(&mut self, flow: usize, order: Ordering) -> Result<(), Refused> {
        let strongly = self.now[flow].strongly;
        if acquires(order) {
            self.now[flow] = self.acquired[flow];
        }
        let mut event = 0;
        if let (SeqCst, Some(single)) = (order, &mut self.single) {
            let number = single.next(flow)?;
            single.fence(number, &self.now[flow].at, strongly)?;
            event = 1 << number;
        }
        self.now[flow].fences |= event;
        self.acquired[flow].fences |= event;
        if releases(order) {
            self.released[flow] = self.now[flow];
        }
        self.now[flow].strongly |= event;
        self.acquired[flow].strongly |= event;
        Ok(())
    }

    fn access(&mut self, flow: usize, plain: usize, writes: bool) -> Result<(), Refused> {
        let forgotten = access(&self.now[flow].known, flow, plain, writes)?;
        for view in self.all_views() {
            forget_access(&mut view.known, plain, forgotten);
        }
        self.now[flow].known[plain] = u8::MAX;
        if let Some(acquired) = self.acquired.get_mut(flow) {
            acquired.known[plain] = u8::MAX;
        }
        Ok(())
    }

    fn without_plain(&self, flow: usize) -> View {
        View {
            known: [0; PLAINS],
            ..self.now[flow]
        }
    }

    fn join_at(&mut self, flow: usize, view: &View) {
        self.now[flow].join(view);
        if let Some(acquired) = self.acquired.get_mut(flow) {
            acquired.join(view);
        }
    }

    /// The first write from the view of the flow on with another value.
    fn first_other(&self, flow: usize, word: usize, value: usize) -> Option<usize> {
        let mut positions = self.position(flow, word)..self.count(word);
        positions.find(|position| self.write_at(word, *position).value != value)
    }

    fn pause(&mut self, flow: usize) {
        // If the loop waits for one word, its next round gets another value than this one. Rounds
        // that get the same again change nothing and are left out. With several words that is not
        // known of any single one.
        let only = {
            let mut seen = self.rounds.of(flow).copied();
            seen.next().filter(|_| seen.next().is_none())
        };
        if let Some(seen) = only
            && !seen.changed
        {
            let word = usize::from(seen.word);
            let other = self.first_other(flow, word, seen.value);
            let at = 2 * other.expect("the pause is over") as u8;
            self.now[flow].see(word, at);
            if let Some(acquired) = self.acquired.get_mut(flow) {
                acquired.see(word, at);
            }
        }
        self.rounds.new_round(flow);
    }

    fn live(&self) -> impl Iterator<Item = usize> {
        (0..self.now.len()).filter(|flow| self.ended >> flow & 1 == 0)
    }
}

impl Model for Views {
    fn new(start: &Start) -> Self {
        let first = View {
            known: ALL_KNOWN,
            ..View::NOTHING
        };
        let flows = vec![first; start.cpus.len()];
        let write = |value: &usize| Write {
            value: *value,
            view: first,
            attached: false,
        };
        Self {
            writes: start.words.iter().map(write).collect(),
            begins: (0..=start.words.len()).collect(),
            plains: start.plains.clone(),
            acquired: if start.fences {
                flows.clone()
            } else {
                Vec::new()
            },
            released: if start.fences {
                flows.clone()
            } else {
                Vec::new()
            },
            now: flows,
            rounds: Rounds(Vec::new()),
            handed_on: start.handed_on(first),
            ended: 0,
            single: start.single_order.then(Single::default),
            cpus: start.cpus.clone(),
        }
    }

    fn own(&self, flow: usize, op: &Op, _alone: bool) -> bool {
        match op.what {
            What::Read | What::Write(_) => true,
            What::Pause => self.ways(flow, op) > 0,
            What::Fence => op.order != SeqCst,
            _ => false,
        }
    }

    fn ways(&self, flow: usize, op: &Op) -> usize {
        match op.what {
            What::Load
            | What::Store(_)
            | What::Swap(_)
            | What::CompareExchange(..)
            | What::Add(..) => self.count(op.word) - self.position(flow, op.word),
            What::Pause => {
                let mut seen = self.rounds.of(flow).peekable();
                let over = seen.peek().is_none()
                    || seen.any(|s| {
                        let word = usize::from(s.word);
                        s.changed || self.first_other(flow, word, s.value).is_some()
                    });
                usize::from(over)
            }
            _ => 1,
        }
    }

    fn run(&mut self, flow: usize, op: &Op, way: usize) -> Result<usize, Refused> {
        let (word, order) = (op.word, op.order);
        let position = |views: &Self| views.count(word) - 1 - way;
        match op.what {
            What::Load => {
                let position = position(self);
                return self.read(flow, word, position, order);
            }
            What::Store(value) => {
                let position = position(self);
                self.write(flow, word, position, value, order, false)?;
            }
            What::Swap(_) | What::Add(..) | What::CompareExchange(..) => {
                let position = position(self);
                let old = self.write_at(word, position).value;
                let new = match op.what {
                    What::Swap(new) => new,
                    What::Add(more, kept) => old.wrapping_add(more) & kept,
                    What::CompareExchange(expected, new) if old == expected => new,
                    _ => return self.read(flow, word, position, op.failure),
                };
                self.write(flow, word, position, new, order, true)?;
                return Ok(old);
            }
            What::Fence => self.fence(flow, order)?,
            What::Read => {
                self.access(flow, word, false)?;
                return Ok(self.plains[word]);
            }
            What::Write(value) => {
                self.access(flow, word, true)?;
                self.plains[word] = value;
            }
            What::Pause => self.pause(flow),
            What::Interrupts(true) => {
                if let Some(handed_on) = self.handed_on.get_mut(self.cpus[flow]) {
                    handed_on.join(&self.now[flow]);
                }
            }
            What::Interrupts(false) | What::Begin => {
                if let Some(handed_on) = self.handed_on.get(self.cpus[flow]).copied() {
                    self.join_at(flow, &handed_on);
                }
                if op.what == What::Begin {
                    self.join_at(flow, &self.without_plain(self.cpus[flow]));
                }
            }
            What::End => {
                if self.cpus[flow] != flow {
                    self.join_at(self.cpus[flow], &self.without_plain(flow));
                }
                if let Some(handed_on) = self.handed_on.get_mut(self.cpus[flow]) {
                    handed_on.join(&self.now[flow]);
                }
                self.ended |= 1 << flow;
                self.rounds.new_round(flow);
            }
            What::Say(_) | What::Panicked => {}
        }
        Ok(0)
    }

    fn queued(&self, _cpu: usize) -> bool {
        false
    }

    fn write_out(&mut self, _cpu: usize) -> (usize, usize) {
        unreachable!("no queues here");
    }

    fn tidy(&mut self) {
        // Writes before the views of all flows cannot be read any more, and nothing comes between
        // them.
        for word in 0..self.begins.len() - 1 {
            let last = self.count(word) - 1;
            let positions = self.live().map(|flow| self.position(flow, word));
            let gone = positions.min().unwrap_or(last);
            if gone == 0 {
                continue;
            }
            let begin = self.begins[word];
            self.writes.drain(begin..begin + gone);
            self.writes[begin].attached = false;
            for begin in &mut self.begins[word + 1..] {
                *begin -= gone;
            }
            let gone = 2 * gone as u8;
            for view in self.all_views() {
                view.at[word] = view.at[word].saturating_sub(gone);
            }
            if let Some(single) = &mut self.single {
                single.forget(word, gone);
            }
        }
        // What everybody knows says nothing new to anybody.
        let mut common = ALL_KNOWN;
        for flow in self.live() {
            for (common, known) in common.iter_mut().zip(&self.now[flow].known) {
                *common &= known;
            }
        }
        for view in self.all_views() {
            join_known(&mut view.known, &common);
        }
    }

    fn hash(&self, hasher: &mut Hasher) {
        let (words, plains) = (self.begins.len() - 1, self.plains.len());
        let mut view = |view: &View| {
            hasher.bytes(&view.at[..words]);
            hasher.bytes(&view.known[..plains]);
            if self.single.is_some() {
                hasher.words(&[view.fences, view.strongly]);
            }
        };
        for write in &self.writes {
            view(&write.view);
        }
        let flows = [&self.now, &self.acquired, &self.released];
        for (index, known) in flows.iter().flat_map(|views| views.iter().enumerate()) {
            if self.ended >> index & 1 == 0 {
                view(known);
            }
        }
        for handed_on in &self.handed_on {
            view(handed_on);
        }
        for write in &self.writes {
            hasher.words(&[write.value as u64, u64::from(write.attached)]);
        }
        for number in self.begins.iter().chain(&self.plains) {
            hasher.word(*number as u64);
        }
        self.rounds.hash(hasher);
        if let Some(single) = &self.single {
            single.hash(words, hasher);
        }
    }

    fn values(&self) -> [Vec<usize>; 2] {
        let last = |word: usize| self.write_at(word, self.count(word) - 1).value;
        let words = (0..self.begins.len() - 1).map(last).collect();
        [words, self.plains.clone()]
    }
}

const _: () = assert!(FLOWS < 8, "a bit for each flow and one for the last write");
