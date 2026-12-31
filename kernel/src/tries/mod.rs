// SPDX-License-Identifier: GPL-2.0-or-later
//! What docs/plan.md wants to see tried in the machine.

mod cut_off;
mod interrupts;
mod locks;
mod noticed;
pub mod order;
mod pages;
pub mod standstill;
pub mod stock;
mod structures;
mod without;

use core::sync::atomic::{AtomicU64, Ordering::Relaxed};

use which_page_next::memory_map::MemoryMap;

use crate::cpu::{self, MOST};
use crate::{apic, run, wake};

/// For one try with any number of CPUs. It takes a second at most, without KVM too.
const LIMIT_US: u64 = 20_000_000;

/// Calls a generic function for every lock of the library: `name::<Lock>(arguments, "name")`.
macro_rules! for_every_lock {
    ($function:ident($($argument:expr),*)) => {{
        use two_at_once::memory::Real;
        use two_at_once::{clh, exchange, mcs, read_first, ticket};
        $function::<exchange::Exchange<Real>>($($argument,)* "exchange");
        $function::<read_first::ReadFirst<Real>>($($argument,)* "read_first");
        $function::<read_first::ReadFirst<Real, 256>>($($argument,)* "growing_pauses");
        $function::<ticket::Ticket<Real>>($($argument,)* "ticket");
        $function::<mcs::Mcs<Real>>($($argument,)* "mcs");
        $function::<clh::Clh<Real>>($($argument,)* "clh");
    }};
}

pub(crate) use for_every_lock;

/// Two lines of the cache, because the CPU may fetch the neighbour of a line with it.
#[repr(align(128))]
pub struct Apart<T>(pub T);

pub struct Tries {
    made: u64,
    as_expected: u64,
    /// When the last one ended.
    ended: u64,
}

impl Tries {
    /// Ends the line that says what came out.
    fn ends(&mut self, as_expected: bool) {
        self.made += 1;
        self.as_expected += u64::from(as_expected);
        let now = cpu::now();
        println!(
            " ms={} {}",
            apic::to_us(now - self.ended) / 1000,
            if as_expected { "ok" } else { "NOT_EXPECTED" }
        );
        self.ended = now;
    }
}

/// The CPUs with the numbers from 0 on.
pub fn first(count: usize) -> &'static [usize] {
    const ALL: [usize; MOST] = {
        let mut all = [0; MOST];
        let mut number = 0;
        while number < MOST {
            all[number] = number;
            number += 1;
        }
        all
    };
    &ALL[..count]
}

/// The numbers of CPUs that the tries are made with.
fn counts() -> impl Iterator<Item = usize> {
    [1, 2, 3, 4, 8]
        .into_iter()
        .filter(|count| *count <= wake::there())
}

pub fn all(map: &MemoryMap) -> bool {
    let mut tries = Tries {
        made: 0,
        as_expected: 0,
        ended: cpu::now(),
    };
    take_part(&mut tries);
    interrupts::all(&mut tries);
    timer_too_late(&mut tries);
    interrupt_before_halt(&mut tries);
    without::all(&mut tries);
    order::all(&mut tries);
    locks::all(&mut tries);
    cut_off::all(&mut tries);
    standstill::all(&mut tries);
    noticed::all(&mut tries);
    structures::all(&mut tries);
    pages::with_lock(&mut tries, map);
    stock::all(&mut tries, map);
    // A broken list leads to any address, and with KVM the memory belongs to a real computer.
    if cpu::is_emulated() {
        pages::without_lock(&mut tries, map);
    } else {
        println!("PAGES lock=none not_with_kvm");
    }
    order::clocks();
    order::print_largest_difference();
    println!("TRIES {} as_expected={}", tries.made, tries.as_expected);
    tries.made == tries.as_expected
}

/// Every number of CPUs, and each of them alone: whether those that are called take part and nobody else,
/// and whether none begins before the last one has come.
fn take_part(tries: &mut Tries) {
    let all = first(wake::there());
    let mut runs = 0;
    let mut wrong = 0;
    for cpus in (1..=all.len())
        .map(|count| &all[..count])
        .chain(all.chunks(1))
    {
        let took_part = AtomicU64::new(0);
        let too_early = AtomicU64::new(0);
        run::on(cpus, "take_part", LIMIT_US, &|place| {
            too_early.fetch_add(u64::from(run::ready() != cpus.len()), Relaxed);
            // Each CPU adds a byte of its own.
            took_part.fetch_add((place as u64 + 1) << (8 * cpu::this().number()), Relaxed);
        });
        let expected = cpus
            .iter()
            .enumerate()
            .map(|(place, cpu)| (place as u64 + 1) << (8 * cpu))
            .sum();
        runs += 1;
        wrong += u64::from(took_part.load(Relaxed) != expected || too_early.load(Relaxed) > 0);
    }
    print!("TAKE_PART runs={runs} wrong={wrong}");
    tries.ends(wrong == 0);
}

/// Each CPU sets its timer to a time that is over. The interrupt has to come all the same.
fn timer_too_late(tries: &mut Tries) {
    const GIVE_UP_US: u64 = 100_000;

    let count = wake::there();
    let missing = AtomicU64::new(0);
    run::on(first(count), "timer", LIMIT_US, &|_| {
        let came = &cpu::this().timer_came;
        came.store(0, Relaxed);
        let begin = cpu::now();
        apic::set_timer(begin);
        while came.load(Relaxed) == 0 {
            if cpu::now() - begin > apic::from_us(GIVE_UP_US) {
                missing.fetch_add(1, Relaxed);
                break;
            }
            core::hint::spin_loop();
        }
    });
    let missing = missing.into_inner();
    print!("TIMER set_to=before_now cpus={count} missing={missing}");
    tries.ends(missing == 0);
}

/// The interrupt that ends a halt comes when the CPU has looked for it already, but does not halt yet. If
/// it is missed there is no other one, and the limit in time ends the machine.
fn interrupt_before_halt(tries: &mut Tries) {
    const ROUNDS: usize = 10;
    const COMES_US: u64 = 50;
    const LOOKS_US: u64 = 100;

    let count = wake::there();
    run::on(first(count), "halt", 1_000_000, &|_| {
        let came = &cpu::this().timer_came;
        for _ in 0..ROUNDS {
            came.store(0, Relaxed);
            apic::set_timer(cpu::now() + apic::from_us(COMES_US));
            cpu::sleep_until(|| {
                let has_come = came.load(Relaxed) != 0;
                let begin = cpu::now();
                while cpu::now() - begin < apic::from_us(LOOKS_US) {
                    core::hint::spin_loop();
                }
                has_come
            });
            cpu::interrupts_on();
        }
    });
    print!("HALT interrupt=before_it cpus={count} rounds={ROUNDS}");
    tries.ends(true);
}
