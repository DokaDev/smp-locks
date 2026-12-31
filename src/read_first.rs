// SPDX-License-Identifier: GPL-2.0-or-later
//! One word as in [`exchange`](crate::exchange), but a CPU that waits only reads it, and tries to set
//! it once it was seen free.

use core::sync::atomic::Ordering::{Acquire, Relaxed, Release};

use crate::memory::{Memory, Word};
use crate::{Lock, TryLock};

const FREE: usize = 0;
const HELD: usize = 1;

/// After each exchange that came too late a CPU looks away for twice as many pauses as before, at most
/// for `LONGEST`. With 0 it never looks away.
pub struct ReadFirst<M: Memory, const LONGEST: usize = 0> {
    word: M::Word,
}

impl<M: Memory, const LONGEST: usize> Lock<M> for ReadFirst<M, LONGEST> {
    const NEW: Self = Self {
        word: M::Word::ZERO,
    };

    type Place = ();
    const NEW_PLACE: () = ();

    #[inline]
    unsafe fn lock(&self, (): &()) {
        let mut pauses = LONGEST.min(1);
        loop {
            while self.word.load(Relaxed) != FREE {
                M::pause();
            }
            if self.word.swap(HELD, Acquire) == FREE {
                return;
            }
            for _ in 0..pauses {
                M::pause();
            }
            pauses = (2 * pauses).min(LONGEST);
        }
    }

    #[inline]
    unsafe fn unlock(&self, (): &()) {
        self.word.store(FREE, Release);
    }
}

impl<M: Memory, const LONGEST: usize> TryLock<M> for ReadFirst<M, LONGEST> {
    #[inline]
    unsafe fn try_lock(&self, (): &()) -> bool {
        self.word.load(Relaxed) == FREE && self.word.swap(HELD, Acquire) == FREE
    }
}
