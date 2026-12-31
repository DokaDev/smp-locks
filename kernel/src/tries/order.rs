// SPDX-License-Identifier: GPL-2.0-or-later
//! In which order one CPU sees what another one has written. Small programs of one or two steps for each
//! CPU, in assembly, so that the order is that of the CPU and not of the compiler.
//!
//! A surprise shows only if the CPUs are at their steps within some ten nanoseconds. They agree on a time
//! for each round, and each reads the time stamp counter, which is the same for all, until it has come. In every other round each
//! begins a little later by a number of its own, because the steps do not take the same time everywhere.
//! Before that each has read both words: its read then finds the word in its own cache, and its write has
//! to wait for the other CPU.

use core::arch::asm;
use core::sync::atomic::{
    AtomicU8, AtomicU64,
    Ordering::{Acquire, Relaxed, Release},
};

use super::{Apart, LIMIT_US, Tries, first};
use crate::cpu;
use crate::run::{self, Meeting};
use crate::wake;

/// Rounds that lie ready at the same time. Each has words of its own.
const BATCH: usize = 1024;
/// Steps of the clock that a CPU begins later at most.
const LATER: u64 = 256;

static WORDS: [[Apart<AtomicU64>; 2]; BATCH] =
    [const { [const { Apart(AtomicU64::new(0)) }; 2] }; BATCH];
/// What each CPU has read, two bits for each round, and when it began.
static READ: [Apart<[AtomicU8; BATCH]>; 4] =
    [const { Apart([const { AtomicU8::new(0) }; BATCH]) }; 4];
static BEGAN: [Apart<[AtomicU64; BATCH]>; 4] =
    [const { Apart([const { AtomicU64::new(0) }; BATCH]) }; 4];

/// The steps of one CPU. Returns what it has read first and second, and when it began. A CPU that reads
/// once returns 0 for the second.
type Steps = fn(x: *mut u64, y: *mut u64, at: u64) -> (u64, u64, u64);

macro_rules! steps {
    ($($step:literal),+) => {
        |x, y, at| {
            let (first, second, began): (u64, u64, u64);
            // SAFETY: both words are aligned statics, that are only used in this way meanwhile.
            unsafe {
                asm!(
                    "mov {first}, [{x}]",
                    "mov {first}, [{y}]",
                    "2:",
                    "rdtsc",
                    "shl rdx, 32",
                    "or rax, rdx",
                    "cmp rax, {at}",
                    "jb 2b",
                    "xor {first:e}, {first:e}",
                    "xor {second:e}, {second:e}",
                    $($step,)+
                    x = in(reg) x,
                    y = in(reg) y,
                    at = in(reg) at,
                    one = inout(reg) 1_u64 => _,
                    first = out(reg) first,
                    second = out(reg) second,
                    out("rax") began,
                    out("rdx") _,
                    options(nostack),
                );
            }
            (first, second, began)
        }
    };
}

/// Writes x, then y. `one` is named so that the assembler sees all operands used.
const WRITE_X_Y: Steps = steps!("mov [{x}], {one}", "mov [{y}], {one}");
const WRITE_X: Steps = steps!("mov [{x}], {one}");
const WRITE_Y: Steps = steps!("mov [{y}], {one}");
const READ_X_Y: Steps = steps!("mov {first}, [{x}]", "mov {second}, [{y}] /* {one} */");
const READ_Y_X: Steps = steps!("mov {first}, [{y}]", "mov {second}, [{x}] /* {one} */");

struct Try {
    name: &'static str,
    cpus: &'static [Steps],
    /// How many words the CPUs read, all together: a result has a bit for each, that of the first CPU
    /// is the highest.
    reads: &'static [usize],
    /// The result that would be a surprise, and whether this CPU can show it.
    surprise: usize,
    possible: bool,
}

const TRIES: [Try; 6] = [
    Try {
        name: "write_then_read_other",
        cpus: &[
            steps!("mov [{x}], {one}", "mov {first}, [{y}]"),
            steps!("mov [{y}], {one}", "mov {first}, [{x}]"),
        ],
        reads: &[1, 1],
        surprise: 0b00,
        possible: true,
    },
    Try {
        name: "write_fence_read_other",
        cpus: &[
            steps!("mov [{x}], {one}", "mfence", "mov {first}, [{y}]"),
            steps!("mov [{y}], {one}", "mfence", "mov {first}, [{x}]"),
        ],
        reads: &[1, 1],
        surprise: 0b00,
        possible: false,
    },
    Try {
        name: "exchange_then_read_other",
        cpus: &[
            steps!("xchg [{x}], {one}", "mov {first}, [{y}]"),
            steps!("xchg [{y}], {one}", "mov {first}, [{x}]"),
        ],
        reads: &[1, 1],
        surprise: 0b00,
        possible: false,
    },
    // x is the data, y the flag.
    Try {
        name: "data_then_flag",
        cpus: &[WRITE_X_Y, READ_Y_X],
        reads: &[0, 2],
        surprise: 0b10,
        possible: false,
    },
    Try {
        name: "read_then_write_other",
        cpus: &[
            steps!("mov {first}, [{x}]", "mov [{y}], {one}"),
            steps!("mov {first}, [{y}]", "mov [{x}], {one}"),
        ],
        reads: &[1, 1],
        surprise: 0b11,
        possible: false,
    },
    // One reader has seen x and not y, the other one y and not x.
    Try {
        name: "two_writers_two_readers",
        cpus: &[WRITE_X, WRITE_Y, READ_X_Y, READ_Y_X],
        reads: &[0, 0, 2, 2],
        surprise: 0b1010,
        possible: false,
    },
];

