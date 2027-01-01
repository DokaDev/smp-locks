// SPDX-License-Identifier: GPL-2.0-or-later
//! What goes wrong without an agreement, and with one that somebody does not keep.

use std::sync::atomic::Ordering::{AcqRel, Relaxed};

use smp_locks::Lock;
use smp_locks::exchange::Exchange;
use smp_locks::memory::{Plain, Word};

use crate::flows::{Alone, Case, Explored, Shared, say};

#[derive(Clone, Copy)]
pub enum How {
    /// Two CPUs read a word, add 1 and write it.
    Add,
    /// The same with one instruction.
    AddAtOnce,
    /// The same with a plain word.
    AddPlain,
    /// One CPU writes two words that belong together, another one reads both.
    TwoWords,
    /// A CPU ends while it holds the lock.
    EndsWithLock,
    /// The same, and the others wait without saying so to the memory.
    EndsWithLockNoPause,
}

pub struct Without {
    how: How,
    words: [Shared; 2],
    plain: Alone,
    lock: Exchange<Explored>,
}

impl Without {
    pub fn new(how: How) -> Self {
        Self {
            how,
            words: [Shared::ZERO; 2],
            plain: Alone::ZERO,
            lock: Exchange::NEW,
        }
    }
}

impl Case for Without {
    fn cpus(&self) -> usize {
        match self.how {
            How::EndsWithLock | How::EndsWithLockNoPause => 3,
            _ => 2,
        }
    }

    fn cpu(&self, me: usize) {
        let [first, second] = &self.words;
        match self.how {
            How::Add => first.store(first.load(Relaxed) + 1, Relaxed),
            How::AddAtOnce => {
                first.fetch_add(1, Relaxed);
            }
            // SAFETY: nothing makes it safe, that is what is tried.
            How::AddPlain => unsafe { self.plain.write(self.plain.read() + 1) },
            How::TwoWords if me == 0 => {
                first.store(1, Relaxed);
                second.store(1, Relaxed);
            }
            How::TwoWords => {
                say(first.load(Relaxed));
                say(second.load(Relaxed));
            }
            // SAFETY: there is no place.
            How::EndsWithLock => unsafe {
                self.lock.lock(&());
                if me != 0 {
                    self.lock.unlock(&());
                }
            },
            How::EndsWithLockNoPause => {
                while first.swap(1, Relaxed) != 0 {}
                if me != 0 {
                    first.store(0, Relaxed);
                }
            }
        }
    }

    fn end(&self, said: &mut Vec<usize>) {
        match self.how {
            How::Add | How::AddAtOnce => {
                // All CPUs are done, this is outside of them. An addition can have an order that a read
                // cannot have.
                assert_eq!(self.words[0].fetch_add(0, AcqRel), 2, "additions");
            }
            How::TwoWords => assert_eq!(said[0], said[1], "one old and one new"),
            _ => {}
        }
    }
}
