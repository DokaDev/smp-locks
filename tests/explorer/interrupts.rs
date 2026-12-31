// SPDX-License-Identifier: GPL-2.0-or-later
//! An interrupt that wants the lock which the code it has cut off may hold. It can begin after any
//! step of CPU 0 and ends before that goes on.

use two_at_once::Lock;
use two_at_once::memory::Plain;

use crate::flows::{Alone, Case, Explored, interrupts};

/// When interrupts are off on a CPU that takes the lock.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum When {
    /// From before `lock` until after `unlock`.
    Off,
    On,
    /// From after `lock`.
    OffTooLate,
    /// Until before `unlock`.
    OnTooEarly,
}

/// Every CPU adds 1 under the lock, and so does an interrupt on CPU 0.
pub struct Interrupted<L: Lock<Explored>, const CPUS: usize> {
    when: When,
    lock: L,
    places: [L::Place; CPUS],
    place_of_interrupt: L::Place,
    count: Alone,
    interrupts: Alone,
}

impl<L: Lock<Explored>, const CPUS: usize> Interrupted<L, CPUS> {
    pub fn new(when: When) -> Self {
        Self {
            when,
            lock: L::NEW,
            places: [const { L::NEW_PLACE }; CPUS],
            place_of_interrupt: L::NEW_PLACE,
            count: Alone::ZERO,
            interrupts: Alone::ZERO,
        }
    }
}

impl<L: Lock<Explored>, const CPUS: usize> Case for Interrupted<L, CPUS> {
    fn cpus(&self) -> usize {
        CPUS
    }

    fn cpu(&self, me: usize) {
        let place = &self.places[me];
        if matches!(self.when, When::Off | When::OnTooEarly) {
            interrupts(false);
        }
        // SAFETY: each CPU has its own place, and whether the lock keeps the others away from the count
        // is what is tried.
        unsafe {
            self.lock.lock(place);
            if self.when == When::OffTooLate {
                interrupts(false);
            }
            self.count.write(self.count.read() + 1);
            if self.when == When::OnTooEarly {
                interrupts(true);
            }
            self.lock.unlock(place);
        }
        if matches!(self.when, When::Off | When::OffTooLate) {
            interrupts(true);
        }
    }

    fn interrupted(&self) -> &[usize] {
        &[0]
    }

    fn interrupt(&self, _me: usize) {
        let place = &self.place_of_interrupt;
        // SAFETY: as above. Nobody else uses `interrupts`.
        unsafe {
            self.lock.lock(place);
            self.count.write(self.count.read() + 1);
            self.lock.unlock(place);
            self.interrupts.write(1);
        }
    }

    fn end(&self, said: &mut Vec<usize>) {
        // SAFETY: all have ended.
        let (count, interrupts) = unsafe { (self.count.read(), self.interrupts.read()) };
        assert_eq!(count, CPUS + interrupts, "additions");
        said.push(interrupts);
    }
}
