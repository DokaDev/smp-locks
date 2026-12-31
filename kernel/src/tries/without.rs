// SPDX-License-Identifier: GPL-2.0-or-later
//! Several CPUs change the same memory without an agreement. What is expected to go wrong has to go
//! wrong at least once, otherwise the try shows nothing.

use core::arch::asm;
use core::sync::atomic::{AtomicU64, AtomicUsize, Ordering::Relaxed};

use super::{Apart, LIMIT_US, Tries, counts, first};
use crate::run;

pub fn all(tries: &mut Tries) {
    additions(tries);
    two_words(tries);
}

/// One word, `times` times. In assembly, because the compiler would make one addition of them.
type Add = fn(word: &AtomicU64, times: u64);

macro_rules! add {
    ($($step:literal),+) => {
        |word, times| {
            // SAFETY: the word is aligned and lives as long as the reference.
            unsafe {
                asm!(
                    "2:",
                    $($step,)+
                    "dec {times}",
                    "jnz 2b",
                    word = in(reg) word.as_ptr(),
                    times = inout(reg) times => _,
                    value = out(reg) _,
                    options(nostack),
                );
            }
        }
    };
}

/// How, and whether additions are lost if several CPUs do it.
const ADDITIONS: [(&str, Add, bool); 3] = [
    (
        "read_add_write",
        add!(
            "mov {value}, [{word}]",
            "add {value}, 1",
            "mov [{word}], {value}"
        ),
        true,
    ),
    // `value` is not used here, and the assembler wants to see it.
    (
        "one_instruction",
        add!("add qword ptr [{word}], 1 /* {value} */"),
        true,
    ),
    (
        "locked",
        add!("lock add qword ptr [{word}], 1 /* {value} */"),
        false,
    ),
];

fn additions(tries: &mut Tries) {
    const ROUNDS: u64 = 10;
    const EACH: u64 = 100_000;

    for (name, add, lost_expected) in ADDITIONS {
        for count in counts() {
            let made = count as u64 * EACH;
            let mut lost = 0;
            let mut rounds_with_loss = 0;
            for _ in 0..ROUNDS {
                let word = Apart(AtomicU64::new(0));
                run::on(first(count), name, LIMIT_US, &|_| add(&word.0, EACH));
                let round = made - word.0.load(Relaxed);
                lost += round;
                rounds_with_loss += u64::from(round > 0);
            }
            print!(
                "ADD how={name} cpus={count} rounds={ROUNDS} additions={} lost={lost} \
                 rounds_with_loss={rounds_with_loss}",
                made * ROUNDS
            );
            tries.ends((lost > 0) == (lost_expected && count > 1));
        }
    }
}

/// One CPU writes the same number to two words, first to `a`, then to `b`. The others read first `a`,
/// then `b`.
fn two_words(tries: &mut Tries) {
    const READS: u64 = 200_000;
    /// The readers go on until so much is written: the writer may be the last one to get a real CPU.
    const LEAST_WRITTEN: u64 = 1_000;
    /// The first word is at the beginning of a line.
    const DISTANCES: [usize; 3] = [8, 64, 512];

    #[repr(align(4096))]
    struct Words([AtomicU64; 512]);
    static WORDS: Words = Words([const { AtomicU64::new(0) }; 512]);

    for distance in DISTANCES {
        for count in counts().filter(|count| *count > 1) {
            let (a, b) = (&WORDS.0[0], &WORDS.0[distance / 8]);
            a.store(0, Relaxed);
            b.store(0, Relaxed);
            let reading = AtomicUsize::new(count - 1);
            let [written, reads, a_newer, b_newer] = [const { AtomicU64::new(0) }; 4];
            run::on(first(count), "two_words", LIMIT_US, &|place| {
                if place == 0 {
                    let mut number = 0;
                    while reading.load(Relaxed) > 0 {
                        number += 1;
                        // SAFETY: both words are aligned statics.
                        unsafe {
                            asm!("mov [{}], {number}", "mov [{}], {number}",
                                in(reg) a.as_ptr(), in(reg) b.as_ptr(), number = in(reg) number,
                                options(nostack, preserves_flags));
                        }
                    }
                    written.store(number, Relaxed);
                    return;
                }
                let (mut newer_in_a, mut newer_in_b) = (0, 0);
                let (mut made, mut last) = (0, 0);
                while made < READS || last < LEAST_WRITTEN {
                    let (in_a, in_b): (u64, u64);
                    // SAFETY: as above.
                    unsafe {
                        asm!("mov {in_a}, [{}]", "mov {in_b}, [{}]",
                            in(reg) a.as_ptr(), in(reg) b.as_ptr(),
                            in_a = out(reg) in_a, in_b = out(reg) in_b,
                            options(nostack, preserves_flags, readonly));
                    }
                    newer_in_a += u64::from(in_a > in_b);
                    newer_in_b += u64::from(in_b > in_a);
                    made += 1;
                    last = in_b;
                }
                reads.fetch_add(made, Relaxed);
                a_newer.fetch_add(newer_in_a, Relaxed);
                b_newer.fetch_add(newer_in_b, Relaxed);
                reading.fetch_sub(1, Relaxed);
            });
            let [written, reads, a_newer, b_newer] =
                [written, reads, a_newer, b_newer].map(AtomicU64::into_inner);
            print!(
                "TWO_WORDS distance={distance} cpus={count} written={written} reads={reads} \
                 first_newer={a_newer} second_newer={b_newer}"
            );
            tries.ends(a_newer + b_newer > 0);
        }
    }
}
