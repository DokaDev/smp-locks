// SPDX-License-Identifier: GPL-2.0-or-later
//! One CPU is cut off by its timer and stays away for a while, as if the machine underneath had given
//! its time to somebody else: never, only while it waits for the lock, or only while it holds it. How
//! often do the others get the lock meanwhile, and how long does one of them wait at most?

use core::sync::atomic::{
    AtomicU64, AtomicUsize,
    Ordering::{Acquire, Relaxed, Release},
};

use two_at_once::Lock;
use two_at_once::memory::Real;

use super::{Apart, LIMIT_US, Tries, first, for_every_lock};
use crate::cpu::{self, MOST};
use crate::{apic, run, wake};

/// Where a CPU is cut off. It is always at one of the last three.
const NEVER: usize = 0;
const WAITS: usize = 1;
const HOLDS: usize = 2;
const OUTSIDE: usize = 3;

const AWAY_US: u64 = 300;

pub fn all(tries: &mut Tries) {
    if wake::there() >= 3 {
        for_every_lock!(all_places(tries));
    }
}

fn all_places<L: Lock<Real>>(tries: &mut Tries, name: &str) {
    for (at, called) in [(NEVER, "never"), (WAITS, "waits"), (HOLDS, "holds")] {
        cut_off::<L>(tries, name, at, called);
    }
}

fn cut_off<L: Lock<Real>>(tries: &mut Tries, name: &str, at: usize, called: &str) {
    const FOR_US: u64 = 50_000;
    const TICK_US: u64 = 200;

    let count = wake::there().min(4);
    let lock = Apart(L::NEW);
    let places = [const { Apart(L::NEW_PLACE) }; MOST];
    // Written behind the lock.
    let taken = Apart(AtomicU64::new(0));
    let is = Apart(AtomicUsize::new(OUTSIDE));
    let [absences, others_waited, taken_meanwhile, longest_wait] = [const { AtomicU64::new(0) }; 4];

    run::on(first(count), "cut_off", LIMIT_US, &|place| {
        let is_cut_off = place == count - 1;
        let turns = || {
            let begin = cpu::now();
            let mut longest = 0;
            while cpu::now() - begin < apic::from_us(FOR_US) {
                if is_cut_off {
                    is.0.store(WAITS, Relaxed);
                }
                let asked = cpu::now();
                // SAFETY: each CPU has a place of its own, that outlives the lock.
                unsafe { lock.0.lock(&places[place].0) };
                longest = longest.max(cpu::now() - asked);
                if is_cut_off {
                    is.0.store(HOLDS, Relaxed);
                }
                taken.0.store(taken.0.load(Relaxed) + 1, Release);
                work();
                // Before the lock is given back: afterwards others can have it.
                if is_cut_off {
                    is.0.store(OUTSIDE, Relaxed);
                }
                // SAFETY: taken above, with the same place.
                unsafe { lock.0.unlock(&places[place].0) };
                work();
            }
            if !is_cut_off {
                longest_wait.fetch_max(longest, Relaxed);
            }
        };
        if !is_cut_off {
            return turns();
        }
        let away = || {
            if is.0.load(Relaxed) != at {
                return;
            }
            let before = taken.0.load(Acquire);
            let begin = cpu::now();
            while cpu::now() - begin < apic::from_us(AWAY_US) {
                core::hint::spin_loop();
            }
            let meanwhile = taken.0.load(Acquire) - before;
            absences.fetch_add(1, Relaxed);
            taken_meanwhile.fetch_add(meanwhile, Relaxed);
            // Each of them got it once at most, and from then on all have waited.
            let waited = meanwhile < count as u64;
            others_waited.fetch_add(u64::from(waited), Relaxed);
        };
        run::with_ticks(TICK_US, &away, turns);
    });

    let [absences, others_waited, taken_meanwhile, longest_wait] =
        [absences, others_waited, taken_meanwhile, longest_wait].map(AtomicU64::into_inner);
    print!(
        "CUT_OFF lock={name} at={called} cpus={count} away_us={AWAY_US} absences={absences} \
         others_waited={others_waited} taken_meanwhile={taken_meanwhile} \
         longest_wait_of_others_us={}",
        apic::to_us(longest_wait)
    );
    // While it waits all others are held up only if the lock goes round in the order of arrival. It
    // counts as waiting a little before it has come.
    let in_order = matches!(name, "ticket" | "mcs" | "clh");
    tries.ends(match at {
        NEVER => absences == 0,
        HOLDS => absences > 0 && taken_meanwhile == 0,
        _ => absences > 0 && (others_waited * 2 > absences) == in_order,
    });
}

/// Less than a microsecond.
fn work() {
    for _ in 0..10 {
        core::hint::spin_loop();
    }
}
