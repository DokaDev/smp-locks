// SPDX-License-Identifier: GPL-2.0-or-later
//! A queue in which each CPU waits at a word of its own (Mellor-Crummey and Scott 1991). The one that
//! gives the lock back writes to the word of the next one.

use core::ptr;
use core::sync::atomic::Ordering::{AcqRel, Acquire, Relaxed, Release};

use crate::memory::{Memory, Word};
use crate::{Lock, TryLock};

const NOBODY: usize = 0;

pub struct Mcs<M: Memory> {
    /// Address of the last place in the queue. The first one is that of the holder.
    last: M::Word,
}

pub struct Place<M: Memory> {
    /// Address of the place behind this one, written by the CPU that brought it.
    next: M::Word,
    waits: M::Word,
}

impl<M: Memory> Place<M> {
    fn address(&self) -> usize {
        ptr::from_ref(self).expose_provenance()
    }

    /// # Safety
    /// The address comes from `address` of a place that is still in the queue.
    unsafe fn at<'a>(address: usize) -> &'a Self {
        // SAFETY: a place stays where it is, and all of it can be used by several CPUs.
        unsafe { &*ptr::with_exposed_provenance(address) }
    }
}

impl<M: Memory> Lock<M> for Mcs<M> {
    const NEW: Self = Self {
        last: M::Word::ZERO,
    };

    type Place = Place<M>;
    const NEW_PLACE: Place<M> = Place {
        next: M::Word::ZERO,
        waits: M::Word::ZERO,
    };

    #[inline]
    unsafe fn lock(&self, place: &Place<M>) {
        place.next.store(NOBODY, Relaxed);
        let before = self.last.swap(place.address(), AcqRel);
        if before == NOBODY {
            return;
        }
        place.waits.store(1, Relaxed);
        // SAFETY: whoever brought it cannot leave the queue before `next` is written.
        let before = unsafe { Place::<M>::at(before) };
        before.next.store(place.address(), Release);
        while place.waits.load(Acquire) != 0 {
            M::pause();
        }
    }

    #[inline]
    unsafe fn unlock(&self, place: &Place<M>) {
        let mut next = place.next.load(Acquire);
        if next == NOBODY {
            let own = place.address();
            if self
                .last
                .compare_exchange(own, NOBODY, Release, Relaxed)
                .is_ok()
            {
                return;
            }
            // Somebody has come and is about to write `next`.
            loop {
                next = place.next.load(Acquire);
                if next != NOBODY {
                    break;
                }
                M::pause();
            }
        }
        // SAFETY: the next one waits until this write.
        let next = unsafe { Place::<M>::at(next) };
        next.waits.store(0, Release);
    }
}

impl<M: Memory> TryLock<M> for Mcs<M> {
    #[inline]
    unsafe fn try_lock(&self, place: &Place<M>) -> bool {
        place.next.store(NOBODY, Relaxed);
        self.last
            .compare_exchange(NOBODY, place.address(), AcqRel, Relaxed)
            .is_ok()
    }
}
