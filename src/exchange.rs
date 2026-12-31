// SPDX-License-Identifier: GPL-2.0-or-later
//! One word that everybody tries to set. Whoever finds it 0 has the lock.

use core::sync::atomic::Ordering::{Acquire, Release};

use crate::memory::{Memory, Word};
use crate::{Lock, TryLock};

const FREE: usize = 0;
const HELD: usize = 1;

/// Every CPU that waits writes the word again and again.
pub struct Exchange<M: Memory> {
    word: M::Word,
}

impl<M: Memory> Lock<M> for Exchange<M> {
    const NEW: Self = Self {
        word: M::Word::ZERO,
    };

    type Place = ();
    const NEW_PLACE: () = ();

    #[inline]
    unsafe fn lock(&self, (): &()) {
        while self.word.swap(HELD, Acquire) != FREE {
            M::pause();
        }
    }

    #[inline]
    unsafe fn unlock(&self, (): &()) {
        self.word.store(FREE, Release);
    }
}

impl<M: Memory> TryLock<M> for Exchange<M> {
    #[inline]
    unsafe fn try_lock(&self, (): &()) -> bool {
        self.word.swap(HELD, Acquire) == FREE
    }
}
