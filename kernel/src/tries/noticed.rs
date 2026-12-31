// SPDX-License-Identifier: GPL-2.0-or-later
//! The check of the library that notices locks taken in different orders, and an interrupt that wants a
//! lock held with interrupts on. It is asked before each wait, and whoever is told does not wait: so
//! nobody has to stand still here.

use core::sync::atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed};

use two_at_once::memory::Real;
use two_at_once::order::Order;
use two_at_once::{Lock, TryLock};

use super::standstill::{AnyLock, FIRST_ALONE_US, lock_within};
use super::{Apart, LIMIT_US, Tries, counts, first};
use crate::cpu::{self, MOST};
use crate::run::{self, Meeting};
use crate::{apic, wake};

/// The kind of a lock is its number + 1, 0 stands for an interrupt.
type Check = Order<Real, MOST, { MOST + 1 }>;

/// Nobody waits so long, unless all stand still.
const GIVE_UP_US: u64 = 1_000_000;

pub fn all(tries: &mut Tries) {
    one_after_the_other(tries);
    at_the_same_time(tries);
    interrupts(tries);
}

/// The first and the second lock of a CPU in a circle.
fn in_circle(place: usize, count: usize) -> (usize, usize) {
    (place, (place + 1) % count)
}

/// Each CPU is done before the next one begins, so nobody could ever wait. The last one closes the
/// circle.
fn one_after_the_other(tries: &mut Tries) {
    for count in counts().filter(|count| *count > 1) {
        let check = Check::NEW;
        let noticed = AtomicUsize::new(0);
        let mut noticed_before_last = 0;
        for place in 0..count {
            noticed_before_last = noticed.load(Relaxed);
            run::on(&[place], "noticed", LIMIT_US, &|_| {
                let (one, other) = in_circle(place, count);
                for lock in [one, other] {
                    let circle = check.takes(place, lock + 1, false).is_err();
                    noticed.fetch_add(usize::from(circle), Relaxed);
                }
                check.gave_back(place, other + 1);
                check.gave_back(place, one + 1);
            });
        }
        let noticed = noticed.into_inner();
        print!("NOTICED order=circle one_after_the_other cpus={count} noticed={noticed}");
        tries.ends(noticed == 1 && noticed_before_last == 0);
    }
}

fn at_the_same_time(tries: &mut Tries) {
    const ROUNDS: usize = 200;

    for (name, in_one_order) in [("circle", false), ("one", true)] {
        for count in counts().filter(|count| *count > 1) {
            let locks = [const { Apart(AnyLock::NEW) }; MOST];
            let meeting = Meeting::new(count);
            let stood_still = AtomicUsize::new(0);
            let mut rounds_noticed = 0;
            for _ in 0..ROUNDS {
                // What it has told once it does not tell again.
                let check = Check::NEW;
                let noticed = AtomicUsize::new(0);
                run::on(first(count), "noticed", LIMIT_US, &|place| {
                    let (one, other) = in_circle(place, count);
                    let (one, other) = if in_one_order {
                        (one.min(other), one.max(other))
                    } else {
                        (one, other)
                    };
                    let begin = meeting.meet() + apic::from_us(1);
                    while cpu::now() < begin {}
                    let circle = check.takes(place, one + 1, false);
                    assert!(circle.is_ok(), "a circle with a single lock");
                    // SAFETY: this lock needs no place, and is given back below.
                    unsafe { locks[one].0.lock(&()) };
                    let second = cpu::now() + apic::from_us(FIRST_ALONE_US);
                    while cpu::now() < second {
                        core::hint::spin_loop();
                    }
                    if check.takes(place, other + 1, false).is_err() {
                        noticed.fetch_add(1, Relaxed);
                    } else {
                        if lock_within(&locks[other].0, GIVE_UP_US) {
                            // SAFETY: taken just before.
                            unsafe { locks[other].0.unlock(&()) };
                        } else {
                            stood_still.fetch_add(1, Relaxed);
                        }
                        check.gave_back(place, other + 1);
                    }
                    // SAFETY: taken above.
                    unsafe { locks[one].0.unlock(&()) };
                    check.gave_back(place, one + 1);
                });
                rounds_noticed += usize::from(noticed.into_inner() > 0);
            }
            let stood_still = stood_still.into_inner();
            print!(
                "NOTICED order={name} cpus={count} rounds={ROUNDS} \
                 rounds_noticed={rounds_noticed} stood_still={stood_still}"
            );
            let expected = if in_one_order { 0 } else { ROUNDS };
            tries.ends(rounds_noticed == expected && stood_still == 0);
        }
    }
}

/// The first CPU takes the lock in its code, and the last one in the interrupt of its timer. That can be
/// the same CPU.
fn interrupts(tries: &mut Tries) {
    const LOCK: usize = 1;
    const TICK_US: u64 = 50;
    const FOR_US: u64 = 5_000;

    for (name, interrupts_on) in [("on", true), ("off", false)] {
        for count in (1..=2).filter(|count| *count <= wake::there()) {
            let lock = Apart(AnyLock::NEW);
            let check = Check::NEW;
            let over = AtomicBool::new(false);
            let [taken, ticks, noticed, stood_still] = [const { AtomicUsize::new(0) }; 4];
            // Takes the lock and gives it back, if nothing speaks against it.
            let turn = |place, on| {
                if check.takes(place, LOCK, on).is_err() {
                    noticed.fetch_add(1, Relaxed);
                    over.store(true, Relaxed);
                    return;
                }
                if lock_within(&lock.0, GIVE_UP_US) {
                    // SAFETY: taken just before.
                    unsafe { lock.0.unlock(&()) };
                } else {
                    stood_still.fetch_add(1, Relaxed);
                }
                check.gave_back(place, LOCK);
            };
            run::on(first(count), "noticed", LIMIT_US, &|place| {
                let tick = || {
                    if !over.load(Relaxed) {
                        ticks.fetch_add(1, Relaxed);
                        let cut_off = check.interrupt_begins(place);
                        turn(place, false);
                        check.interrupt_ends(place, cut_off);
                    }
                };
                let code = || {
                    let begin = cpu::now();
                    while cpu::now() - begin < apic::from_us(FOR_US) && !over.load(Relaxed) {
                        if place != 0 {
                            core::hint::spin_loop();
                            continue;
                        }
                        if !interrupts_on {
                            cpu::interrupts_off();
                        }
                        turn(place, interrupts_on);
                        cpu::interrupts_on();
                        taken.fetch_add(1, Relaxed);
                    }
                };
                if place == count - 1 {
                    run::with_ticks(TICK_US, &tick, code);
                } else {
                    code();
                }
            });
            let [taken, ticks, noticed, stood_still] =
                [taken, ticks, noticed, stood_still].map(AtomicUsize::into_inner);
            print!(
                "NOTICED interrupts={name} cpus={count} taken={taken} ticks={ticks} \
                 noticed={noticed} stood_still={stood_still}"
            );
            tries.ends(ticks > 0 && (noticed == 1) == interrupts_on && stood_still == 0);
        }
    }
}
