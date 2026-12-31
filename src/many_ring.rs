// SPDX-License-Identifier: GPL-2.0-or-later
//! A ring from many CPUs to one (after Vyukov's bounded queue). Each slot says itself whose turn it
//! is.
//!
//! A CPU that puts something in first takes a slot and then fills it. If it is cut off in between, the
//! reader finds the ring empty from there on, also if others have filled the slots behind.

use core::sync::atomic::Ordering::{Acquire, Relaxed, Release};

use crate::memory::{Memory, Plain, Word};

struct Slot<M: Memory> {
    /// The slot is used by the places `index`, `index + SLOTS` and so on in turn. This is the place
    /// whose turn it is, without the index, + 1 if it is filled.
    turn: M::Word,
    value: M::Plain,
}

/// `SLOTS` is a power of two and at least 2.
pub struct ManyRing<M: Memory, const SLOTS: usize> {
    /// The next place to put something, and the next one to take it from.
    put: M::OwnWord,
    taken: M::OwnPlain,
    slots: [Slot<M>; SLOTS],
}

impl<M: Memory, const SLOTS: usize> ManyRing<M, SLOTS> {
    pub const NEW: Self = {
        assert!(SLOTS.is_power_of_two() && SLOTS > 1);
        Self {
            put: M::OwnWord::ZERO,
            taken: M::OwnPlain::ZERO,
            slots: [const {
                Slot {
                    turn: M::Word::ZERO,
                    value: M::Plain::ZERO,
                }
            }; SLOTS],
        }
    };

    /// `false` if the ring is full.
    pub fn put(&self, value: usize) -> bool {
        let mut place = self.put.load(Relaxed);
        loop {
            let slot = &self.slots[place % SLOTS];
            let free = place - place % SLOTS;
            // Acquire: the reader is done with the slot.
            let turn = slot.turn.load(Acquire);
            if turn == free {
                let next = place.wrapping_add(1);
                match self.put.compare_exchange(place, next, Relaxed, Relaxed) {
                    Ok(_) => {
                        // SAFETY: nobody else has this place, and the reader waits for the turn.
                        unsafe { slot.value.write(value) };
                        slot.turn.store(free + 1, Release);
                        return true;
                    }
                    Err(newer) => place = newer,
                }
            } else {
                // Somebody was faster, or the slot is still full from the last time round.
                let newer = self.put.load(Relaxed);
                if newer == place {
                    return false;
                }
                place = newer;
            }
        }
    }

    /// `None` if the ring is empty, or if the CPU with the next place is not done yet.
    ///
    /// # Safety
    /// One CPU at a time takes something out.
    pub unsafe fn take(&self) -> Option<usize> {
        // SAFETY: only this CPU uses it.
        let place = unsafe { self.taken.read() };
        let slot = &self.slots[place % SLOTS];
        let free = place - place % SLOTS;
        if slot.turn.load(Acquire) != free + 1 {
            return None;
        }
        // SAFETY: the slot is filled, and nobody writes to it before the turn changes.
        let value = unsafe { slot.value.read() };
        slot.turn.store(free.wrapping_add(SLOTS), Release);
        // SAFETY: as above.
        unsafe { self.taken.write(place.wrapping_add(1)) };
        Some(value)
    }
}
