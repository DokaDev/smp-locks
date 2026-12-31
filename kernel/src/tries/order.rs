// SPDX-License-Identifier: GPL-2.0-or-later
//! In which order one CPU sees what another one has written. Small programs of one to three steps for
//! each CPU, in assembly, so that the order is that of the CPU and not of the compiler. The names and what
//! x86_64 allows are those of docs/memory-order.md.
//!
//! A surprise shows only if the CPUs are at their steps within some ten nanoseconds. They agree on a
//! time for each round, and each reads its time stamp counter until it has come. In every other round
//! each begins a little later by a number of its own, because the steps do not take the same time
//! everywhere. Before that each has read both words: its read then finds the word in its own cache, and
//! its write has to wait for the other CPU.
//!
//! With KVM the counters are not the same all the time: for some milliseconds one can be ahead of the
//! others by some hundred steps, seldom by more than two thousand, and once one was behind by 23,000 at
//! the end of a boot. Then a CPU would not meet the others in any round, and with three CPUs or more the
//! results would not show it. So the counters are compared before and after each batch of rounds. Each
//! CPU gets the time of the round on its own counter, and a batch in which one has moved does not count.

use core::arch::asm;
use core::sync::atomic::{
    AtomicBool, AtomicI64, AtomicU8, AtomicU64,
    Ordering::{Acquire, Relaxed, Release},
};

use super::{Apart, LIMIT_US, Tries, counts, first};
use crate::cpu;
use crate::run::{self, Meeting};
use crate::wake;

/// Rounds that lie ready at the same time. Each has words of its own.
const BATCH: usize = 1024;
/// Steps of the clock that a CPU begins later at most.
const LATER: u64 = 256;

static WORDS: [[Apart<AtomicU64>; 2]; BATCH] =
    [const { [const { Apart(AtomicU64::new(0)) }; 2] }; BATCH];
/// What each CPU has read, 3 * first + second, and how long after its time it began.
static READ: [Apart<[AtomicU8; BATCH]>; 4] =
    [const { Apart([const { AtomicU8::new(0) }; BATCH]) }; 4];
static BEGAN: [Apart<[AtomicU64; BATCH]>; 4] =
    [const { Apart([const { AtomicU64::new(0) }; BATCH]) }; 4];

/// The steps of one CPU. Returns what it has read first and second, and when it began. What it does not
/// read is 0.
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
                    "mov {one:e}, 1",
                    "mov {two:e}, 2",
                    "2:",
                    "rdtsc",
                    "shl rdx, 32",
                    "or rax, rdx",
                    "cmp rax, {at}",
                    "jb 2b",
                    "mov {first:e}, 0",
                    "mov {second:e}, 0",
                    $($step,)+
                    x = in(reg) x,
                    y = in(reg) y,
                    at = in(reg) at,
                    one = out(reg) _,
                    two = out(reg) _,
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

const WRITE_X: Steps = steps!("mov [{x}], {one}");
const WRITE_X_Y: Steps = steps!("mov [{x}], {one}", "mov [{y}], {one}");
const READ_X_Y: Steps = steps!("mov {first}, [{x}]", "mov {second}, [{y}]");
const READ_Y_X: Steps = steps!("mov {first}, [{y}]", "mov {second}, [{x}]");
const WRITE_X_READ_Y: Steps = steps!("mov [{x}], {one}", "mov {first}, [{y}]");
const WRITE_Y_READ_X: Steps = steps!("mov [{y}], {one}", "mov {first}, [{x}]");
const READ_X_WRITE_Y: Steps = steps!("mov {first}, [{x}]", "mov [{y}], {one}");
const READ_Y_WRITE_X: Steps = steps!("mov {first}, [{y}]", "mov [{x}], {one}");
const WRITE_X_READ_X_Y: Steps = steps!(
    "mov [{x}], {one}",
    "mov {first}, [{x}]",
    "mov {second}, [{y}]"
);

/// A result is a row of digits: what the CPUs have read, those of the first one first, then what is in x
/// and in y after the round, if `last` asks for it.
struct Try {
    name: &'static str,
    /// The steps of each CPU, and how often it reads.
    cpus: &'static [(Steps, usize)],
    last: &'static [usize],
    /// The result that would be a surprise, and whether this CPU can show it.
    surprise: &'static str,
    possible: bool,
}

