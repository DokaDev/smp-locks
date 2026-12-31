// SPDX-License-Identifier: GPL-2.0-or-later
//! Who holds what, and a check that notices locks taken in different orders before anybody stands
//! still, also in a run in which nothing happened.
//!
//! Locks are told apart by their kind, a number. If a CPU takes a lock while it holds another one, the
//! kind of the second comes after that of the first from then on. The first time that this makes a
//! circle, the CPU that was about to close it is told.
//!
//! An interrupt counts as one more kind of lock. While it runs it holds that, and code that holds a
//! lock with interrupts on may have to wait for it. So the same search for a circle finds an interrupt
//! that takes a lock which is held elsewhere with interrupts on, directly or by way of other locks.
//!
//! Two locks of one kind held at once count as a circle. What is not noticed: a circle in which one
//! step has never happened in any run so far.

use core::sync::atomic::Ordering::{Relaxed, SeqCst};

use crate::memory::{Memory, Word};

/// The kind that stands for "in an interrupt".
pub const INTERRUPT: usize = 0;

/// `second` was about to come after `first`, but `first` comes after `second` already, directly or by
/// way of others. The lock is not taken yet. If this CPU waits for it, all can stand still.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Circle {
    pub first: usize,
    pub second: usize,
}

/// For kinds from 1 to `KINDS` - 1, at most 63.
pub struct Order<M: Memory, const CPUS: usize, const KINDS: usize> {
    /// For each CPU the kinds that it holds or waits for, bits. Written by that CPU alone.
    held: [M::Word; CPUS],
    /// For each kind those that were taken while it was held, bits.
    after: [M::Word; KINDS],
}

/// What was held by the code that an interrupt has cut off.
#[must_use = "the end of the interrupt needs it"]
pub struct CutOff(usize);

fn bits(mut bits: usize) -> impl Iterator<Item = usize> {
    core::iter::from_fn(move || {
        let bit = bits.trailing_zeros() as usize;
        bits &= bits.wrapping_sub(1);
        (bit < usize::BITS as usize).then_some(bit)
    })
}

impl<M: Memory, const CPUS: usize, const KINDS: usize> Order<M, CPUS, KINDS> {
    pub const NEW: Self = Self {
        held: [const { M::Word::ZERO }; CPUS],
        after: [const { M::Word::ZERO }; KINDS],
    };

    /// Comes before `lock`. After an `Err` this CPU does not count as waiting for the lock.
    #[inline]
    pub fn takes(&self, cpu: usize, kind: usize, interrupts_on: bool) -> Result<(), Circle> {
        let held = self.held[cpu].load(Relaxed);
        for before in bits(held) {
            self.follows(before, kind)?;
        }
        if interrupts_on {
            self.follows(kind, INTERRUPT)?;
        }
        self.held[cpu].store(held | 1 << kind, Relaxed);
        Ok(())
    }

    /// Comes after `unlock`, or after a `try_lock` that did not get it.
    #[inline]
    pub fn gave_back(&self, cpu: usize, kind: usize) {
        let held = self.held[cpu].load(Relaxed);
        self.held[cpu].store(held & !(1 << kind), Relaxed);
    }

    #[inline]
    pub fn interrupt_begins(&self, cpu: usize) -> CutOff {
        let held = self.held[cpu].load(Relaxed);
        self.held[cpu].store(1 << INTERRUPT, Relaxed);
        CutOff(held)
    }

    #[inline]
    pub fn interrupt_ends(&self, cpu: usize, cut_off: CutOff) {
        self.held[cpu].store(cut_off.0, Relaxed);
    }

    /// The kinds that a CPU holds or waits for, bits. Another CPU may see an old answer.
    pub fn held(&self, cpu: usize) -> usize {
        self.held[cpu].load(Relaxed)
    }

    /// The kinds that were taken while this one was held, bits.
    pub fn after(&self, kind: usize) -> usize {
        self.after[kind].load(Relaxed)
    }

    /// Nearly always that is known, and then this is one read.
    #[inline]
    fn follows(&self, first: usize, second: usize) -> Result<(), Circle> {
        if self.after[first].load(Relaxed) >> second & 1 != 0 {
            return Ok(());
        }
        self.follows_now(first, second)
    }

    #[cold]
    fn follows_now(&self, first: usize, second: usize) -> Result<(), Circle> {
        let word = &self.after[first];
        // Several CPUs can add the steps of one circle at the same time, each one to another word.
        // One of them has to see those of all others: that takes the single order.
        let mut known = word.load(Relaxed);
        while let Err(newer) = word.compare_exchange(known, known | 1 << second, SeqCst, Relaxed) {
            known = newer;
        }
        let mut reached: usize = 1 << second;
        let mut open = reached;
        while open != 0 {
            let kind = open.trailing_zeros() as usize;
            open &= open - 1;
            let new = self.after[kind].load(SeqCst) & !reached;
            reached |= new;
            open |= new;
        }
        if reached >> first & 1 != 0 {
            return Err(Circle { first, second });
        }
        Ok(())
    }
}
