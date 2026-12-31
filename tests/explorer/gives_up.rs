// SPDX-License-Identifier: GPL-2.0-or-later
//! A CPU that does not want to wait any longer and goes away in the middle of `lock`.

use std::panic::{self, AssertUnwindSafe};
use std::sync::atomic::Ordering;

use two_at_once::Lock;
use two_at_once::memory::{Memory, Plain};

use crate::flows::{Alone, Case, Explored, Shared, current, say};

const GIVES_UP: usize = 1;

/// The memory of the explorer, but `pause` never comes back on the CPU that gives up.
pub struct Impatient;

impl Memory for Impatient {
    type Word = Shared;
    type Plain = Alone;
    type OwnWord = Shared;
    type OwnPlain = Alone;

    #[track_caller]
    fn fence(order: Ordering) {
        Explored::fence(order);
    }

    #[track_caller]
    fn pause() {
        if current() == Some(GIVES_UP) {
            // Not `panic!`, which would count as a failure of the case.
            panic::resume_unwind(Box::new(()));
        }
        Explored::pause();
    }
}

/// Three CPUs want the lock once each. One of them goes away if it is not free.
pub struct GivesUp<L: Lock<Impatient>> {
    lock: L,
    places: [L::Place; 3],
    count: Alone,
}

impl<L: Lock<Impatient>> GivesUp<L> {
    pub fn new() -> Self {
        Self {
            lock: L::NEW,
            places: [const { L::NEW_PLACE }; 3],
            count: Alone::ZERO,
        }
    }
}

impl<L: Lock<Impatient>> Case for GivesUp<L> {
    fn cpus(&self) -> usize {
        3
    }

    fn cpu(&self, me: usize) {
        let place = &self.places[me];
        // SAFETY: each CPU has its own place. Whether one may go away from it is what is tried.
        let lock = || unsafe { self.lock.lock(place) };
        if panic::catch_unwind(AssertUnwindSafe(lock)).is_err() {
            return;
        }
        // SAFETY: this CPU has the lock.
        unsafe { self.count.write(self.count.read() + 1) };
        // MCS can wait in here for the CPU behind it. That is not given up but tried again.
        // SAFETY: as above, and cut off in `pause` nothing is given back yet.
        let unlock = || unsafe { self.lock.unlock(place) };
        while panic::catch_unwind(AssertUnwindSafe(unlock)).is_err() {
            Explored::pause();
        }
        say(1);
    }

    fn end(&self, said: &mut Vec<usize>) {
        // SAFETY: all have ended.
        assert_eq!(unsafe { self.count.read() }, said.len(), "additions");
        assert!(said.len() >= 2, "only one goes away");
    }
}
