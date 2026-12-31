// SPDX-License-Identifier: GPL-2.0-or-later
//! One CPU is cut off by its timer and stays away for a while, as if the machine underneath had given
//! its time to somebody else: while it holds the lock, or while it waits for it. How often do the others
//! get the lock meanwhile?

use core::sync::atomic::{
    AtomicU64, AtomicUsize,
    Ordering::{Acquire, Relaxed, Release},
};

use two_at_once::Lock;
use two_at_once::memory::Real;

use super::{Apart, LIMIT_US, Tries, first, for_every_lock};
use crate::cpu::{self, MOST};
use crate::{apic, run, wake};

/// Where the CPU is that is cut off.
const OUTSIDE: usize = 0;
const WAITS: usize = 1;
const HOLDS: usize = 2;

const AWAY_US: u64 = 200;

pub fn all(tries: &mut Tries) {
    if wake::there() < 3 {
        return;
    }
    for_every_lock!(cut_off(tries));
}

/// Absences in one place, and what the others did in them.
struct Absences {
    number: AtomicU64,
    /// Those in which each of the others got the lock once at most: from then on all have waited.
    others_waited: AtomicU64,
    taken: AtomicU64,
}

fn cut_off<L: Lock<Real>>(tries: &mut Tries, name: &str) {
    const FOR_US: u64 = 50_000;
    const TICK_US: u64 = 300;

    let count = wake::there().min(4);
    let lock = Apart(L::NEW);
    let places = [const { Apart(L::NEW_PLACE) }; MOST];
    // Written behind the lock.
    let taken = Apart(AtomicU64::new(0));
    let is = Apart(AtomicUsize::new(OUTSIDE));
    let absences = [const {
        Absences {
            number: AtomicU64::new(0),
            others_waited: AtomicU64::new(0),
            taken: AtomicU64::new(0),
        }
    }; 3];

    run::on(first(count), "cut_off", LIMIT_US, &|place| {
        let is_cut_off = place == count - 1;
        let turns = || {
            let begin = cpu::now();
            while cpu::now() - begin < apic::from_us(FOR_US) {
                if is_cut_off {
                    is.0.store(WAITS, Relaxed);
                }
                // SAFETY: each CPU has a place of its own, that outlives the lock.
                unsafe { lock.0.lock(&places[place].0) };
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
        };
        if !is_cut_off {
            return turns();
        }
        let away = || {
            let absences = &absences[is.0.load(Relaxed)];
            let before = taken.0.load(Acquire);
            let begin = cpu::now();
            while cpu::now() - begin < apic::from_us(AWAY_US) {
                core::hint::spin_loop();
            }
            let meanwhile = taken.0.load(Acquire) - before;
            absences.number.fetch_add(1, Relaxed);
            absences.taken.fetch_add(meanwhile, Relaxed);
            let waited = meanwhile < count as u64;
            absences.others_waited.fetch_add(u64::from(waited), Relaxed);
        };
        run::with_ticks(TICK_US, &away, turns);
    });

    print!("CUT_OFF lock={name} cpus={count} away_us={AWAY_US}");
    let absences = absences.map(|absences| {
        [absences.number, absences.others_waited, absences.taken].map(AtomicU64::into_inner)
    });
    for (at, [number, waited, taken]) in ["outside", "waits", "holds"].iter().zip(absences) {
        print!(" {at}={number} others_waited={waited} taken_meanwhile={taken}");
    }
    // With the lock in its hands nobody else gets it, whatever the lock. While it waits that is so only
    // if the lock goes round in the order of arrival. It counts as waiting a little before it has come.
    let in_order = matches!(name, "ticket" | "mcs" | "clh");
    let [_, [waits, others_waited, _], [holds, _, taken]] = absences;
    let as_said = (others_waited * 2 > waits) == in_order;
    tries.ends(holds > 0 && taken == 0 && waits > 0 && as_said);
}

/// Less than a microsecond.
fn work() {
    for _ in 0..10 {
        core::hint::spin_loop();
    }
}
