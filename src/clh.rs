// SPDX-License-Identifier: GPL-2.0-or-later
//! A queue in which each CPU waits at the word of the one before it (Craig 1993; Magnusson, Landin and
//! Hagersten 1994). The one that gives the lock back writes only to its own word, and leaves that to
//! the next one. In exchange it takes the word of the one before.
//!
//! There is no `try_lock`. A CPU that has put itself into the queue cannot leave it, and that the word
//! at the end says "free" is known only until somebody else uses the same word again.

use core::ptr;
use core::sync::atomic::Ordering::{AcqRel, Acquire, Relaxed, Release};

use crate::Lock;
use crate::memory::{Memory, Plain, Word};

const FREE: usize = 0;
const HELD: usize = 1;

pub struct Clh<M: Memory> {
    /// Address of the word at which the next one waits. 0 stands for `first`.
    last: M::OwnWord,
    first: M::Word,
}

/// Words go from hand to hand: that of one CPU can lie in the place of another one, or in a lock.
pub struct Place<M: Memory> {
    /// Alone in its line of the cache: after the first turn it belongs to another CPU, and somebody
    /// waits at it, while this one goes on writing the two below.
    first: M::Word,
    /// Address of the word that belongs to this place now. 0 stands for `first`.
    own: M::OwnPlain,
    /// The one of the CPU before, from `lock` to `unlock`.
    before: M::OwnPlain,
}

fn address<M: Memory>(word: &M::Word) -> usize {
    ptr::from_ref(word).expose_provenance()
}

/// # Safety
/// The address comes from `address`, and the place or the lock around the word still exists.
unsafe fn at<'a, M: Memory>(address: usize) -> &'a M::Word {
    // SAFETY: the caller sees to it that the word is there, and several CPUs can use it.
    unsafe { &*ptr::with_exposed_provenance(address) }
}

impl<M: Memory> Lock<M> for Clh<M> {
    const NEW: Self = Self {
        last: M::OwnWord::ZERO,
        first: M::Word::ZERO,
    };

    type Place = Place<M>;
    const NEW_PLACE: Place<M> = Place {
        first: M::Word::ZERO,
        own: M::OwnPlain::ZERO,
        before: M::OwnPlain::ZERO,
    };

    #[inline]
    unsafe fn lock(&self, place: &Place<M>) {
        // SAFETY: the place belongs to this CPU.
        let mut own = unsafe { place.own.read() };
        if own == 0 {
            own = address::<M>(&place.first);
            // SAFETY: as above.
            unsafe { place.own.write(own) };
        }
        // SAFETY: places and locks stay for as long as they are used together.
        unsafe { at::<M>(own) }.store(HELD, Relaxed);
        let mut before = self.last.swap(own, AcqRel);
        if before == 0 {
            before = address::<M>(&self.first);
        }
        // SAFETY: as above.
        let word = unsafe { at::<M>(before) };
        while word.load(Acquire) != FREE {
            M::pause();
        }
        // SAFETY: the place belongs to this CPU.
        unsafe { place.before.write(before) };
    }

    #[inline]
    unsafe fn unlock(&self, place: &Place<M>) {
        // SAFETY: the place belongs to this CPU, and `lock` has written both.
        unsafe {
            let own = place.own.read();
            place.own.write(place.before.read());
            at::<M>(own).store(FREE, Release);
        }
    }
}
