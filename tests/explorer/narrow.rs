// SPDX-License-Identifier: GPL-2.0-or-later
//! Words of a few bits, to see what happens when a number runs over: with 64 bits nobody can wait for
//! that.

use std::sync::atomic::Ordering;

use two_at_once::memory::{Memory, Word};

use crate::flows::{Alone, Explored, Shared};

pub struct Narrow<const BITS: u32>;

pub struct NarrowWord<const BITS: u32>(Shared);

impl<const BITS: u32> NarrowWord<BITS> {
    const KEPT: usize = (1 << BITS) - 1;
}

impl<const BITS: u32> Memory for Narrow<BITS> {
    type Word = NarrowWord<BITS>;
    type Plain = Alone;
    type OwnWord = NarrowWord<BITS>;
    type OwnPlain = Alone;

    #[track_caller]
    fn fence(order: Ordering) {
        Explored::fence(order);
    }

    #[track_caller]
    fn pause() {
        Explored::pause();
    }
}

impl<const BITS: u32> Word for NarrowWord<BITS> {
    const ZERO: Self = Self(Shared::ZERO);

    #[track_caller]
    fn load(&self, order: Ordering) -> usize {
        self.0.load(order)
    }

    #[track_caller]
    fn store(&self, value: usize, order: Ordering) {
        self.0.store(value & Self::KEPT, order);
    }

    #[track_caller]
    fn swap(&self, value: usize, order: Ordering) -> usize {
        self.0.swap(value & Self::KEPT, order)
    }

    #[track_caller]
    fn compare_exchange(
        &self,
        old: usize,
        new: usize,
        success: Ordering,
        failure: Ordering,
    ) -> Result<usize, usize> {
        self.0
            .compare_exchange(old, new & Self::KEPT, success, failure)
    }

    #[track_caller]
    fn fetch_add(&self, value: usize, order: Ordering) -> usize {
        self.0.add_within(value, Self::KEPT, order)
    }
}
