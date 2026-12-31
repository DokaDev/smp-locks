// SPDX-License-Identifier: GPL-2.0-or-later
//! Several locks at once, with and without the check of their order.

use two_at_once::Lock;
use two_at_once::order::Order;
use two_at_once::ticket::Ticket;

use crate::flows::{Case, Explored, interrupts, say};

/// Kinds are 1 to `KINDS` - 1.
const KINDS: usize = 4;

/// What one flow does: takes locks of these kinds, one inside the other, and gives them back.
pub struct Takes {
    pub kinds: &'static [usize],
    pub interrupts_on: bool,
}

/// The first `CPUS` of `takes` belong to the CPUs, one more to an interrupt on CPU 0.
pub struct Orders<const CPUS: usize> {
    takes: &'static [Takes],
    checks: bool,
    /// Whether the check has to say something. If an interrupt is needed for it, only if that came.
    circle: bool,
    locks: [Ticket<Explored>; KINDS],
    order: Order<Explored, CPUS, KINDS>,
}

const TOLD: usize = 1;
const INTERRUPTED: usize = 2;

impl<const CPUS: usize> Orders<CPUS> {
    pub fn new(takes: &'static [Takes], checks: bool, circle: bool) -> Self {
        Self {
            takes,
            checks,
            circle,
            locks: [const { Ticket::NEW }; KINDS],
            order: Order::NEW,
        }
    }

    fn take(&self, cpu: usize, takes: &Takes) {
        let mut held = 0;
        for kind in takes.kinds {
            if self.checks && self.order.takes(cpu, *kind, takes.interrupts_on).is_err() {
                say(TOLD);
                break;
            }
            // SAFETY: there is no place, and the lock is given back below.
            unsafe { self.locks[*kind].lock(&()) };
            held += 1;
        }
        for kind in takes.kinds[..held].iter().rev() {
            // SAFETY: taken above.
            unsafe { self.locks[*kind].unlock(&()) };
            if self.checks {
                self.order.gave_back(cpu, *kind);
            }
        }
    }
}

impl<const CPUS: usize> Case for Orders<CPUS> {
    fn cpus(&self) -> usize {
        CPUS
    }

    fn cpu(&self, me: usize) {
        let takes = &self.takes[me];
        let off = !self.interrupted().is_empty() && !takes.interrupts_on;
        if off {
            interrupts(false);
        }
        self.take(me, takes);
        if off {
            interrupts(true);
        }
    }

    fn interrupted(&self) -> &[usize] {
        if self.takes.len() > CPUS { &[0] } else { &[] }
    }

    fn interrupt(&self, me: usize) {
        let cut_off = self.order.interrupt_begins(me);
        self.take(me, &self.takes[CPUS]);
        self.order.interrupt_ends(me, cut_off);
        say(INTERRUPTED);
    }

    fn end(&self, said: &mut Vec<usize>) {
        let told = said.contains(&TOLD);
        let all_there = self.takes.len() == CPUS || said.contains(&INTERRUPTED);
        if self.checks {
            assert_eq!(told, self.circle && all_there, "told of a circle");
            for cpu in 0..CPUS {
                assert_eq!(self.order.held(cpu), 0, "held at the end");
            }
        }
    }
}
