// SPDX-License-Identifier: GPL-2.0-or-later
//! Ways in which CPUs wait for each other for good. Each wait here has an end in time, so that the try
//! goes on: whoever gives up would have waited for ever.

use core::sync::atomic::{AtomicU64, AtomicUsize, Ordering::Relaxed};

use two_at_once::exchange::Exchange;
use two_at_once::mcs::Mcs;
use two_at_once::memory::Real;
use two_at_once::read_first::ReadFirst;
use two_at_once::ticket::Ticket;
use two_at_once::{Lock, TryLock};

use super::order::Together;
use super::{Apart, LIMIT_US, Tries, counts, first, for_every_lock};
use crate::run;
use crate::{apic, cpu};

pub(super) type AnyLock = Exchange<Real>;

/// How long a CPU has its first lock before it asks for the second. The clocks by which they begin can
/// be half a microsecond apart: with less than that one is done before the others begin.
pub(super) const FIRST_ALONE_US: u64 = 3;

pub fn all(tries: &mut Tries) {
    interrupts_on(tries);
    for_every_lock!(off_while_waiting(tries));
    off_while_holding::<Exchange<Real>>(tries, "exchange");
    off_while_holding::<ReadFirst<Real>>(tries, "read_first");
    off_while_holding::<Ticket<Real>>(tries, "ticket");
    off_while_holding::<Mcs<Real>>(tries, "mcs");
    circles(tries);
    holder_ends(tries);
}

/// Takes the lock, or gives up after so many microseconds.
pub(super) fn lock_within(lock: &AnyLock, us: u64) -> bool {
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
pub fn work() {
    for _ in 0..20 {
        core::hint::spin_loop();
    }
}

/// A number of turns would take very long: whoever waits for itself holds up all others.
const FOR_US: u64 = 50_000;
const TICK_US: u64 = 50;

/// The timer of each CPU wants the lock that the code it cuts off takes again and again, with
/// interrupts on.
fn interrupts_on(tries: &mut Tries) {
    const GIVE_UP_US: u64 = 200;

    for count in counts() {
        let lock = Apart(AnyLock::NEW);
        let [taken, ticks, stuck] = [const { AtomicUsize::new(0) }; 3];
        // Number of the CPU that holds it outside of an interrupt, plus 1.
        let holder = Apart(AtomicUsize::new(0));
        run::on(first(count), "interrupts_on", LIMIT_US, &|place| {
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
                    // SAFETY: this lock needs no place, and is given back below.
                    unsafe { lock.0.lock(&()) };
                    holder.0.store(place + 1, Relaxed);
                    work();
                    holder.0.store(0, Relaxed);
                    // SAFETY: taken above.
                    unsafe { lock.0.unlock(&()) };
                }
                taken.fetch_add(turns, Relaxed);
            });
        });
        let [taken, ticks, stuck] = [taken, ticks, stuck].map(AtomicUsize::into_inner);
        print!(
            "INTERRUPT lock=exchange interrupts=on cpus={count} taken={taken} ticks={ticks} \
             waits_for_itself={stuck}"
        );
        tries.ends(stuck > 0);
    }
}

/// Off from before the lock is asked for until it is given back. In a queue it has to be like this: an
/// interrupt would stand behind the code that it cuts off. Returns the time since when they are off.
///
/// Nobody else uses the place, and it outlives the lock.
pub fn take_while_waiting<L: Lock<Real>>(lock: &L, place: &L::Place) -> u64 {
    cpu::interrupts_off();
    let since = cpu::now();
    // SAFETY: said above.
    unsafe { lock.lock(place) };
    since
}

/// Off only while the lock is held. A CPU that does not get it at once lets interrupts in before it asks
/// again, so it never stands in a queue.
pub fn take_while_holding<L: TryLock<Real>>(lock: &L, place: &L::Place) -> u64 {
    loop {
        cpu::interrupts_off();
        let since = cpu::now();
        // SAFETY: as above.
        if unsafe { lock.try_lock(place) } {
            return since;
        }
        cpu::interrupts_on();
        core::hint::spin_loop();
    }
}

fn off_while_waiting<L: Lock<Real>>(tries: &mut Tries, name: &str) {
    interrupts_off::<L>(tries, name, "while_waiting", take_while_waiting);
}

fn off_while_holding<L: TryLock<Real>>(tries: &mut Tries, name: &str) {
    interrupts_off::<L>(tries, name, "while_holding", take_while_holding);
}

/// The same with interrupts off. `take` comes back with the lock. Nobody gives up here, so a CPU that waits for itself ends the machine.
fn interrupts_off<L: Lock<Real>>(
    tries: &mut Tries,
    name: &str,
    off: &str,
    take: impl Fn(&L, &L::Place) -> u64 + Sync,
) {
    for count in counts() {
        let lock = Apart(L::NEW);
        // One for the code and one for the interrupt.
        let places = [const { [const { Apart(L::NEW_PLACE) }; 2] }; cpu::MOST];
        let longest_off = AtomicU64::new(0);
        let [taken, ticks] = [const { AtomicUsize::new(0) }; 2];
        // Written behind the lock, in the interrupt too.
        let behind = Apart(AtomicUsize::new(0));
        let add = || behind.0.store(behind.0.load(Relaxed) + 1, Relaxed);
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
                let mut turns = 0;
                let mut longest = 0;
                while cpu::now() - begin < apic::from_us(FOR_US) {
                    turns += 1;
                    let since = take(&lock.0, &own.0);
                    add();
                    work();
                    // SAFETY: `take` has taken it with this place.
                    unsafe { lock.0.unlock(&own.0) };
                    longest = longest.max(cpu::now() - since);
                    cpu::interrupts_on();
                }
                longest_off.fetch_max(longest, Relaxed);
                taken.fetch_add(turns, Relaxed);
            });
        });
        let [taken, ticks, behind] = [taken, ticks, behind.0].map(AtomicUsize::into_inner);
        let lost = (taken + ticks).abs_diff(behind);
        print!(
            "INTERRUPT lock={name} interrupts=off_{off} cpus={count} taken={taken} ticks={ticks} \
             lost={lost} longest_off_us={}",
            apic::to_us(longest_off.into_inner())
        );
        // More than one for each CPU: the timer has to be set again each time.
        tries.ends(ticks > count && lost == 0);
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
            let together = Together::new(count);
            let given_up = AtomicUsize::new(0);
            let rounds = AtomicU64::new(0);
            run::on(first(count), "circles", LIMIT_US, &|place| {
                let next = (place + 1) % count;
                let (one, other) = if in_one_order {
                    (place.min(next), place.max(next))
                } else {
                    (place, next)
                };
                together.compare(place);
                for _ in 0..ROUNDS {
                    let before = given_up.load(Relaxed);
                    let begin = together.agree(place, apic::from_us(1));
                    while cpu::now() < begin {}
                    // SAFETY: this lock needs no place, and both are given back below.
                    unsafe { locks[one].0.lock(&()) };
                    let second = cpu::now() + apic::from_us(FIRST_ALONE_US);
                    while cpu::now() < second {
                        core::hint::spin_loop();
                    }
                    if lock_within(&locks[other].0, give_up_us) {
                        // SAFETY: taken just before.
                        unsafe { locks[other].0.unlock(&()) };
                    } else {
                        given_up.fetch_add(1, Relaxed);
                    }
                    // SAFETY: taken above.
                    unsafe { locks[one].0.unlock(&()) };
                    together.meeting.meet();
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
