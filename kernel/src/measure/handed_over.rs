// SPDX-License-Identifier: GPL-2.0-or-later
//! From giving a lock back on one CPU until another one that waits for it has it.
//!
//! That begins at the clock of one CPU and ends at that of the other, and the clocks differ. So the lock
//! goes there and back again, and the two times are added: what one clock is ahead is in the first with
//! one sign and in the second with the other. Half of the sum is one row, half of the difference says how
//! far the clocks were apart.

use core::sync::atomic::{
    AtomicU64, AtomicUsize,
    Ordering::{Acquire, Relaxed, Release},
};

use two_at_once::Lock;
use two_at_once::memory::Real;

use super::{LIMIT_US, Ns, Rows};
use crate::tries::{Apart, first, for_every_lock};
use crate::{cpu, run, wake};

/// There and back again.
const PAIRS: usize = 1_000;
const WARM_UP: usize = 100;
const TIMES: usize = 2 * (WARM_UP + PAIRS);
/// Steps of the clock from the word of the other CPU that it is about to wait until it surely does.
const UNTIL_IT_WAITS: u64 = 1_000;

static GIVEN: [AtomicU64; TIMES] = [const { AtomicU64::new(0) }; TIMES];
static TAKEN: [AtomicU64; TIMES] = [const { AtomicU64::new(0) }; TIMES];

pub fn all(rows: &mut Rows) {
    if wake::there() < 2 {
        return;
    }
    // The least that it can take: one CPU writes a word, and the other one reads it.
    let word = Apart(AtomicUsize::new(0));
    row(
        rows,
        "one_word",
        |_, time| {
            while word.0.load(Acquire) != time {
                core::hint::spin_loop();
            }
        },
        |_, time| word.0.store(time + 1, Release),
    );
    rows.for_each_lock(|rows| for_every_lock!(lock(rows)));
}

fn lock<L: Lock<Real>>(rows: &mut Rows, name: &'static str) {
    if name != rows.lock {
        return;
    }
    let lock = Apart(L::NEW);
    let places = [const { Apart(L::NEW_PLACE) }; 2];
    row(
        rows,
        name,
        // SAFETY: each CPU has a place of its own, that outlives the lock.
        |place, _| unsafe { lock.0.lock(&places[place].0) },
        // SAFETY: taken before, with the same place.
        |place, _| unsafe { lock.0.unlock(&places[place].0) },
    );
}

/// `take` and `give` get the place of the CPU, and how often the lock was handed over before that.
fn row(
    rows: &mut Rows,
    name: &str,
    take: impl Fn(usize, usize) + Sync,
    give: impl Fn(usize, usize) + Sync,
) {
    // How often each CPU was about to wait.
    let about_to_wait = [const { Apart(AtomicUsize::new(0)) }; 2];
    // How often the lock was taken. Without a queue the CPU that has given it back could be the next one
    // to get it, so it does not ask again before the other one has it.
    let taken = Apart(AtomicUsize::new(0));
    run::on(first(2), "handed_over", LIMIT_US, &|place| {
        if place == 0 {
            take(0, 0);
            taken.0.store(1, Release);
        }
        for time in 0..TIMES {
            if time % 2 != place {
                while taken.0.load(Acquire) != time + 1 {
                    core::hint::spin_loop();
                }
                about_to_wait[place].0.store(time + 1, Release);
                take(place, time + 1);
                TAKEN[time].store(cpu::now_in_order(), Relaxed);
                taken.0.store(time + 2, Release);
                continue;
            }
            while about_to_wait[1 - place].0.load(Acquire) != time + 1 {
                core::hint::spin_loop();
            }
            let until = cpu::now() + UNTIL_IT_WAITS;
            while cpu::now() < until {
                core::hint::spin_loop();
            }
            let now = cpu::now_in_order();
            give(place, time);
            GIVEN[time].store(now, Relaxed);
        }
        if TIMES % 2 == place {
            give(place, TIMES);
        }
    });

    let results = [const { AtomicU64::new(0) }; 4];
    run::on(&[0], "handed_over", LIMIT_US, &|_| {
        let one_way = |time: usize| {
            TAKEN[time]
                .load(Relaxed)
                .wrapping_sub(GIVEN[time].load(Relaxed)) as i64
        };
        let sorted = |half: fn(i64, i64) -> i64| {
            let mut halves: [i64; PAIRS] = core::array::from_fn(|pair| {
                let there = 2 * (WARM_UP + pair);
                half(one_way(there), one_way(there + 1))
            });
            halves.sort_unstable();
            [50, 1, 99].map(|percent| halves[PAIRS * percent / 100])
        };
        let times = sorted(|there, back| (there + back) / 2);
        let [apart, ..] = sorted(|there, back| (there - back) / 2);
        for (result, steps) in results.iter().zip(times.into_iter().chain([apart])) {
            result.store(steps.unsigned_abs(), Relaxed);
        }
    });
    let [median, p1, p99, apart] = results.map(|steps| Ns(steps.into_inner(), 1));
    rows.print(
        format_args!("HANDED_OVER lock={name}"),
        format_args!("ns={median} p1={p1} p99={p99} clocks_apart={apart}"),
    );
}
