// SPDX-License-Identifier: GPL-2.0-or-later
//! The memory of x86_64: each CPU has a queue of its own writes. A read looks there first, a locked
//! instruction and MFENCE wait until it is empty.
//!
//! The orders in the source make no difference here, apart from a sequentially consistent write, which
//! is a locked instruction, and such a fence. For races between plain words every other access counts
//! as acquire and release.

use std::sync::atomic::Ordering::SeqCst;

use crate::flows::{Op, What};
use crate::hash::Hasher;
use crate::model::{
    ALL_KNOWN, Known, Model, Refused, Rounds, Start, access, forget_access, join_known,
};

#[derive(Clone, Copy)]
struct Write {
    word: usize,
    value: usize,
    /// What the writer knew.
    known: Known,
}

pub struct Queues {
    memory: Vec<Write>,
    plains: Vec<usize>,
    /// Of all CPUs, one after the other, the oldest write of each first.
    queued: Vec<(usize, Write)>,
    known: Vec<Known>,
    rounds: Rounds,
    /// What a flow on this CPU learns when interrupts go off or an interrupt begins. Empty if there
    /// are none.
    handed_on: Vec<Known>,
    /// Bits.
    ended: u8,
    cpus: Vec<usize>,
}

impl Clone for Queues {
    fn clone(&self) -> Self {
        Self {
            memory: self.memory.clone(),
            plains: self.plains.clone(),
            queued: self.queued.clone(),
            known: self.known.clone(),
            rounds: self.rounds.clone(),
            handed_on: self.handed_on.clone(),
            ended: self.ended,
            cpus: self.cpus.clone(),
        }
    }

    fn clone_from(&mut self, other: &Self) {
        self.memory.clone_from(&other.memory);
        self.plains.clone_from(&other.plains);
        self.queued.clone_from(&other.queued);
        self.known.clone_from(&other.known);
        self.rounds.clone_from(&other.rounds);
        self.handed_on.clone_from(&other.handed_on);
        self.ended = other.ended;
        self.cpus.clone_from(&other.cpus);
    }
}

impl Queues {
    fn own_write(&self, flow: usize, word: usize) -> Option<&Write> {
        let cpu = self.cpus[flow];
        let mut own = self.queued.iter().rev();
        own.find(|(of, write)| *of == cpu && write.word == word)
            .map(|(_, write)| write)
    }

    fn visible(&self, flow: usize, word: usize) -> &Write {
        self.own_write(flow, word).unwrap_or(&self.memory[word])
    }

    fn read(&mut self, flow: usize, word: usize) -> usize {
        let Write { value, known, .. } = *self.visible(flow, word);
        join_known(&mut self.known[flow], &known);
        value
    }

    fn load(&mut self, flow: usize, word: usize) -> usize {
        let value = self.read(flow, word);
        self.rounds.saw(flow, word, value);
        value
    }

    /// The queue of the CPU is empty.
    fn replace(&mut self, flow: usize, word: usize, new: impl Fn(usize) -> usize) -> usize {
        let old = self.read(flow, word);
        let value = new(old);
        self.rounds.new_round(flow);
        if value == old {
            self.rounds.saw(flow, word, old);
        }
        self.memory[word] = Write {
            word,
            value,
            known: self.known[flow],
        };
        old
    }

    fn access(&mut self, flow: usize, plain: usize, writes: bool) -> Result<(), Refused> {
        let forgotten = access(&self.known[flow], flow, plain, writes)?;
        let flows = self.known.iter_mut().chain(&mut self.handed_on);
        let written = self.memory.iter_mut();
        let written = written.chain(self.queued.iter_mut().map(|(_, write)| write));
        for known in flows.chain(written.map(|write| &mut write.known)) {
            forget_access(known, plain, forgotten);
        }
        self.known[flow][plain] = u8::MAX;
        Ok(())
    }

    fn locked(op: &Op) -> bool {
        match op.what {
            What::Swap(_) | What::CompareExchange(..) | What::Add(..) => true,
            What::Store(_) | What::Fence => op.order == SeqCst,
            _ => false,
        }
    }
}

impl Model for Queues {
    fn new(start: &Start) -> Self {
        let write = |(word, value): (usize, &usize)| Write {
            word,
            value: *value,
            known: ALL_KNOWN,
        };
        Self {
            memory: start.words.iter().enumerate().map(write).collect(),
            plains: start.plains.clone(),
            queued: Vec::new(),
            known: vec![ALL_KNOWN; start.cpus.len()],
            rounds: Rounds(Vec::new()),
            handed_on: start.handed_on(ALL_KNOWN),
            ended: 0,
            cpus: start.cpus.clone(),
        }
    }

