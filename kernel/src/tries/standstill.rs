// SPDX-License-Identifier: GPL-2.0-or-later
//! Ways in which CPUs wait for each other for good. Each wait here has an end in time, so that the try
//! goes on: whoever gives up would have waited for ever.

use core::sync::atomic::{AtomicU64, AtomicUsize, Ordering::Relaxed};

use two_at_once::exchange::Exchange;
use two_at_once::memory::Real;
use two_at_once::{Lock, TryLock};

use super::{Apart, LIMIT_US, Tries, counts, first};
use crate::run::{self, Meeting};
use crate::{apic, cpu};

type AnyLock = Exchange<Real>;

pub fn all(tries: &mut Tries) {
    interrupts(tries);
    circles(tries);
    holder_ends(tries);
}

/// Takes the lock, or gives up after so many microseconds.
fn lock_within(lock: &AnyLock, us: u64) -> bool {
    let begin = cpu::now();
    let limit = apic::from_us(us);
    loop {
        // SAFETY: this lock needs no place.
        if unsafe { lock.try_lock(&()) } {
            return true;
        }
        if cpu::now() - begin > limit {
            return false;
        }
        core::hint::spin_loop();
    }
}

/// So that a lock is held for a part of the time.
fn work() {
    for _ in 0..20 {
        core::hint::spin_loop();
    }
}

/// The timer of each CPU wants the lock that the code it cuts off takes again and again.
fn interrupts(tries: &mut Tries) {
    /// A number of turns would take very long: whoever waits for itself holds up all others.
    const FOR_US: u64 = 50_000;
    const TICK_US: u64 = 50;
    const GIVE_UP_US: u64 = 200;

    for (name, off_while_holding) in [("on", false), ("off_while_holding", true)] {
        for count in counts() {
            let lock = Apart(AnyLock::NEW);
            let [taken, ticks, stuck] = [const { AtomicUsize::new(0) }; 3];
            // Number of the CPU that holds it outside of an interrupt, plus 1.
            let holder = Apart(AtomicUsize::new(0));
            run::on(first(count), "interrupts", LIMIT_US, &|place| {
                let tick = || {
                    ticks.fetch_add(1, Relaxed);
                    // Nobody but this CPU writes its number, so this cannot change meanwhile.
                    if holder.0.load(Relaxed) == place + 1 {
                        let got_it = lock_within(&lock.0, GIVE_UP_US);
                        assert!(!got_it, "two hold the lock");
                        stuck.fetch_add(1, Relaxed);
                    } else if lock_within(&lock.0, GIVE_UP_US) {
                        // SAFETY: taken just before.
                        unsafe { lock.0.unlock(&()) };
                    }
                };
                run::with_ticks(TICK_US, &tick, || {
                    let begin = cpu::now();
                    let mut turns = 0;
                    while cpu::now() - begin < apic::from_us(FOR_US) {
                        turns += 1;
                        if off_while_holding {
                            cpu::interrupts_off();
                        }
                        // SAFETY: this lock needs no place, and is given back below.
                        unsafe { lock.0.lock(&()) };
                        holder.0.store(place + 1, Relaxed);
                        work();
                        holder.0.store(0, Relaxed);
                        // SAFETY: taken above.
                        unsafe { lock.0.unlock(&()) };
                        if off_while_holding {
                            cpu::interrupts_on();
                        }
                    }
                    taken.fetch_add(turns, Relaxed);
                });
            });
            let [taken, ticks, stuck] = [taken, ticks, stuck].map(AtomicUsize::into_inner);
            print!(
                "INTERRUPT interrupts={name} cpus={count} taken={taken} ticks={ticks} \
                 waits_for_itself={stuck}"
            );
            tries.ends(ticks > 0 && (stuck > 0) != off_while_holding);
        }
    }
}

/// Each CPU takes the lock with its own number, then the next one. The last one's next is the first.
fn circles(tries: &mut Tries) {
    const ROUNDS: usize = 200;

    // In one order nobody has to give up. The time there is for a CPU that the machine underneath has
    // taken away for a while.
    for (name, in_one_order, give_up_us) in [("circle", false, 100), ("one", true, 1_000_000)] {
        for count in counts().filter(|count| *count > 1) {
            let locks = [const { Apart(AnyLock::NEW) }; cpu::MOST];
            let meeting = Meeting::new(count);
            let given_up = AtomicUsize::new(0);
            let rounds = AtomicU64::new(0);
            run::on(first(count), "circles", LIMIT_US, &|place| {
                let next = (place + 1) % count;
                let (one, other) = if in_one_order {
                    (place.min(next), place.max(next))
                } else {
                    (place, next)
                };
                for _ in 0..ROUNDS {
                    let before = given_up.load(Relaxed);
                    let begin = meeting.meet() + apic::from_us(1);
                    while cpu::now() < begin {}
                    // SAFETY: this lock needs no place, and both are given back below.
                    unsafe { locks[one].0.lock(&()) };
                    work();
                    if lock_within(&locks[other].0, give_up_us) {
                        // SAFETY: taken just before.
                        unsafe { locks[other].0.unlock(&()) };
                    } else {
                        given_up.fetch_add(1, Relaxed);
                    }
                    // SAFETY: taken above.
                    unsafe { locks[one].0.unlock(&()) };
                    meeting.meet();
                    if place == 0 && given_up.load(Relaxed) > before {
                        rounds.fetch_add(1, Relaxed);
                    }
                }
            });
            let given_up = given_up.into_inner();
            print!(
                "TWO_LOCKS order={name} cpus={count} rounds={ROUNDS} rounds_with_standstill={} \
                 given_up={given_up}",
                rounds.into_inner()
            );
            tries.ends((given_up > 0) != in_one_order);
        }
    }
}

/// One CPU goes back to its halt with the lock in its hands.
fn holder_ends(tries: &mut Tries) {
    const GIVE_UP_US: u64 = 1_000;

    for count in counts().filter(|count| *count > 1) {
        let lock = Apart(AnyLock::NEW);
        let last = count - 1;
        run::on(&[last], "holder_ends", LIMIT_US, &|_| {
            // SAFETY: this lock needs no place. It is never given back, which is what is tried.
            unsafe { lock.0.lock(&()) };
        });
        let got_it = AtomicUsize::new(0);
        run::on(first(last), "holder_ended", LIMIT_US, &|_| {
            got_it.fetch_add(usize::from(lock_within(&lock.0, GIVE_UP_US)), Relaxed);
        });
        let got_it = got_it.into_inner();
        print!("HOLDER_ENDS cpus={count} waited={last} got_it={got_it}");
        tries.ends(got_it == 0);
    }
}
