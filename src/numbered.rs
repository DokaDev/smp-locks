// SPDX-License-Identifier: GPL-2.0-or-later
//! A few words that belong together, read often and written seldom. A number goes up before each write
//! and once more after it. A reader that finds an odd number, or another one afterwards, begins again.
//!
//! Readers write nothing. They can be kept from ever getting done by somebody who writes all the time.
//!
//! The words themselves are not plain ones: a reader reads them while they are written and throws away
//! what it got. By the rules of the language that would be wrong with plain words, even then
//! (Boehm 2012).

use core::sync::atomic::Ordering::{Acquire, Relaxed, Release};

use crate::memory::{Memory, Word};

pub struct Numbered<M: Memory, const WORDS: usize> {
    number: M::Word,
    words: [M::Word; WORDS],
}

impl<M: Memory, const WORDS: usize> Numbered<M, WORDS> {
    pub const NEW: Self = Self {
        number: M::Word::ZERO,
        words: [const { M::Word::ZERO }; WORDS],
    };

    /// # Safety
    /// One CPU at a time writes. On this CPU no interrupt reads meanwhile: it would wait for ever.
    #[inline]
    pub unsafe fn write(&self, values: [usize; WORDS]) {
        let number = self.number.load(Relaxed);
        self.number.store(number.wrapping_add(1), Relaxed);
        // Who sees one of the new words sees the odd number.
        M::fence(Release);
        for (word, value) in self.words.iter().zip(values) {
            word.store(value, Relaxed);
        }
        self.number.store(number.wrapping_add(2), Release);
    }

    /// `None` if somebody writes, or has written meanwhile.
    #[inline]
    pub fn try_read(&self) -> Option<[usize; WORDS]> {
        let number = self.number.load(Acquire);
        if number % 2 != 0 {
            return None;
        }
        let values = core::array::from_fn(|index| self.words[index].load(Relaxed));
        M::fence(Acquire);
        (self.number.load(Relaxed) == number).then_some(values)
    }

    #[inline]
    pub fn read(&self) -> [usize; WORDS] {
        loop {
            if let Some(values) = self.try_read() {
                return values;
            }
            M::pause();
        }
    }
}