impl Try {
    fn digits(&self) -> usize {
        self.cpus.iter().map(|(_, reads)| reads).sum::<usize>() + self.last.len()
    }

    /// The digits of a result, and zeros behind them.
    fn text(&self, result: usize) -> [u8; 4] {
        core::array::from_fn(|at| {
            let behind = self.digits().saturating_sub(at + 1) as u32;
            b'0' + (result / 3_usize.pow(behind) % 3) as u8
        })
    }

    fn is_surprise(&self, result: usize) -> bool {
        self.text(result)[..self.digits()] == *self.surprise.as_bytes()
    }
}

const X: usize = 0;
const Y: usize = 1;

const TRIES: [Try; 13] = [
    Try {
        name: "SB",
        cpus: &[(WRITE_X_READ_Y, 1), (WRITE_Y_READ_X, 1)],
        last: &[],
        surprise: "00",
        possible: true,
    },
    Try {
        name: "SB+mfence",
        cpus: &[
            (
                steps!("mov [{x}], {one}", "mfence", "mov {first}, [{y}]"),
                1,
            ),
            (
                steps!("mov [{y}], {one}", "mfence", "mov {first}, [{x}]"),
                1,
            ),
        ],
        last: &[],
        surprise: "00",
        possible: false,
    },
    Try {
        name: "SB+xchg",
        cpus: &[
            (steps!("xchg [{x}], {one}", "mov {first}, [{y}]"), 1),
            (steps!("xchg [{y}], {one}", "mov {first}, [{x}]"), 1),
        ],
        last: &[],
        surprise: "00",
        possible: false,
    },
    Try {
        name: "MP",
        cpus: &[(WRITE_X_Y, 0), (READ_Y_X, 2)],
        last: &[],
        surprise: "10",
        possible: false,
    },
    Try {
        name: "LB",
        cpus: &[(READ_X_WRITE_Y, 1), (READ_Y_WRITE_X, 1)],
        last: &[],
        surprise: "11",
        possible: false,
    },
    Try {
        name: "S",
        cpus: &[
            (steps!("mov [{x}], {two}", "mov [{y}], {one}"), 0),
            (READ_Y_WRITE_X, 1),
        ],
        last: &[X],
        surprise: "12",
        possible: false,
    },
    Try {
        name: "R",
        cpus: &[
            (WRITE_X_Y, 0),
            (steps!("mov [{y}], {two}", "mov {first}, [{x}]"), 1),
        ],
        last: &[Y],
        surprise: "02",
        possible: true,
    },
    Try {
        name: "2+2W",
        cpus: &[
            (steps!("mov [{x}], {one}", "mov [{y}], {two}"), 0),
            (steps!("mov [{y}], {one}", "mov [{x}], {two}"), 0),
        ],
        last: &[X, Y],
        surprise: "11",
        possible: false,
    },
    Try {
        name: "WRC",
        cpus: &[(WRITE_X, 0), (READ_X_WRITE_Y, 1), (READ_Y_X, 2)],
        last: &[],
        surprise: "110",
        possible: false,
    },
    Try {
        name: "RWC",
        cpus: &[(WRITE_X, 0), (READ_X_Y, 2), (WRITE_Y_READ_X, 1)],
        last: &[],
        surprise: "100",
        possible: true,
    },
    Try {
        name: "IRIW",
        cpus: &[
            (WRITE_X, 0),
            (steps!("mov [{y}], {one}"), 0),
            (READ_X_Y, 2),
            (READ_Y_X, 2),
        ],
        last: &[],
        surprise: "1010",
        possible: false,
    },
    Try {
        name: "n6",
        cpus: &[
            (WRITE_X_READ_X_Y, 2),
            (steps!("mov [{y}], {two}", "mov [{x}], {two}"), 0),
        ],
        last: &[X],
        surprise: "101",
        possible: true,
    },
    Try {
        name: "SB+rfi",
        cpus: &[
            (WRITE_X_READ_X_Y, 2),
            (
                steps!(
                    "mov [{y}], {one}",
                    "mov {first}, [{y}]",
                    "mov {second}, [{x}]"
                ),
                2,
            ),
        ],
        last: &[],
        surprise: "1010",
        possible: true,
    },
];

/// Every word is 0, 1 or 2, and a result has four digits at most.
const RESULTS: usize = 81;

/// A try whose surprise can come out goes on for so many times the rounds of the others at most.
const MOST_PARTS: usize = 10;
/// So many times the batches that have to count are made at most, if clocks move.
const MOST_AGAIN: usize = 2;