    fn own(&self, flow: usize, op: &Op, alone: bool) -> bool {
        match op.what {
            What::Read | What::Write(_) => true,
            What::Pause => self.ways(flow, op) > 0,
            What::Store(_) => alone && !Self::locked(op),
            // A read is not, even if it finds an own write in the queue: once that has reached the
            // memory, another CPU can have written over it.
            What::Fence => alone && self.ways(flow, op) > 0,
            _ => false,
        }
    }

    fn ways(&self, flow: usize, op: &Op) -> usize {
        let possible = if Self::locked(op) {
            !self.queued(self.cpus[flow])
        } else if op.what == What::Pause {
            let mut seen = self.rounds.of(flow).peekable();
            seen.peek().is_none()
                || seen
                    .any(|s| s.changed || self.visible(flow, usize::from(s.word)).value != s.value)
        } else {
            true
        };
        usize::from(possible)
    }

    fn run(&mut self, flow: usize, op: &Op, _way: usize) -> Result<usize, Refused> {
        let word = op.word;
        let answer = match op.what {
            What::Load => self.load(flow, word),
            What::Store(value) if Self::locked(op) => {
                self.replace(flow, word, |_| value);
                self.rounds.new_round(flow);
                0
            }
            What::Store(value) => {
                let known = self.known[flow];
                let write = Write { word, value, known };
                let cpu = self.cpus[flow];
                let end = self.queued.partition_point(|(of, _)| *of <= cpu);
                self.queued.insert(end, (cpu, write));
                self.rounds.new_round(flow);
                0
            }
            What::Swap(value) => self.replace(flow, word, |_| value),
            What::Add(more, kept) => self.replace(flow, word, |old| old.wrapping_add(more) & kept),
            What::CompareExchange(old, new) => {
                if self.visible(flow, word).value == old {
                    self.replace(flow, word, |_| new)
                } else {
                    self.load(flow, word)
                }
            }
            What::Read => {
                self.access(flow, word, false)?;
                self.plains[word]
            }
            What::Write(value) => {
                self.access(flow, word, true)?;
                self.plains[word] = value;
                0
            }
            What::Pause => {
                self.rounds.new_round(flow);
                0
            }
            What::Interrupts(true) | What::End => {
                if let Some(handed_on) = self.handed_on.get_mut(self.cpus[flow]) {
                    join_known(handed_on, &self.known[flow]);
                }
                self.ended |= u8::from(op.what == What::End) << flow;
                0
            }
            What::Interrupts(false) | What::Begin => {
                if let Some(handed_on) = self.handed_on.get(self.cpus[flow]) {
                    join_known(&mut self.known[flow], handed_on);
                }
                0
            }
            What::Fence | What::Say(_) | What::Panicked => 0,
        };
        Ok(answer)
    }

    fn queued(&self, cpu: usize) -> bool {
        self.queued.iter().any(|(of, _)| *of == cpu)
    }

    fn write_out(&mut self, cpu: usize) -> (usize, usize) {
        let oldest = self.queued.iter().position(|(of, _)| *of == cpu);
        let (_, write) = self.queued.remove(oldest.expect("a write is queued"));
        self.memory[write.word] = write;
        (write.word, write.value)
    }

    fn tidy(&mut self) {}

    fn hash(&self, hasher: &mut Hasher) {
        let plains = self.plains.len();
        for write in &self.memory {
            hasher.word(write.value as u64);
            hasher.bytes(&write.known[..plains]);
        }
        for value in &self.plains {
            hasher.word(*value as u64);
        }
        for (cpu, write) in &self.queued {
            hasher.words(&[(cpu << 8 | write.word) as u64, write.value as u64]);
            hasher.bytes(&write.known[..plains]);
        }
        hasher.word(self.queued.len() as u64);
        for (flow, known) in self.known.iter().enumerate() {
            if self.ended >> flow & 1 == 0 {
                hasher.bytes(&known[..plains]);
            }
        }
        for known in &self.handed_on {
            hasher.bytes(&known[..plains]);
        }
        self.rounds.hash(hasher);
    }

    fn values(&self) -> [Vec<usize>; 2] {
        let words = self.memory.iter().map(|write| write.value).collect();
        [words, self.plains.clone()]
    }
}
