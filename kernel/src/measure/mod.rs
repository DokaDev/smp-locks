// SPDX-License-Identifier: GPL-2.0-or-later
//! The times of docs/plan.md, "Measurements". Prints one row for each, and tools/join.py makes one table
//! of several boots.
//!
//! What several CPUs do at once goes on for a fixed time and not for a number of turns: with fewer real
//! CPUs than the machine has, one turn can take a thousand times as long. Each row says how much the
//! slowest and the fastest CPU have done, not only all together.

mod alone;
mod contended;
mod handed_over;
mod interrupts_off;
mod pages;
mod structures;

use core::arch::asm;
use core::fmt;
use core::ops::Range;
use core::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};

use page_allocators::memory_map::MemoryMap;

use crate::cpu::{self, MOST};
use crate::run::{self, Meeting};
use crate::tries::order::{clocks, print_largest_difference};
use crate::tries::{Apart, first};
use crate::{apic, wake};

/// For one row.
const LIMIT_US: u64 = 5_000_000;
/// How long the CPUs of a row are at it.
const FOR_US: u64 = 10_000;
/// The same with fewer real CPUs, twice for each lock: the machine underneath has to take CPUs away many
/// times in it.
const SHARED_FOR_US: u64 = 500_000;

/// As in `for_every_lock`.
const LOCKS: [&str; 6] = [
    "exchange",
    "read_first",
    "growing_pauses",
    "ticket",
    "mcs",
    "clh",
];

pub struct Rows {
    /// In the order of this boot, so that over several boots none is always the first.
    locks: [&'static str; LOCKS.len()],
    lock: &'static str,
    long_work: u64,
    printed: u32,
    failed: u32,
}

impl Rows {
    /// Calls `rows` once for each lock. Whoever calls a function for all locks in there leaves those out
    /// of which it is not the turn.
    fn for_each_lock(&mut self, mut rows: impl FnMut(&mut Self)) {
        for lock in self.locks {
            self.lock = lock;
            rows(self);
        }
    }

    fn print(&mut self, name: fmt::Arguments, columns: fmt::Arguments) {
        self.printed += 1;
        println!("ROW {name} | {columns}");
    }

    /// Something was wrong with the row before.
    fn check(&mut self, good: bool) {
        if !good {
            self.failed += 1;
            println!("FAILED the row before");
        }
    }
}

/// Whether nothing was wrong. With `shared` only what is to be seen with fewer real CPUs.
pub fn all(map: &MemoryMap, shared: bool) -> bool {
    let mut rows = Rows {
        locks: LOCKS,
        lock: "",
        long_work: long_work(),
        printed: 0,
        failed: 0,
    };
    let mut mixed = cpu::now();
    for last in (1..LOCKS.len()).rev() {
        mixed = mixed.wrapping_mul(0x9e37_79b9_7f4a_7c15) ^ mixed >> 29;
        rows.locks.swap(last, (mixed >> 32) as usize % (last + 1));
    }
    print!(
        "MEASURE cpus={} shared={shared} rounds={} order=",
        wake::there(),
        rows.long_work
    );
    rows.locks.iter().for_each(|lock| print!("{lock},"));
    println!();

    clocks();
    if shared {
        contended::all(&mut rows, &[wake::there()], SHARED_FOR_US);
    } else {
        alone::all(&mut rows);
        handed_over::all(&mut rows);
        contended::all(&mut rows, numbers(), FOR_US);
        interrupts_off::all(&mut rows);
        pages::all(&mut rows, map);
        structures::all(&mut rows);
    }
    clocks();
    print_largest_difference();
    println!("MEASURE_END rows={} failed={}", rows.printed, rows.failed);
    rows.failed == 0
}

/// The numbers of CPUs that are measured.
fn numbers() -> &'static [usize] {
    const ALL: [usize; 4] = [1, 2, 4, 8];
    &ALL[..ALL.iter().filter(|count| **count <= wake::there()).count()]
}

/// Steps of the clock, divided by a number of turns, in ns.
struct Ns(u64, u64);

impl fmt::Display for Ns {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        let ps = apic::to_ps(self.0) / self.1.max(1);
        write!(f, "{}.{:02}", ps / 1000, ps % 1000 / 10)
    }
}

/// Rounds of `work` that take 1 us, so that they are the same number in all rows of a boot.
fn long_work() -> u64 {
    const ROUNDS: u64 = 1_000;

    let steps = (0..100).map(|_| {
        let begin = cpu::now_in_order();
        work(ROUNDS);
        cpu::now_in_order() - begin
    });
    ROUNDS * apic::from_us(1) / steps.min().unwrap_or(1)
}

/// So many rounds that touch no memory. Each has to wait for the product of the one before, so that the time
/// is that of the multiplications. A loop that only counts took about twice as long with some locks as with
/// others. Where in a line it lay is the likely reason, so this one begins with a line.
fn work(rounds: u64) {
    if rounds > 0 {
        // SAFETY: only registers.
        unsafe {
            asm!(
                ".balign 64",
                "2:",
                "imul {product}, {product}",
                "imul {product}, {product}",
                "imul {product}, {product}",
                "imul {product}, {product}",
                "dec {rounds}",
                "jnz 2b",
                product = inout(reg) 3_u64 => _,
                rounds = inout(reg) rounds => _,
                options(nomem, nostack)
            );
        }
    }
}

/// What the CPUs of a row have done in the same time.
struct Rate {
    turns: [u64; MOST],
    steps: u64,
}

/// All begin together and go on until the timer of the first one ends it. `turn` says whether it counts.
fn rate(count: usize, us: u64, turn: impl Fn(usize) -> bool + Sync) -> Rate {
    let over = Apart(AtomicBool::new(false));
    let turns = [const { AtomicU64::new(0) }; MOST];
    let steps = AtomicU64::new(0);
    let meeting = Meeting::new(count);
    run::on(first(count), "rate", LIMIT_US, &|place| {
        let begin = meeting.meet() + apic::from_us(2);
        while cpu::now() < begin {
            core::hint::spin_loop();
        }
        let turn_after_turn = || {
            let mut made = 0;
            while !over.0.load(Relaxed) {
                made += u64::from(turn(place));
            }
            turns[place].store(made, Relaxed);
        };
        if place > 0 {
            return turn_after_turn();
        }
        let tick = || {
            if !over.0.swap(true, Relaxed) {
                steps.store(cpu::now() - begin, Relaxed);
            }
        };
        run::with_ticks(us, &tick, turn_after_turn);
    });
    Rate {
        turns: turns.map(AtomicU64::into_inner),
        steps: steps.into_inner(),
    }
}

impl Rate {
    fn all(&self) -> u64 {
        self.turns.iter().sum()
    }

    /// What the CPUs with these places have done, `each` times in one turn. The least and the most of one
    /// CPU are in percent of an equal share.
    fn print(&self, rows: &mut Rows, name: fmt::Arguments, places: Range<usize>, each: u64) {
        let turns = &self.turns[places];
        let all: u64 = turns.iter().sum();
        let share =
            |of_one: Option<&u64>| of_one.unwrap_or(&0) * 100 * turns.len() as u64 / all.max(1);
        rows.print(
            name,
            format_args!(
                "per_second={} ns={} least={} most={}",
                all * each * 1_000_000 / apic::to_us(self.steps).max(1),
                Ns(self.steps, all * each),
                share(turns.iter().min()),
                share(turns.iter().max()),
            ),
        );
    }
}