pub fn all(tries: &mut Tries) {
    clocks();
    beginnings(tries);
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
    clocks();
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
    let together = Together::new(count);
    // Batches that count, and those in which a clock has moved.
    let [counted, left_out] = [const { AtomicU64::new(0) }; 2];
    let results = [const { AtomicU64::new(0) }; RESULTS];
    let spreads = &SPREADS[0];
    spreads.clear();
    // Without KVM the steps of three CPUs are too far apart in time to count on it.
    let has_to_come = one.possible && !(cpu::is_emulated() && count > 2);
    let is_missing = || {
        let seen = |result: usize| results[result].load(Relaxed) > 0;
        has_to_come && !(0..RESULTS).any(|result| seen(result) && one.is_surprise(result))
    };
    let mut parts = 0;
    let mut enough = true;
    while parts == 0 || enough && is_missing() && parts < MOST_PARTS {
        let earlier = parts * MOST_AGAIN * batches;
        parts += 1;
        let wanted = (parts * batches) as u64;
        let goes_on = AtomicBool::new(true);
        run::on(first(count), one.name, LIMIT_US, &|place| {
            let (steps, _) = one.cpus[place];
            together.compare(place);
            for batch in earlier..earlier + MOST_AGAIN * batches {
                if place == 0 {
                    for word in WORDS.iter().flatten() {
                        word.0.store(0, Relaxed);
                    }
                }
                let begin = together.agree(place, 20 * distance);
                for (round, [x, y]) in WORDS.iter().enumerate() {
                    let at = begin + round as u64 * distance + later(batch * BATCH + round, place);
                    let (first, second, began) = steps(x.0.as_ptr(), y.0.as_ptr(), at);
                    READ[place].0[round].store((3 * first + second) as u8, Relaxed);
                    BEGAN[place].0[round].store(began - at, Relaxed);
                }
                together.meeting.meet();
                let moved = together.compare(place);
                if place == 0 {
                    // By so much some of the CPUs begin later on purpose: some rounds have met still.
                    if moved <= LATER {
                        count_batch(one, &results, spreads);
                        counted.fetch_add(1, Relaxed);
                    } else {
                        left_out.fetch_add(1, Relaxed);
                    }
                    goes_on.store(counted.load(Relaxed) < wanted, Relaxed);
                }
                together.meeting.meet();
                if !goes_on.load(Relaxed) {
                    break;
                }
            }
        });
        enough = !goes_on.into_inner();
    }

    print!(
        "ORDER {} cpus={count} rounds={} spread",
        one.name,
        counted.into_inner() * BATCH as u64
    );
    spreads.print();
    together.print();
    print!(" left_out={}", left_out.into_inner());
    let mut different = 0;
    let mut seen = 0;
    for (result, times) in results.iter().enumerate() {
        let times = times.load(Relaxed);
        if times == 0 {
            continue;
        }
        let text = one.text(result);
        print!(
            " {}={times}",
            str::from_utf8(&text[..one.digits()]).unwrap_or_default()
        );
        if one.is_surprise(result) {
            seen = times;
        } else {
            different += 1;
        }
    }
    print!(" surprise={} seen={seen}", one.surprise);
    let as_said = if seen > 0 { one.possible } else { !has_to_come };
    // With a single result the CPUs never met.
    tries.ends(as_said && different > 1 && enough);
}

fn count_batch(one: &Try, results: &[AtomicU64; RESULTS], spreads: &Spreads) {
    for (round, words) in WORDS.iter().enumerate() {
        let mut result = 0;
        let (mut earliest, mut latest) = (u64::MAX, 0);
        for (place, (_, reads)) in one.cpus.iter().enumerate() {
            let read = usize::from(READ[place].0[round].load(Relaxed));
            result = match reads {
                0 => result,
                1 => 3 * result + read / 3,
                _ => 9 * result + read,
            };
            let began = BEGAN[place].0[round].load(Relaxed);
            earliest = earliest.min(began);
            latest = latest.max(began);
        }
        for word in one.last {
            result = 3 * result + words[*word].0.load(Relaxed) as usize;
        }
        results[result].fetch_add(1, Relaxed);
        spreads.add(latest - earliest);
    }
}

