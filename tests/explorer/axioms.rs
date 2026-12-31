// SPDX-License-Identifier: GPL-2.0-or-later
//! The results of a small try by the other way to write such rules down: take every choice of "which
//! read gets which write" and "in which order do the writes of a word come", and keep those that break
//! no rule. Nothing runs here and there are no steps, so this has nothing in common with the search
//! except the text of the try.
//!
//! The language: N4861, [intro.races] and [atomics.order], paragraph for paragraph. x86_64: the form of
//! x86-TSO without queues (Owens, Sarkar, Sewell 2009; Alglave, Maranget, Tautschnig 2014).

use std::collections::BTreeSet;
use std::sync::atomic::Ordering::SeqCst;

use crate::model::{acquires, releases};
use crate::small::{Do, Line, Small};

/// Which pairs of events are in a relation. Row = first, bit = second.
#[derive(Clone)]
struct Pairs(Vec<u32>);

impl Pairs {
    fn new(count: usize, holds: impl Fn(usize, usize) -> bool) -> Self {
        let row = |a| (0..count).filter(|b| holds(a, *b)).map(|b| 1 << b).sum();
        Self((0..count).map(row).collect())
    }

    fn has(&self, a: usize, b: usize) -> bool {
        self.0[a] >> b & 1 != 0
    }

    fn or(&self, other: &Self) -> Self {
        Self(self.0.iter().zip(&other.0).map(|(a, b)| a | b).collect())
    }

    /// Pairs with one step in this and then one in the other.
    fn then(&self, other: &Self) -> Self {
        let count = self.0.len();
        let row = |a: usize| {
            (0..count)
                .filter(|b| self.has(a, *b))
                .fold(0, |row, b| row | other.0[b])
        };
        Self((0..count).map(row).collect())
    }

    fn closed(mut self) -> Self {
        for middle in 0..self.0.len() {
            for a in 0..self.0.len() {
                if self.has(a, middle) {
                    self.0[a] |= self.0[middle];
                }
            }
        }
        self
    }

    fn no_circle(self) -> bool {
        let closed = self.closed();
        (0..closed.0.len()).all(|a| !closed.has(a, a))
    }
}

struct Event {
    /// `None` for the first value of a word.
    cpu: Option<usize>,
    line: Line,
}

impl Event {
    fn reads(&self) -> bool {
        !matches!(self.line.what, Do::Write(_) | Do::Fence)
    }

    fn writes(&self) -> bool {
        !matches!(self.line.what, Do::Read | Do::Fence)
    }

    fn fence(&self) -> bool {
        self.line.what == Do::Fence
    }

    fn single(&self) -> bool {
        self.cpu.is_some() && self.line.order == SeqCst
    }

    fn same_word(&self, other: &Self) -> bool {
        !self.fence() && !other.fence() && self.line.word == other.line.word
    }
}

/// One choice.
struct Choice<'a> {
    events: &'a [Event],
    /// The write that each reading event gets.
    from: Vec<Option<usize>>,
    /// Place of each writing event in the order of its word.
    place: Vec<usize>,
}

pub struct Results {
    pub language: BTreeSet<Vec<usize>>,
    /// Only with reads from writes that come later.
    pub from_later: BTreeSet<Vec<usize>>,
    pub x86: BTreeSet<Vec<usize>>,
}

pub fn results(small: &Small) -> Results {
    let mut events = Vec::new();
    let words = small
        .cpus
        .iter()
        .flatten()
        .filter(|line| line.what != Do::Fence);
    let words: BTreeSet<usize> = words.map(|line| line.word).collect();
    for word in words {
        let line = Line {
            what: Do::Write(0),
            word,
            order: std::sync::atomic::Ordering::Relaxed,
        };
        events.push(Event { cpu: None, line });
    }
    for (cpu, lines) in small.cpus.iter().enumerate() {
        events.extend(lines.iter().map(|line| Event {
            cpu: Some(cpu),
            line: *line,
        }));
    }
    assert!(events.len() <= 32);
    let mut results = Results {
        language: BTreeSet::new(),
        from_later: BTreeSet::new(),
        x86: BTreeSet::new(),
    };
    let mut choice = Choice {
        events: &events,
        from: vec![None; events.len()],
        place: vec![0; events.len()],
    };
    choose_places(&mut choice, 0, &mut |choice| {
        choose_reads(choice, 0, &mut |choice| {
            let Some(result) = result(choice, small) else {
                return;
            };
            if x86(choice) {
                results.x86.insert(result.clone());
            }
            match language(choice) {
                Some(true) => results.language.insert(result),
                Some(false) => results.from_later.insert(result),
                None => false,
            };
        });
    });
    results.from_later = &results.from_later - &results.language;
    results
}

