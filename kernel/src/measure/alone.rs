// SPDX-License-Identifier: GPL-2.0-or-later
//! What a lock costs that nobody else wants: taken and given back by the same CPU, with its words in the
//! cache of that CPU.

use core::hint::black_box;
use core::sync::atomic::{AtomicU64, Ordering::Relaxed};

use two_at_once::Lock;
use two_at_once::memory::Real;

use super::{LIMIT_US, Ns, Rows, work};
use crate::tries::{Apart, for_every_lock};
use crate::{cpu, run};

/// Turns between two readings of the clock.
const BATCH: u64 = 100;
const BATCHES: usize = 1_000;
/// Before the first one that counts.
const WARM_UP: usize = 100;

pub fn all(rows: &mut Rows) {
    row(rows, "nothing", || {
        black_box(());
    });
    let word = Apart(AtomicU64::new(0));
    row(rows, "two_writes", || {
        word.0.store(black_box(1), Relaxed);
        word.0.store(black_box(0), Relaxed);
    });
    row(rows, "one_exchange", || {
        word.0.swap(1, Relaxed);
    });
    let long = rows.long_work;
    row(rows, "long_work", || work(long));
    rows.for_each_lock(|rows| for_every_lock!(lock(rows)));
}

fn lock<L: Lock<Real>>(rows: &mut Rows, name: &'static str) {
    if name != rows.lock {
        return;
    }
    let lock = Apart(L::NEW);
    let place = Apart(L::NEW_PLACE);
    row(rows, name, || {
        // SAFETY: the place is used for this lock alone, and outlives it.
        unsafe {
            lock.0.lock(&place.0);
            lock.0.unlock(&place.0);
        }
    });
}

fn row(rows: &mut Rows, name: &str, turn: impl Fn() + Sync) {
    let results = [const { AtomicU64::new(0) }; 3];
    run::on(&[0], "alone", LIMIT_US, &|_| {
        let mut times = [0; BATCHES];
        for batch in 0..WARM_UP + BATCHES {
            let begin = cpu::now_in_order();
            for _ in 0..BATCH {
                turn();
            }
            let end = cpu::now_in_order();
            if let Some(batch) = batch.checked_sub(WARM_UP) {
                times[batch] = end - begin;
            }
        }
        times.sort_unstable();
        for (result, percent) in results.iter().zip([50, 1, 99]) {
            result.store(times[BATCHES * percent / 100], Relaxed);
        }
    });
    let [median, p1, p99] = results.map(|steps| Ns(steps.into_inner(), BATCH));
    rows.print(
        format_args!("ALONE what={name}"),
        format_args!("ns={median} p1={p1} p99={p99}"),
    );
}
