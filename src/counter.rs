// SPDX-License-Identifier: GPL-2.0-or-later
//! A number of which each CPU keeps a part. Adding touches only the own part, reading touches all.

use core::sync::atomic::Ordering::Relaxed;

use crate::memory::{Memory, Word};

/// The parts lie next to each other. Whoever wants them in lines of the cache of their own puts one
/// counter for a single CPU into each line.
pub struct Counter<M: Memory, const CPUS: usize> {
    parts: [M::Word; CPUS],
}

impl<M: Memory, const CPUS: usize> Counter<M, CPUS> {
    pub const NEW: Self = Self {
        parts: [const { M::Word::ZERO }; CPUS],
    };

    /// A read and a write. If an interrupt on this CPU adds in between, its addition is lost.
    #[inline]
    pub fn add(&self, cpu: usize, value: usize) {
        let part = &self.parts[cpu];
        part.store(part.load(Relaxed).wrapping_add(value), Relaxed);
    }

    /// One instruction, also with interrupts.
    #[inline]
    pub fn add_at_once(&self, cpu: usize, value: usize) {
        self.parts[cpu].fetch_add(value, Relaxed);
    }

    /// The parts are read one after the other. If all only ever add, the sum lies between the one at
    /// the start of this call and the one at its end. If some subtract, it can be one that never was.
    ///
    /// By the rules of the language alone the first does not hold: two CPUs that each ask for the sum and
    /// then add could both see the addition of the other. x86_64 does not do that.
    pub fn sum(&self) -> usize {
        let parts = self.parts.iter().map(|part| part.load(Relaxed));
        parts.fold(0, usize::wrapping_add)
    }
}