/// All orders of the writes of each word, the first value in front.
fn choose_places(choice: &mut Choice, event: usize, then: &mut dyn FnMut(&mut Choice)) {
    let events = choice.events;
    let Some(this) = events.get(event) else {
        return then(choice);
    };
    if !this.writes() {
        return choose_places(choice, event + 1, then);
    }
    let same = |other: &usize| events[*other].writes() && events[*other].same_word(this);
    let before: Vec<usize> = (0..event).filter(same).collect();
    // Behind `place` of those that have one already.
    for place in usize::from(this.cpu.is_some())..=before.len() {
        for other in &before {
            choice.place[*other] += usize::from(choice.place[*other] >= place);
        }
        choice.place[event] = place;
        choose_places(choice, event + 1, then);
        for other in &before {
            choice.place[*other] -= usize::from(choice.place[*other] > place);
        }
    }
}

fn choose_reads(choice: &mut Choice, event: usize, then: &mut dyn FnMut(&mut Choice)) {
    let events = choice.events;
    let Some(this) = events.get(event) else {
        return then(choice);
    };
    if !this.reads() {
        return choose_reads(choice, event + 1, then);
    }
    for (write, other) in events.iter().enumerate() {
        // An operation that does both gets the write directly before its own.
        let fits = other.writes()
            && other.same_word(this)
            && write != event
            && (!this.writes() || choice.place[write] + 1 == choice.place[event]);
        if fits {
            choice.from[event] = Some(write);
            choose_reads(choice, event + 1, then);
        }
    }
}

/// `None` if a value depends on itself.
fn value(choice: &Choice, write: usize, depth: usize) -> Option<usize> {
    match choice.events[write].line.what {
        Do::Write(value) | Do::Exchange(value) => Some(value),
        Do::Add(more) if depth < choice.events.len() => {
            Some(value(choice, choice.from[write]?, depth + 1)? + more)
        }
        _ => None,
    }
}

fn result(choice: &Choice, small: &Small) -> Option<Vec<usize>> {
    let reads = choice.from.iter().flatten();
    let mut result: Vec<usize> = reads
        .map(|write| value(choice, *write, 0))
        .collect::<Option<_>>()?;
    for word in small.written_twice() {
        let writes = |event: &usize| {
            let event = &choice.events[*event];
            event.writes() && event.line.word == word
        };
        let last = (0..choice.events.len())
            .filter(writes)
            .max_by_key(|write| choice.place[*write]);
        result.push(value(choice, last?, 0)?);
    }
    Some(result)
}

impl Choice<'_> {
    fn pairs(&self, holds: impl Fn(usize, usize) -> bool) -> Pairs {
        Pairs::new(self.events.len(), holds)
    }

    /// In the text of one CPU, and the first values before everything.
    fn sequenced(&self) -> Pairs {
        self.pairs(|a, b| match (self.events[a].cpu, self.events[b].cpu) {
            (None, Some(_)) => true,
            (Some(of_a), Some(of_b)) => of_a == of_b && a < b,
            _ => false,
        })
    }

    fn reads_from(&self) -> Pairs {
        self.pairs(|a, b| self.from[b] == Some(a))
    }

    fn write_order(&self) -> Pairs {
        self.pairs(|a, b| {
            let (of_a, of_b) = (&self.events[a], &self.events[b]);
            of_a.writes() && of_b.writes() && of_a.same_word(of_b) && self.place[a] < self.place[b]
        })
    }

    /// A read, and the writes behind the one that it gets.
    fn overtaken(&self) -> Pairs {
        let order = self.write_order();
        self.pairs(|a, b| a != b && self.from[a].is_some_and(|write| order.has(write, b)))
    }
}

