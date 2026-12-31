// SPDX-License-Identifier: GPL-2.0-or-later
//! Several CPUs want one lock all the time. How often it changes hands, how much of that each CPU gets,
//! and how long one waits.

use core::sync::atomic::{AtomicU32, AtomicU64, Ordering::Relaxed};

use two_at_once::Lock;
use two_at_once::memory::{Memory, Plain, Real};

use super::{Ns, Rows, rate, work};
use crate::cpu::{self, MOST};
use crate::tries::{Apart, for_every_lock};

pub fn all(rows: &mut Rows, numbers: &[usize], us: u64) {
    let long = rows.long_work;
    for count in numbers {
        for (inside, outside) in [(0, 0), (0, long), (long, 0), (long, long)] {
            let load = Load {
                count: *count,
                inside,
                outside,
                us,
            };
            rows.for_each_lock(|rows| for_every_lock!(row(rows, &load)));
        }
    }
}

struct Load {
    count: usize,
    /// Rounds of work with the lock and without it, besides one addition behind the lock.
    inside: u64,
    outside: u64,
    us: u64,
}

/// How often a CPU has waited so long. Eight for each power of two.
pub(super) struct Waits([AtomicU32; 512]);

pub(super) static WAITS: [Apart<Waits>; MOST] =
    [const { Apart(Waits([const { AtomicU32::new(0) }; 512])) }; MOST];

impl Waits {
    fn number(steps: u64) -> usize {
        if steps < 8 {
            return steps as usize;
        }
        let top = steps.ilog2();
        (top as usize - 2) * 8 + (steps >> (top - 3)) as usize % 8
    }

    /// The middle of the waits that are counted together.
    fn steps(number: usize) -> u64 {
        if number < 8 {
            return number as u64;
        }
        let width = 1 << (number / 8 - 1);
        (8 + number as u64 % 8) * width + width / 2
    }

    /// Only the CPU that these belong to.
    pub(super) fn add(&self, steps: u64) {
        let times = &self.0[Self::number(steps)];
        times.store(times.load(Relaxed) + 1, Relaxed);
    }
}

pub(super) fn forget_waits() {
    WAITS
        .iter()
        .flat_map(|waits| &waits.0.0)
        .for_each(|times| times.store(0, Relaxed));
}

/// What so many of a hundred waits of all CPUs do not exceed.
pub(super) fn of_hundred(percent: u64) -> u64 {
    let times = |number: usize| -> u64 {
        WAITS
            .iter()
            .map(|waits| u64::from(waits.0.0[number].load(Relaxed)))
            .sum()
    };
    let all: u64 = (0..512).map(times).sum();
    let mut left = all * percent / 100;
    for number in 0..512 {
        let here = times(number);
        if here > left {
            return Waits::steps(number);
        }
        left -= here;
    }
    0
}

fn row<L: Lock<Real>>(rows: &mut Rows, load: &Load, name: &'static str) {
    if name != rows.lock {
        return;
    }
    let lock = Apart(L::NEW);
    let places = [const { Apart(L::NEW_PLACE) }; MOST];
    let behind = Apart(<Real as Memory>::Plain::ZERO);
    let turn = |place: usize| {
        // SAFETY: each CPU has a place of its own that outlives the lock, and what is behind the lock is
        // touched only by the CPU that holds it.
        unsafe {
            lock.0.lock(&places[place].0);
            behind.0.write(behind.0.read() + 1);
            work(load.inside);
            lock.0.unlock(&places[place].0);
        }
        work(load.outside);
        true
    };
    let count = load.count;
    let free = rate(count, load.us, turn);

    // Once more with two readings of the clock in each turn, which would make the rate a smaller one.
    forget_waits();
    let longest = [const { AtomicU64::new(0) }; MOST];
    let timed = rate(count, load.us, |place| {
        let asked = cpu::now_in_order();
        // SAFETY: as above.
        unsafe {
            lock.0.lock(&places[place].0);
            let waited = cpu::now_in_order() - asked;
            behind.0.write(behind.0.read() + 1);
            work(load.inside);
            lock.0.unlock(&places[place].0);
            WAITS[place].0.add(waited);
            if waited > longest[place].load(Relaxed) {
                longest[place].store(waited, Relaxed);
            }
        }
        work(load.outside);
        true
    });

    let length = |rounds| if rounds == 0 { "short" } else { "long" };
    let (inside, outside) = (length(load.inside), length(load.outside));
    free.print(
        rows,
        format_args!("TURNS lock={name} cpus={count} inside={inside} outside={outside}"),
        0..count,
        1,
    );
    // SAFETY: all CPUs are back.
    let made = unsafe { behind.0.read() } as u64;
    rows.check(made == free.all() + timed.all());
    let longest = longest.iter().map(|steps| steps.load(Relaxed)).max();
    rows.print(
        format_args!("WAITS lock={name} cpus={count} inside={inside} outside={outside}"),
        format_args!(
            "ns={} p90={} p99={} longest={}",
            Ns(of_hundred(50), 1),
            Ns(of_hundred(90), 1),
            Ns(of_hundred(99), 1),
            Ns(longest.unwrap_or(0), 1)
        ),
    );
}
