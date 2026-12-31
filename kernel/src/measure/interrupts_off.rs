// SPDX-License-Identifier: GPL-2.0-or-later
//! How long interrupts are off because of a lock that several CPUs want, and that an interrupt wants too.
//!
//! The longest time alone says little: in it is also what the machine underneath takes a CPU away for.

use core::sync::atomic::{AtomicU64, Ordering::Relaxed};

use two_at_once::exchange::Exchange;
use two_at_once::mcs::Mcs;
use two_at_once::memory::Real;
use two_at_once::read_first::ReadFirst;
use two_at_once::ticket::Ticket;
use two_at_once::{Lock, TryLock};

use super::contended::{WAITS, forget_waits, of_hundred};
use super::{FOR_US, LIMIT_US, Ns, Rate, Rows, numbers};
use crate::cpu::MOST;
use crate::tries::standstill::{take_while_holding, take_while_waiting, work};
use crate::tries::{Apart, first, for_every_lock};
use crate::{apic, cpu, run};

/// Often enough that some come in each row, and seldom enough that they are a small part of it.
const TICK_US: u64 = 100;

pub fn all(rows: &mut Rows) {
    for count in numbers() {
        rows.for_each_lock(|rows| {
            for_every_lock!(while_waiting(rows, *count));
            while_holding::<Exchange<Real>>(rows, *count, "exchange");
            while_holding::<ReadFirst<Real>>(rows, *count, "read_first");
            while_holding::<Ticket<Real>>(rows, *count, "ticket");
            while_holding::<Mcs<Real>>(rows, *count, "mcs");
        });
    }
}

fn while_waiting<L: Lock<Real>>(rows: &mut Rows, count: usize, name: &'static str) {
    row::<L>(rows, count, name, "waiting", take_while_waiting);
}

fn while_holding<L: TryLock<Real>>(rows: &mut Rows, count: usize, name: &'static str) {
    row::<L>(rows, count, name, "holding", take_while_holding);
}

fn row<L: Lock<Real>>(
    rows: &mut Rows,
    count: usize,
    name: &'static str,
    off: &str,
    take: impl Fn(&L, &L::Place) -> u64 + Sync,
) {
    if name != rows.lock {
        return;
    }
    let lock = Apart(L::NEW);
    let places = [const { [const { Apart(L::NEW_PLACE) }; 2] }; MOST];
    let behind = Apart(AtomicU64::new(0));
    let add = || behind.0.store(behind.0.load(Relaxed) + 1, Relaxed);
    let turns = [const { AtomicU64::new(0) }; MOST];
    let longest = [const { AtomicU64::new(0) }; MOST];
    let ticks = AtomicU64::new(0);
    forget_waits();
    run::on(first(count), "interrupts_off", LIMIT_US, &|place| {
        let [own, of_interrupt] = &places[place];
        let tick = || {
            ticks.fetch_add(1, Relaxed);
            // SAFETY: the place is used by the interrupt alone, which is not cut off itself.
            unsafe {
                lock.0.lock(&of_interrupt.0);
                add();
                lock.0.unlock(&of_interrupt.0);
            }
        };
        run::with_ticks(TICK_US, &tick, || {
            let begin = cpu::now();
            let mut made = 0;
            while cpu::now() - begin < apic::from_us(FOR_US) {
                let since = take(&lock.0, &own.0);
                add();
                work();
                // SAFETY: `take` has taken it with this place.
                unsafe { lock.0.unlock(&own.0) };
                let off = cpu::now().saturating_sub(since);
                cpu::interrupts_on();
                WAITS[place].0.add(off);
                if off > longest[place].load(Relaxed) {
                    longest[place].store(off, Relaxed);
                }
                made += 1;
            }
            turns[place].store(made, Relaxed);
        });
    });
    let rate = Rate {
        turns: turns.map(AtomicU64::into_inner),
        steps: apic::from_us(FOR_US),
    };
    let longest = longest.iter().map(|steps| steps.load(Relaxed)).max();
    rows.print(
        format_args!("OFF while={off} lock={name} cpus={count}"),
        format_args!(
            "ns={} p99={} longest={} per_second={}",
            Ns(of_hundred(50), 1),
            Ns(of_hundred(99), 1),
            Ns(longest.unwrap_or(0), 1),
            rate.all() * 1_000_000 / FOR_US,
        ),
    );
    rows.check(ticks.into_inner() + rate.all() == behind.0.into_inner());
}
