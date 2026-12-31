// SPDX-License-Identifier: GPL-2.0-or-later
//! Numbers in turn: a CPU draws the next number and waits until it is served. All wait at one word,
//! and get the lock in the order in which they came.

use core::sync::atomic::Ordering::{Acquire, Relaxed, Release};

use crate::memory::{Memory, Word};
use crate::{Lock, TryLock};

/// Free if both are equal. They lie in one line of the cache, as usual: who waits reads only `served`,
/// but loses the line to each CPU that draws a number.
pub struct Ticket<M: Memory> {
    next: M::Word,
    served: M::Word,
}

impl<M: Memory> Ticket<M> {
    /// How many hold the lock or wait for it. Old as soon as it is known.
    pub fn count(&self) -> usize {
        // Acquire: all numbers served so far were drawn before. Otherwise there could be fewer than none.
        let served = self.served.load(Acquire);
        self.next.load(Relaxed).wrapping_sub(served)
    }
}

impl<M: Memory> Lock<M> for Ticket<M> {
    const NEW: Self = Self {
        next: M::Word::ZERO,
        served: M::Word::ZERO,
    };

    type Place = ();
    const NEW_PLACE: () = ();

    #[inline]
    unsafe fn lock(&self, (): &()) {
        let number = self.next.fetch_add(1, Relaxed);
        while self.served.load(Acquire) != number {
            M::pause();
        }
    }

    #[inline]
    unsafe fn unlock(&self, (): &()) {
        // Only the holder writes this word.
        let number = self.served.load(Relaxed);
        self.served.store(number.wrapping_add(1), Release);
    }
}

impl<M: Memory> TryLock<M> for Ticket<M> {
    #[inline]
    unsafe fn try_lock(&self, (): &()) -> bool {
        // The holder before has written `served`, not `next`: what it did under the lock is known only
        // by reading that with acquire.
        let number = self.served.load(Acquire);
        let next = number.wrapping_add(1);
        self.next
            .compare_exchange(number, next, Relaxed, Relaxed)
            .is_ok()
    }
}
