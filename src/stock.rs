// SPDX-License-Identifier: GPL-2.0-or-later
//! A few free pages for one CPU, in front of the allocator that all share. That one and its lock are
//! asked only for several pages at once.
//!
//! With `ROOM` = `MOVED` every second request can be such a visit, however large both are: a CPU that
//! gives two and takes two in turn at the limit. With `ROOM` = 2 * `MOVED` it is at most every one of
//! `MOVED` requests. Bonwick and Adams (2001) get the same with two stacks of `MOVED` that are exchanged.

use core::sync::atomic::Ordering::Relaxed;

use crate::memory::{Memory, Plain, Word};

/// What all CPUs share. Each call takes the lock once.
pub trait Common {
    /// Hands up to `count` pages to `keep`.
    fn take(&self, count: usize, keep: impl FnMut(usize));

    fn give(&self, pages: impl Iterator<Item = usize>);
}

pub struct Stock<M: Memory, const ROOM: usize, const MOVED: usize> {
    /// Written by the CPU of this stock alone. Others may read how much lies here.
    count: M::Word,
    /// The one given back last is on top.
    pages: [M::Plain; ROOM],
}

impl<M: Memory, const ROOM: usize, const MOVED: usize> Stock<M, ROOM, MOVED> {
    pub const NEW: Self = {
        assert!(0 < MOVED && MOVED <= ROOM);
        Self {
            count: M::Word::ZERO,
            pages: [const { M::Plain::ZERO }; ROOM],
        }
    };

    /// `None` if the common allocator has none. Then up to `ROOM` pages can still lie in the stock of
    /// each other CPU.
    ///
    /// # Safety
    /// Only the CPU of this stock calls this, `give` and `empty`, and no interrupt on it does so in
    /// between.
    #[inline]
    pub unsafe fn take(&self, common: &impl Common) -> Option<usize> {
        let mut count = self.count.load(Relaxed);
        if count == 0 {
            common.take(MOVED, |page| {
                // SAFETY: nobody else uses the pages of this stock.
                unsafe { self.pages[count].write(page) };
                count += 1;
            });
        }
        let left = count.checked_sub(1)?;
        // SAFETY: as above.
        let page = unsafe { self.pages[left].read() };
        self.count.store(left, Relaxed);
        Some(page)
    }

    /// # Safety
    /// As for `take`.
    #[inline]
    pub unsafe fn give(&self, common: &impl Common, page: usize) {
        let mut count = self.count.load(Relaxed);
        if count == ROOM {
            // Those that have lain here longest. The others are more likely to be in the cache.
            // SAFETY: as in `take`.
            common.give(
                self.pages[..MOVED]
                    .iter()
                    .map(|page| unsafe { page.read() }),
            );
            for index in MOVED..ROOM {
                // SAFETY: as in `take`.
                unsafe { self.pages[index - MOVED].write(self.pages[index].read()) };
            }
            count -= MOVED;
        }
        // SAFETY: as in `take`.
        unsafe { self.pages[count].write(page) };
        self.count.store(count + 1, Relaxed);
    }

    /// Gives all back, for when another CPU gets none.
    ///
    /// # Safety
    /// As for `take`.
    pub unsafe fn empty(&self, common: &impl Common) {
        let count = self.count.load(Relaxed);
        // SAFETY: as in `take`.
        common.give(
            self.pages[..count]
                .iter()
                .map(|page| unsafe { page.read() }),
        );
        self.count.store(0, Relaxed);
    }

    /// How many pages lie here. For another CPU a number that may be old already.
    pub fn count(&self) -> usize {
        self.count.load(Relaxed)
    }
}
