// SPDX-License-Identifier: GPL-2.0-or-later
//! Every lock of the library with every number of CPUs: whether two are ever behind it at once.

use core::sync::atomic::{AtomicU64, AtomicUsize, Ordering::Relaxed};

use two_at_once::Lock;
use two_at_once::exchange::Exchange;
use two_at_once::memory::{Memory, Plain, Real};

use super::{Apart, LIMIT_US, Tries, first};
use crate::cpu::{self, MOST, Wait};
use crate::{run, wake};

pub fn all(tries: &mut Tries) {
    count::<Exchange<Real>>(tries, "exchange");
}

/// What the lock keeps apart. None of it is atomic.
struct Behind {
    additions: <Real as Memory>::Plain,
    /// Number of the CPU that is here, plus 1.
    holder: <Real as Memory>::Plain,
}

/// Each CPU takes the lock equally often and adds 1 behind it.
fn count<L: Lock<Real>>(tries: &mut Tries, name: &'static str) {
    const EACH: usize = 20_000;

    for count in 1..=wake::there() {
        let lock = Apart(L::NEW);
        let places = [const { Apart(L::NEW_PLACE) }; MOST];
        let behind = Apart(Behind {
            additions: Plain::ZERO,
            holder: Plain::ZERO,
        });
        let two_at_once = AtomicUsize::new(0);
        let longest_wait = AtomicU64::new(0);
        run::on(first(count), name, LIMIT_US, &|place| {
            let own = cpu::this();
            let Behind { additions, holder } = &behind.0;
            let me = place + 1;
            let mut met = 0;
            let mut longest = 0;
            for _ in 0..EACH {
                own.waits(Wait::Lock, &raw const lock as u64);
                let begin = cpu::now();
                // SAFETY: the place is used for this lock alone, by this CPU alone, and outlives it.
                unsafe { lock.0.lock(&places[place].0) };
                longest = longest.max(cpu::now() - begin);
                own.waits(Wait::Nothing, 0);
                // SAFETY: this CPU holds the lock, which is what is tried here.
                unsafe {
                    met += usize::from(holder.read() != 0);
                    holder.write(me);
                    additions.write(additions.read() + 1);
                    met += usize::from(holder.read() != me);
                    holder.write(0);
                    lock.0.unlock(&places[place].0);
                }
            }
            two_at_once.fetch_add(met, Relaxed);
            longest_wait.fetch_max(longest, Relaxed);
        });
        // SAFETY: all CPUs are back.
        let lost = count * EACH - unsafe { behind.0.additions.read() };
        let met = two_at_once.into_inner();
        print!(
            "LOCK {name} cpus={count} taken={} lost={lost} two_at_once={met} longest_wait_us={}",
            count * EACH,
            crate::apic::to_us(longest_wait.into_inner())
        );
        tries.ends(lost == 0 && met == 0);
    }
}
