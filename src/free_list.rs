// SPDX-License-Identifier: GPL-2.0-or-later
//! A list of things that are free, the one freed last first (Treiber 1986). The things are numbers
//! from 1 to `THINGS` - 1.
//!
//! Taking the first one means: read which one it is, read which one comes after it, exchange the two
//! if the first one is still the first. In between it can have been taken, others too, and have come
//! back. Then it is the first one, but not the one before the same neighbour, and something is handed
//! out twice. So a count goes up with each exchange, in the upper bits of the same word. With `COUNTED`
//! bits it runs over after 2^`COUNTED` exchanges, and the mistake is there again.

use core::sync::atomic::Ordering::{Acquire, Relaxed, Release};

use crate::memory::{Memory, Word};

const NOTHING: usize = 0;

pub struct FreeList<M: Memory, const THINGS: usize, const COUNTED: u32 = 32> {
    /// The first thing, and the count above `SHIFT`.
    first: M::Word,
    /// What comes after each thing. Not a part of the thing: a CPU may read it when the thing belongs
    /// to somebody already.
    after: [M::Word; THINGS],
}

impl<M: Memory, const THINGS: usize, const COUNTED: u32> FreeList<M, THINGS, COUNTED> {
    const SHIFT: u32 = usize::BITS - COUNTED;

    /// Nothing is free.
    pub const NEW: Self = {
        assert!(COUNTED < usize::BITS && THINGS - 1 <= usize::MAX >> COUNTED);
        Self {
            first: M::Word::ZERO,
            after: [const { M::Word::ZERO }; THINGS],
        }
    };

    fn thing(first: usize) -> usize {
        first & (usize::MAX >> COUNTED)
    }

    /// `first` with another thing in it and the next count.
    fn next(first: usize, thing: usize) -> usize {
        if COUNTED == 0 {
            return thing;
        }
        let count = (first >> Self::SHIFT).wrapping_add(1);
        count << Self::SHIFT | thing
    }

    /// The thing belongs to nobody any more.
    pub fn put(&self, thing: usize) {
        let mut first = self.first.load(Relaxed);
        loop {
            self.after[thing].store(Self::thing(first), Relaxed);
            let next = Self::next(first, thing);
            match self.first.compare_exchange(first, next, Release, Relaxed) {
                Ok(_) => return,
                Err(newer) => first = newer,
            }
        }
    }

    pub fn take(&self) -> Option<usize> {
        let mut first = self.first.load(Acquire);
        loop {
            let thing = Self::thing(first);
            if thing == NOTHING {
                return None;
            }
            let next = Self::next(first, self.after[thing].load(Relaxed));
            match self.first.compare_exchange(first, next, Relaxed, Acquire) {
                Ok(_) => return Some(thing),
                Err(newer) => first = newer,
            }
        }
    }
}
