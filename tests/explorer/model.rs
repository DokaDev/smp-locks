// SPDX-License-Identifier: GPL-2.0-or-later
//! What both kinds of memory have in common.

use std::sync::atomic::Ordering::{self, AcqRel, Acquire, Release, SeqCst};

use crate::flows::Op;
use crate::hash::Hasher;

/// At most so many of each in a case.
pub const FLOWS: usize = 7;
pub const WORDS: usize = 32;
pub const PLAINS: usize = 32;

pub struct Start {
    /// The CPU of each flow.
    pub cpus: Vec<usize>,
    pub words: Vec<usize>,
    pub plains: Vec<usize>,
    /// Whether there are fences, and sequentially consistent operations. Without them there is less
    /// to keep.
    pub fences: bool,
    pub single_order: bool,
}

impl Start {
    /// One for each CPU, or none if no CPU is interrupted.
    pub fn handed_on<T: Clone>(&self, first: T) -> Vec<T> {
        let interrupted = self.cpus.iter().enumerate().any(|(flow, cpu)| flow != *cpu);
        vec![first; if interrupted { self.cpus.len() } else { 0 }]
    }
}

pub enum Refused {
    /// This way does not exist.
    Impossible,
    /// Two flows use the same plain word, one of them writes, and nothing orders them.
    Race,
    /// More than the search keeps: writes to one word that somebody could still read, or sequentially
    /// consistent operations of one flow, all of which are kept.
    TooMany,
}

pub trait Model: Clone {
    fn new(start: &Start) -> Self;

    /// Whether the operation touches nothing that another CPU sees or can change, and is possible
    /// now. `alone`: no interrupt can come in between on this CPU.
    fn own(&self, flow: usize, op: &Op, alone: bool) -> bool;

    /// In how many ways the operation can be done now, some of them perhaps impossible. 0 if it has
    /// to wait.
    fn ways(&self, flow: usize, op: &Op) -> usize;

    /// Way 0 is the one that needs no surprise.
    fn run(&mut self, flow: usize, op: &Op, way: usize) -> Result<usize, Refused>;

    /// Whether writes of this CPU have not reached the memory yet.
    fn queued(&self, cpu: usize) -> bool;

    /// The oldest one of them reaches the memory. Returns word and value.
    fn write_out(&mut self, cpu: usize) -> (usize, usize);

    /// Forgets what cannot make a difference any more, so that equal states look equal.
    fn tidy(&mut self);

    fn hash(&self, hasher: &mut Hasher);

    /// Of the words and the plain words, after all flows have ended.
    fn values(&self) -> [Vec<usize>; 2];
}

pub fn acquires(order: Ordering) -> bool {
    matches!(order, Acquire | AcqRel | SeqCst)
}

pub fn releases(order: Ordering) -> bool {
    matches!(order, Release | AcqRel | SeqCst)
}

/// For each plain word what is known to have happened before: the last write, and since then the last
/// read of each flow. A flow without a read since then counts as known.
pub type Known = [u8; PLAINS];

const LAST_WRITE: u8 = 1 << 7;
pub const ALL_KNOWN: Known = [u8::MAX; PLAINS];

pub fn join_known(known: &mut Known, other: &Known) {
    for (known, other) in known.iter_mut().zip(other) {
        *known |= other;
    }
}

/// A flow that knows `known` reads or writes a plain word. Returns what `forget_access` does to the
/// knowledge of all others, the flow itself knows everything about the word afterwards.
pub fn access(known: &Known, flow: usize, plain: usize, writes: bool) -> Result<u8, Refused> {
    let needed = if writes { u8::MAX } else { LAST_WRITE };
    if known[plain] & needed != needed {
        return Err(Refused::Race);
    }
    Ok(if writes { LAST_WRITE } else { 1 << flow })
}

/// What the others know after an access.
pub fn forget_access(known: &mut Known, plain: usize, forgotten: u8) {
    if forgotten == LAST_WRITE {
        known[plain] = !LAST_WRITE;
    } else {
        known[plain] &= !forgotten;
    }
}

/// What a flow has read since its last pause or its last write: one round of a loop that waits.
#[derive(Clone, Copy)]
pub struct Seen {
    pub flow: u8,
    pub word: u8,
    pub value: usize,
    /// Two different values.
    pub changed: bool,
}

pub struct Rounds(pub Vec<Seen>);

impl Clone for Rounds {
    fn clone(&self) -> Self {
        Self(self.0.clone())
    }

    fn clone_from(&mut self, other: &Self) {
        self.0.clone_from(&other.0);
    }
}

impl Rounds {
    pub fn saw(&mut self, flow: usize, word: usize, value: usize) {
        let key = (flow as u8, word as u8);
        match self.0.binary_search_by_key(&key, |s| (s.flow, s.word)) {
            Ok(index) => self.0[index].changed |= self.0[index].value != value,
            Err(index) => self.0.insert(
                index,
                Seen {
                    flow: key.0,
                    word: key.1,
                    value,
                    changed: false,
                },
            ),
        }
    }

    pub fn of(&self, flow: usize) -> impl Iterator<Item = &Seen> {
        self.0.iter().filter(move |s| usize::from(s.flow) == flow)
    }

    pub fn new_round(&mut self, flow: usize) {
        self.0.retain(|s| usize::from(s.flow) != flow);
    }

    pub fn hash(&self, hasher: &mut Hasher) {
        for seen in &self.0 {
            let key = u64::from(seen.flow) << 16 | u64::from(seen.word) << 8;
            hasher.words(&[key | u64::from(seen.changed), seen.value as u64]);
        }
        hasher.word(self.0.len() as u64);
    }
}