/// How far apart the CPUs began, compared with the time that each was given, in steps of the clock. Each
/// is measured with its own clock: how far those are apart comes on top.
struct Spreads([AtomicU64; Spreads::MOST + 1]);

/// Too large for a stack.
static SPREADS: [Spreads; 2] = [const { Spreads::new() }; 2];

impl Spreads {
    const MOST: usize = 4095;

    const fn new() -> Self {
        Spreads([const { AtomicU64::new(0) }; Self::MOST + 1])
    }

    fn clear(&self) {
        self.0.iter().for_each(|times| times.store(0, Relaxed));
    }

    fn add(&self, steps: u64) {
        self.0[(steps as usize).min(Self::MOST)].fetch_add(1, Relaxed);
    }

    /// The value that so many of a hundred do not exceed. `MOST` stands for itself and all above.
    fn of_hundred(&self, percent: u64) -> usize {
        let all: u64 = self.0.iter().map(|times| times.load(Relaxed)).sum();
        let mut left = all * percent / 100;
        self.0
            .iter()
            .position(|times| {
                let times = times.load(Relaxed);
                let found = times > left;
                left = left.saturating_sub(times);
                found
            })
            .unwrap_or(Self::MOST)
    }

    fn print(&self) {
        let [median, p90, p99] = [50, 90, 99].map(|percent| self.of_hundred(percent));
        print!(" median={median} p90={p90} p99={p99}");
    }
}

/// How closely the CPUs begin: after a word that says "now", and at a time that they have agreed on. That
/// has to be the same for all.
fn beginnings(tries: &mut Tries) {
    const ROUNDS: u64 = 10_000;

    for count in counts().filter(|count| *count > 1) {
        let distance = if cpu::is_emulated() { 20_000 } else { 3_000 };
        let meeting = Meeting::new(count);
        let began = [const { Apart([const { AtomicU64::new(0) }; 2]) }; cpu::MOST];
        let agreed = [const { Apart(AtomicU64::new(0)) }; cpu::MOST];
        let not_the_same = AtomicU64::new(0);
        let spreads = &SPREADS;
        spreads.iter().for_each(Spreads::clear);
        run::on(first(count), "beginnings", LIMIT_US, &|place| {
            for _ in 0..ROUNDS {
                let at = meeting.meet() + distance;
                began[place].0[0].store(cpu::now(), Relaxed);
                let time = loop {
                    let now = cpu::now();
                    if now >= at {
                        break now;
                    }
                };
                began[place].0[1].store(time, Relaxed);
                agreed[place].0.store(at, Relaxed);
                meeting.meet();
                if place == 0 {
                    let same = agreed[..count]
                        .iter()
                        .all(|other| other.0.load(Relaxed) == at);
                    not_the_same.fetch_add(u64::from(!same), Relaxed);
                    for (way, spreads) in spreads.iter().enumerate() {
                        let times = began[..count].iter().map(|own| own.0[way].load(Relaxed));
                        let earliest = times.clone().min().unwrap_or(0);
                        spreads.add(times.max().unwrap_or(0) - earliest);
                    }
                }
                // Not before the first CPU has read them.
                meeting.meet();
            }
        });
        print!("BEGIN cpus={count} rounds={ROUNDS} by_word");
        spreads[0].print();
        print!(" by_time");
        spreads[1].print();
        let not_the_same = not_the_same.load(Relaxed);
        print!(" not_the_same={not_the_same}");
        let [by_word, by_time] = [0, 1].map(|way| spreads[way].of_hundred(50));
        tries.ends(by_time <= by_word && not_the_same == 0);
    }
}

/// How far the clock of each CPU can be from that of the first one: it answers with its time to a call,
/// so its time lies between that of the call and that of the answer.
///
/// Not a try: with KVM the difference is not the same all the time.
pub fn clocks() {
    const CALLS: u64 = 10_000;

    for other in 1..wake::there() {
        let pair = Pair::new();
        let [ahead, behind] = [const { AtomicI64::new(0) }; 2];
        run::on(&[0, other], "clocks", LIMIT_US, &|place| {
            if place == 1 {
                pair.answer(CALLS);
                return;
            }
            let (most, most_behind) = pair.call(CALLS);
            ahead.store(most, Relaxed);
            behind.store(most_behind, Relaxed);
        });
        let (ahead, behind) = (ahead.into_inner(), behind.into_inner());
        let middle = (ahead - behind) / 2;
        LARGEST.fetch_max(middle.unsigned_abs(), Relaxed);
        println!("CLOCK cpu={other} ahead_at_most={ahead} behind_at_most={behind} middle={middle}");
    }
}