/// Whether the rules of the language allow it. `Some(false)` if only with a read from a write that
/// comes later.
fn language(choice: &Choice) -> Option<bool> {
    let events = choice.events;
    let all = 0..events.len();
    let sequenced = choice.sequenced();
    let reads_from = choice.reads_from();

    // [intro.races]/5: a write and the reading and writing operations that follow it directly.
    let in_sequence = |head: usize, mut write: usize| loop {
        if write == head {
            return true;
        }
        match choice.from[write] {
            Some(before) if events[write].writes() => write = before,
            _ => return false,
        }
    };
    let gets = |head: usize, read: usize| {
        events[head].writes() && choice.from[read].is_some_and(|write| in_sequence(head, write))
    };
    // [atomics.order]/2 and [atomics.fences]/2 to 4.
    let synchronizes = choice.pairs(|a, b| {
        let (of_a, of_b) = (&events[a], &events[b]);
        if of_a.cpu.is_none() || !releases(of_a.line.order) || !acquires(of_b.line.order) {
            return false;
        }
        let heads = all.clone().filter(|x| {
            if of_a.fence() {
                sequenced.has(a, *x)
            } else {
                *x == a
            }
        });
        let reads = |y: &usize| {
            if of_b.fence() {
                sequenced.has(*y, b)
            } else {
                *y == b
            }
        };
        heads
            .into_iter()
            .any(|x| all.clone().filter(reads).any(|y| gets(x, y)))
    });
    let happens = sequenced.or(&synchronizes).closed();
    // [atomics.order]/3, for all operations: "coherence-ordered before".
    let coherence = reads_from
        .or(&choice.write_order())
        .or(&choice.overtaken())
        .closed();
    // [intro.races]/10 to 13: the four rules of coherence.
    let coherent = all.clone().all(|a| {
        !happens.has(a, a)
            && !coherence.has(a, a)
            && all
                .clone()
                .all(|b| !(happens.has(a, b) && coherence.has(b, a)))
    });
    if !coherent {
        return None;
    }
    // [intro.races]/9. Its second line, two such operations that synchronize:
    let direct =
        choice.pairs(|a, b| synchronizes.has(a, b) && events[a].single() && events[b].single());
    let strongly = sequenced
        .then(&happens)
        .then(&sequenced)
        .or(&sequenced)
        .or(&direct)
        .closed();
    // [atomics.order]/4.
    let fence = |event: usize| events[event].fence();
    let into = coherence.then(&happens);
    let out_of = happens.then(&coherence);
    let between = out_of.then(&happens);
    let single = choice.pairs(|a, b| {
        events[a].single()
            && events[b].single()
            && (strongly.has(a, b)
                || coherence.has(a, b)
                || fence(b) && into.has(a, b)
                || fence(a) && out_of.has(a, b)
                || fence(a) && fence(b) && between.has(a, b))
    });
    if !single.no_circle() {
        return None;
    }
    Some(sequenced.or(&reads_from).no_circle())
}

fn x86(choice: &Choice) -> bool {
    let events = choice.events;
    let sequenced = choice.sequenced();
    let reads_from = choice.reads_from();
    let others = choice.write_order().or(&choice.overtaken());
    let same_word = choice.pairs(|a, b| sequenced.has(a, b) && events[a].same_word(&events[b]));
    if !same_word.or(&reads_from).or(&others).no_circle() {
        return false;
    }
    // Sequentially consistent writes are locked instructions too.
    let locked = |event: usize| {
        let event = &events[event];
        event.writes() && (event.reads() || event.single())
    };
    let is_barrier = |event: usize| events[event].fence() && events[event].single();
    let kept = choice.pairs(|a, b| {
        let (of_a, of_b) = (&events[a], &events[b]);
        if !sequenced.has(a, b) || of_a.fence() || of_b.fence() {
            return false;
        }
        let write_then_read = of_a.writes() && !of_a.reads() && !of_b.writes();
        let barrier =
            (0..events.len()).any(|f| is_barrier(f) && sequenced.has(a, f) && sequenced.has(f, b));
        !write_then_read || of_a.cpu.is_none() || locked(a) || barrier
    });
    let from_others = choice.pairs(|a, b| reads_from.has(a, b) && events[a].cpu != events[b].cpu);
    kept.or(&from_others).or(&others).no_circle()
}