pub fn all(tries: &mut Tries) {
    clocks(tries);
    // Without KVM one reading of the clock alone takes longer than a round does with it.
    let (batches, distance) = if cpu::is_emulated() {
        (50, 20_000)
    } else {
        (500, 3_000)
    };
    for one in &TRIES {
        if one.cpus.len() <= wake::there() {
            try_one(tries, one, batches, distance);
        }
    }
}

/// Rounds that can be made again with the same numbers.
fn later(round: usize, place: usize) -> u64 {
    if round.is_multiple_of(2) {
        return 0;
    }
    let mixed = (round * 4 + place) as u64;
    (mixed.wrapping_mul(0x9e37_79b9_7f4a_7c15) >> 32) % LATER
}

fn try_one(tries: &mut Tries, one: &Try, batches: usize, distance: u64) {
    let count = one.cpus.len();
    let meeting = Meeting::new(count);
    let results = [const { AtomicU64::new(0) }; 16];
    // Rounds in which all have begun within `LATER` of the time that each was given.
    let close = AtomicU64::new(0);

    run::on(first(count), one.name, LIMIT_US, &|place| {
        let steps = one.cpus[place];
        for batch in 0..batches {
            if place == 0 {
                for word in WORDS.iter().flatten() {
                    word.0.store(0, Relaxed);
                }
            }
            let begin = meeting.meet() + 20 * distance;
            for (round, [x, y]) in WORDS.iter().enumerate() {
                let at = begin + round as u64 * distance + later(batch * BATCH + round, place);
                let (first, second, began) = steps(x.0.as_ptr(), y.0.as_ptr(), at);
                READ[place].0[round].store((first << 1 | second) as u8, Relaxed);
                BEGAN[place].0[round].store(began - at, Relaxed);
            }
            meeting.meet();
            if place == 0 {
                count_batch(one, &results, &close);
            }
        }
    });

    let results = results.map(AtomicU64::into_inner);
    let rounds = (batches * BATCH) as u64;
    let bits: usize = one.reads.iter().sum();
    print!(
        "ORDER {} cpus={count} rounds={rounds} close={}",
        one.name,
        close.into_inner()
    );
    for (result, times) in results.iter().enumerate().take(1 << bits) {
        print!(" {result:0bits$b}={times}");
    }
    let surprises = results[one.surprise];
    print!(" surprise={:0bits$b} seen={surprises}", one.surprise);
    // One more than the surprise has to be seen: otherwise they never met.
    let others = results.iter().filter(|times| **times > 0).count() - usize::from(surprises > 0);
    tries.ends((surprises > 0) == one.possible && others > 1);
}

fn count_batch(one: &Try, results: &[AtomicU64; 16], close: &AtomicU64) {
    for round in 0..BATCH {
        let mut result = 0;
        let mut latest = 0;
        for (place, reads) in one.reads.iter().enumerate() {
            let read = usize::from(READ[place].0[round].load(Relaxed));
            result = match reads {
                0 => result,
                1 => result << 1 | read >> 1,
                _ => result << 2 | read,
            };
            latest = latest.max(BEGAN[place].0[round].load(Relaxed));
        }
        results[result].fetch_add(1, Relaxed);
        close.fetch_add(u64::from(latest < LATER), Relaxed);
    }
}

/// How far the clock of each CPU can be from that of the first one: it answers with its time to a call,
/// so its time lies between that of the call and that of the answer.
fn clocks(tries: &mut Tries) {
    const CALLS: u64 = 10_000;

    for other in 1..wake::there() {
        let [call, answer] = [const { Apart(AtomicU64::new(0)) }; 2];
        let [ahead, behind] = [const { AtomicU64::new(u64::MAX) }; 2];
        run::on(&[0, other], "clocks", LIMIT_US, &|place| {
            if place == 1 {
                for number in 1..=CALLS {
                    while call.0.load(Acquire) != number {
                        core::hint::spin_loop();
                    }
                    answer.0.store(cpu::now(), Release);
                }
                return;
            }
            // Its clock is ahead by no more than `most`, and behind by no more than `most_behind`.
            let (mut most, mut most_behind) = (i64::MAX, i64::MAX);
            let mut last = 0;
            for number in 1..=CALLS {
                let called = cpu::now();
                call.0.store(number, Release);
                let theirs = loop {
                    let theirs = answer.0.load(Acquire);
                    if theirs != last {
                        break theirs;
                    }
                    core::hint::spin_loop();
                };
                let answered = cpu::now();
                last = theirs;
                most = most.min(theirs.wrapping_sub(called) as i64);
                most_behind = most_behind.min(answered.wrapping_sub(theirs) as i64);
            }
            ahead.store(most as u64, Relaxed);
            behind.store(most_behind as u64, Relaxed);
        });
        let [ahead, behind] = [ahead, behind].map(|steps| steps.into_inner() as i64);
        print!("CLOCK cpu={other} ahead_at_most={ahead} behind_at_most={behind}");
        // Equal clocks give two numbers above 0.
        tries.ends(ahead >= 0 && behind >= 0);
    }
}
