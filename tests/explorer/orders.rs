// SPDX-License-Identifier: GPL-2.0-or-later
//! Several locks at once, with and without the check of their order.

use two_at_once::Lock;
use two_at_once::order::Order;
use two_at_once::ticket::Ticket;

use crate::flows::{Case, Explored, interrupts, say};

/// Kinds are 1 to `KINDS` - 1.
const KINDS: usize = 4;

/// In place of a kind: gives back the lock taken last.
pub const BACK: usize = 0;

/// What one flow does: takes locks of these kinds, one inside the other, and gives back what is left
/// at the end.
pub struct Takes {
    pub kinds: &'static [usize],
    pub interrupts_on: bool,
}

/// When the check has to say something.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Told {
    Never,
    Always,
    /// If the interrupt came.
    WithInterrupt,
}

/// The first `CPUS` of `takes` belong to the CPUs, one more to an interrupt on CPU 0.
pub struct Orders<const CPUS: usize> {
    takes: &'static [Takes],
    checks: bool,
    told: Told,
    locks: [Ticket<Explored>; KINDS],
    order: Order<Explored, CPUS, KINDS>,
}

const CIRCLE: usize = 1;
const INTERRUPTED: usize = 2;

impl<const CPUS: usize> Orders<CPUS> {
    pub fn new(takes: &'static [Takes], checks: bool, told: Told) -> Self {
        Self {
            takes,
            checks,
            told,
            locks: [const { Ticket::NEW }; KINDS],
            order: Order::NEW,
        }
    }

    fn take(&self, cpu: usize, takes: &Takes) {
        let mut kinds = [0; KINDS];
        let mut held = 0;
        let give_back = |kind: usize| {
            // SAFETY: taken below.
            unsafe { self.locks[kind].unlock(&()) };
            if self.checks {
                self.order.gave_back(cpu, kind);
            }
        };
        for kind in takes.kinds {
            if *kind == BACK {
                held -= 1;
                give_back(kinds[held]);
                continue;
            }
            if self.checks && self.order.takes(cpu, *kind, takes.interrupts_on).is_err() {
                say(CIRCLE);
                break;
            }
            // SAFETY: there is no place, and the lock is given back.
            unsafe { self.locks[*kind].lock(&()) };
            kinds[held] = *kind;
            held += 1;
        }
        for kind in kinds[..held].iter().rev() {
            give_back(*kind);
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
        let told = match self.told {
            Told::Never => false,
            Told::Always => true,
            Told::WithInterrupt => said.contains(&INTERRUPTED),
        };
        if self.checks {
            assert_eq!(said.contains(&CIRCLE), told, "told of a circle");
            for cpu in 0..CPUS {
                assert_eq!(self.order.held(cpu), 0, "held at the end");
            }
        }
    }
}