/// One CPU calls another one, which answers with its time.
struct Pair {
    call: Apart<AtomicU64>,
    answer: Apart<AtomicU64>,
}

impl Pair {
    const fn new() -> Self {
        Pair {
            call: Apart(AtomicU64::new(0)),
            answer: Apart(AtomicU64::new(0)),
        }
    }

    fn answer(&self, calls: u64) {
        for number in 1..=calls {
            while self.call.0.load(Acquire) != number {
                core::hint::spin_loop();
            }
            self.answer.0.store(cpu::now_in_order(), Release);
        }
    }

    /// By how much the clock of the other one is ahead at most, and behind at most. One of them is below
    /// 0 if the clocks differ by more than a message takes. In the middle of the two is the most likely
    /// difference.
    fn call(&self, calls: u64) -> (i64, i64) {
        let (mut ahead, mut behind) = (i64::MAX, i64::MAX);
        let mut last = self.answer.0.load(Relaxed);
        for number in 1..=calls {
            let called = cpu::now_in_order();
            self.call.0.store(number, Release);
            let theirs = loop {
                let theirs = self.answer.0.load(Acquire);
                if theirs != last {
                    break theirs;
                }
                core::hint::spin_loop();
            };
            let answered = cpu::now_in_order();
            last = theirs;
            ahead = ahead.min(theirs.wrapping_sub(called) as i64);
            behind = behind.min(answered.wrapping_sub(theirs) as i64);
        }
        (ahead, behind)
    }
}

/// Lets the CPUs of a run begin at the same moment, although their clocks differ.
pub(super) struct Together {
    pub(super) meeting: Meeting,
    count: usize,
    pairs: [Pair; cpu::MOST],
    /// How far the clock of each CPU is ahead of that of the first one: now, least and most so far.
    ahead: [[AtomicI64; 3]; cpu::MOST],
    /// By the clock of the first CPU.
    time: AtomicU64,
}

impl Together {
    pub(super) fn new(count: usize) -> Self {
        Together {
            meeting: Meeting::new(count),
            count,
            pairs: [const { Pair::new() }; cpu::MOST],
            ahead: [const {
                [
                    AtomicI64::new(0),
                    AtomicI64::new(i64::MAX),
                    AtomicI64::new(i64::MIN),
                ]
            }; cpu::MOST],
            time: AtomicU64::new(0),
        }
    }

    /// All CPUs of the run call this. The first one gets the most that a clock has moved since the last
    /// time.
    pub(super) fn compare(&self, place: usize) -> u64 {
        const CALLS: u64 = 100;

        if place > 0 {
            self.pairs[place].answer(CALLS);
            return 0;
        }
        let mut moved = 0;
        for (pair, [now, least, most]) in
            self.pairs.iter().zip(&self.ahead).take(self.count).skip(1)
        {
            let (ahead, behind) = pair.call(CALLS);
            let middle = (ahead - behind) / 2;
            moved = middle.abs_diff(now.load(Relaxed)).max(moved);
            now.store(middle, Relaxed);
            least.fetch_min(middle, Relaxed);
            most.fetch_max(middle, Relaxed);
        }
        moved
    }

    /// Comes back when all have come, with a time so many steps later, on the clock of the CPU that
    /// calls.
    pub(super) fn agree(&self, place: usize, steps: u64) -> u64 {
        self.meeting.meet();
        if place == 0 {
            self.time.store(cpu::now() + steps, Relaxed);
        }
        self.meeting.meet();
        self.time
            .load(Relaxed)
            .wrapping_add_signed(self.ahead[place][0].load(Relaxed))
    }

    /// For each CPU but the first, how far its clock was ahead, from the least to the most.
    fn print(&self) {
        print!(" ahead=");
        for (place, [_, least, most]) in self.ahead.iter().enumerate().take(self.count).skip(1) {
            let comma = if place > 1 { "," } else { "" };
            print!("{comma}{}..{}", least.load(Relaxed), most.load(Relaxed));
        }
    }
}

/// The largest difference that `clocks` has seen since the start.
static LARGEST: AtomicU64 = AtomicU64::new(0);

pub fn print_largest_difference() {
    println!("CLOCKS largest_difference={}", LARGEST.load(Relaxed));
}
