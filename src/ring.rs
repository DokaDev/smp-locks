// SPDX-License-Identifier: GPL-2.0-or-later
//! A ring from one CPU to one other. Neither ever waits for the other one or writes a word that the
//! other one writes.

use core::sync::atomic::Ordering::{Acquire, Relaxed, Release};

use crate::memory::{Memory, Plain, Word};

/// `SLOTS` is a power of two, so that the numbers can run over.
pub struct Ring<M: Memory, const SLOTS: usize> {
    /// How many were put in and taken out since the start.
    put: M::OwnWord,
    taken: M::OwnWord,
    slots: [M::Plain; SLOTS],
}

impl<M: Memory, const SLOTS: usize> Ring<M, SLOTS> {
    pub const NEW: Self = {
        assert!(SLOTS.is_power_of_two());
        Self {
            put: M::OwnWord::ZERO,
            taken: M::OwnWord::ZERO,
            slots: [const { M::Plain::ZERO }; SLOTS],
        }
    };

    /// `false` if the ring is full.
    ///
    /// # Safety
    /// One CPU at a time puts something in.
    #[inline]
    pub unsafe fn put(&self, value: usize) -> bool {
        let put = self.put.load(Relaxed);
        // Acquire: the reader is done with the slot.
        if put.wrapping_sub(self.taken.load(Acquire)) == SLOTS {
            return false;
        }
        // SAFETY: the reader comes here only after the write below, and only one CPU puts.
        unsafe { self.slots[put % SLOTS].write(value) };
        self.put.store(put.wrapping_add(1), Release);
        true
    }

    /// `None` if the ring is empty.
    ///
    /// # Safety
    /// One CPU at a time takes something out.
    #[inline]
    pub unsafe fn take(&self) -> Option<usize> {
        let taken = self.taken.load(Relaxed);
        if self.put.load(Acquire) == taken {
            return None;
        }
        // SAFETY: the writer comes here again only after the write below, and only one CPU takes.
        let value = unsafe { self.slots[taken % SLOTS].read() };
        self.taken.store(taken.wrapping_add(1), Release);
        Some(value)
    }
}
