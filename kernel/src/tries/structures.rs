// SPDX-License-Identifier: GPL-2.0-or-later
//! The structures of the library that need no lock: whether something is lost, comes twice, in the wrong
//! order or in halves.

use core::array;
use core::hint::spin_loop;
use core::sync::atomic::{
    AtomicBool, AtomicU8, AtomicUsize,
    Ordering::{AcqRel, Acquire, Relaxed, Release},
};

use two_at_once::counter::Counter;
use two_at_once::free_list::FreeList;
use two_at_once::many_ring::ManyRing;
use two_at_once::memory::{Memory, Own, Plain, Real};
use two_at_once::numbered::Numbered;
use two_at_once::replaced::{Inside, Marks};
use two_at_once::ring::Ring;

use super::{Apart, LIMIT_US, Tries, counts, first};
use crate::cpu::{self, MOST};
use crate::{apic, run, wake};

pub fn all(tries: &mut Tries) {
    for count in counts() {
        let counter = Apart(Counter::<Real, MOST>::NEW);
        let add = |cpu| counter.0.add(cpu, 1);
        count_up(tries, count, "one_line", &add, &|| counter.0.sum());
        let parts = [const { Apart(Counter::<Real, 1>::NEW) }; MOST];
        let add = |cpu: usize| parts[cpu].0.add(0, 1);
        let sum = || parts.iter().map(|part| part.0.sum()).sum();
        count_up(tries, count, "own_lines", &add, &sum);
    }
    count_in_interrupts(tries, "add", Counter::add);
    count_in_interrupts(tries, "add_at_once", Counter::add_at_once);
    if wake::there() > 1 {
        ring::<1>(tries);
        ring::<64>(tries);
    }
    for count in counts().filter(|count| *count > 1) {
        many_ring::<2>(tries, count);
        many_ring::<64>(tries, count);
    }
    if wake::there() > 2 {
        writer_cut_off(tries);
    }
    free_list::<32>(tries);
    free_list::<0>(tries);
    for count in counts().filter(|count| *count > 1) {
        numbered(tries, count, 0);
        numbered(tries, count, 50);
        for how in [How::AtOnce, How::Inside, How::HoldNothing, How::Marks] {
            replaced(tries, count, how);
        }
    }
}

type Add<'a> = &'a (dyn Fn(usize) + Sync);
type Sum<'a> = &'a (dyn Fn() -> usize + Sync);

/// All only add, so what a CPU reads can never be less than what it has read before.
fn count_up(tries: &mut Tries, count: usize, name: &str, add: Add, sum: Sum) {
    const EACH: usize = 100_000;
    const BETWEEN_SUMS: usize = 100;

    let went_back = AtomicUsize::new(0);
    run::on(first(count), "counter", LIMIT_US, &|place| {
        let mut last = 0;
        for _ in 0..EACH / BETWEEN_SUMS {
            for _ in 0..BETWEEN_SUMS {
                add(place);
            }
            let now = sum();
            went_back.fetch_add(usize::from(now < last + BETWEEN_SUMS), Relaxed);
            last = now;
        }
    });
    let lost = count * EACH - sum();
    let went_back = went_back.into_inner();
    print!(
        "COUNTER parts={name} cpus={count} additions={} lost={lost} sum_went_back={went_back}",
        count * EACH
    );
    tries.ends(lost == 0 && went_back == 0);
}

/// The timer adds to the same part as the code that it cuts off.
fn count_in_interrupts(
    tries: &mut Tries,
    name: &str,
    add: impl Fn(&Counter<Real, 1>, usize, usize) + Sync,
) {
    const FOR_US: u64 = 20_000;
    const TICK_US: u64 = 20;

    let counter = Counter::NEW;
    let [turns, ticks] = [const { AtomicUsize::new(0) }; 2];
    run::on(&[0], "counter", LIMIT_US, &|_| {
        let tick = || {
            ticks.store(ticks.load(Relaxed) + 1, Relaxed);
            add(&counter, 0, 1);
        };
        run::with_ticks(TICK_US, &tick, || {
            let begin = cpu::now();
            let mut made = 0;
            while cpu::now() - begin < apic::from_us(FOR_US) {
                for _ in 0..100 {
                    add(&counter, 0, 1);
                }
                made += 100;
            }
            turns.store(made, Relaxed);
        });
    });
    let [turns, ticks] = [turns, ticks].map(AtomicUsize::into_inner);
    let lost = turns + ticks - counter.sum();
    print!("COUNTER interrupts how={name} additions={turns} ticks={ticks} lost={lost}");
    // `add` is a read and a write, and may lose some. Whether it does is up to the compiler.
    tries.ends(ticks > 0 && (lost == 0 || name == "add"));
}

/// From the first CPU to the second.
fn ring<const SLOTS: usize>(tries: &mut Tries) {
    const MANY: usize = 200_000;

    let ring = Apart(Ring::<Real, SLOTS>::NEW);
    let [full, empty, wrong] = [const { AtomicUsize::new(0) }; 3];
    run::on(first(2), "ring", LIMIT_US, &|place| {
        let mut waited = 0;
        if place == 0 {
            for value in 1..=MANY {
                // SAFETY: only this CPU puts something in.
                while !unsafe { ring.0.put(value) } {
                    waited += 1;
                    spin_loop();
                }
            }
            full.store(waited, Relaxed);
            return;
        }
        let mut others = 0;
        for expected in 1..=MANY {
            // SAFETY: only this CPU takes something out.
            let value = take(&mut waited, || unsafe { ring.0.take() });
            others += usize::from(value != expected);
        }
        empty.store(waited, Relaxed);
        wrong.store(others, Relaxed);
    });
    let [full, empty, wrong] = [full, empty, wrong].map(AtomicUsize::into_inner);
    // SAFETY: all CPUs are back.
    let left = unsafe { ring.0.take() }.is_some();
    print!(
        "RING slots={SLOTS} cpus=2 values={MANY} wrong={wrong} left={left} full={full} empty={empty}"
    );
    tries.ends(wrong == 0 && !left);
}

/// Waits until there is something.
fn take(waited: &mut usize, take: impl Fn() -> Option<usize>) -> usize {
    loop {
        if let Some(value) = take() {
            return value;
        }
        *waited += 1;
        spin_loop();
    }
}

/// From all others to the first CPU. The values of each come in the order in which it has put them in.
fn many_ring<const SLOTS: usize>(tries: &mut Tries, count: usize) {
    const EACH: usize = 20_000;

    let ring = Apart(ManyRing::<Real, SLOTS>::NEW);
    let [full, empty, wrong] = [const { AtomicUsize::new(0) }; 3];
    run::on(first(count), "many_ring", LIMIT_US, &|place| {
        let mut waited = 0;
        if place > 0 {
            for number in 1..=EACH {
                while !ring.0.put(place << 32 | number) {
                    waited += 1;
                    spin_loop();
                }
            }
            full.fetch_add(waited, Relaxed);
            return;
        }
        let mut last = [0; MOST];
        let mut others = 0;
        for _ in 0..EACH * (count - 1) {
            // SAFETY: only this CPU takes something out.
            let value = take(&mut waited, || unsafe { ring.0.take() });
            let (writer, number) = (value >> 32, value & 0xffff_ffff);
            match last.get_mut(writer) {
                Some(last) if number == *last + 1 => *last = number,
                _ => others += 1,
            }
        }
        empty.store(waited, Relaxed);
        wrong.store(others, Relaxed);
    });
    let [full, empty, wrong] = [full, empty, wrong].map(AtomicUsize::into_inner);
    // SAFETY: all CPUs are back.
    let left = unsafe { ring.0.take() }.is_some();
    print!(
        "MANY_RING slots={SLOTS} cpus={count} values={} wrong={wrong} left={left} full={full} \
         empty={empty}",
        EACH * (count - 1)
    );
    tries.ends(wrong == 0 && !left);
}

/// The real memory, but a write of the second CPU stays away in the middle of the ring: it has its slot
/// and has not filled it.
struct CutOff;

struct PlainCutOff(<Real as Memory>::Plain);

/// The second CPU is about to put something in, is away, is done.
static AWAY: AtomicUsize = AtomicUsize::new(DONE);
const NEXT: usize = 0;
const IS_AWAY: usize = 1;
const DONE: usize = 2;
/// How often the reader has looked after the third CPU was done. The second one comes back after
/// `LOOKS`.
static LOOKED: AtomicUsize = AtomicUsize::new(0);
const LOOKS: usize = 1_000;

impl Memory for CutOff {
    type Word = <Real as Memory>::Word;
    type Plain = PlainCutOff;
    type OwnWord = <Real as Memory>::OwnWord;
    type OwnPlain = Own<PlainCutOff>;

    fn fence(order: core::sync::atomic::Ordering) {
        Real::fence(order);
    }

    fn pause() {
        Real::pause();
    }
}

impl Plain for PlainCutOff {
    const ZERO: Self = PlainCutOff(Plain::ZERO);

    unsafe fn read(&self) -> usize {
        // SAFETY: the same promise.
        unsafe { self.0.read() }
    }

    unsafe fn write(&self, value: usize) {
        if cpu::this().number() == 1 && AWAY.load(Relaxed) == NEXT {
            AWAY.store(IS_AWAY, Release);
            while LOOKED.load(Acquire) < LOOKS {
                spin_loop();
            }
            AWAY.store(DONE, Release);
        }
        // SAFETY: the same promise.
        unsafe { self.0.write(value) };
    }
}

/// The third CPU fills the slots behind the one of the CPU that is away.
fn writer_cut_off(tries: &mut Tries) {
    const BEHIND: usize = 10;

    let ring = Apart(ManyRing::<CutOff, 64>::NEW);
    let is_behind = AtomicBool::new(false);
    let [meanwhile, wrong] = [const { AtomicUsize::new(0) }; 2];
    LOOKED.store(0, Relaxed);
    AWAY.store(NEXT, Relaxed);
    run::on(first(3), "writer_cut_off", LIMIT_US, &|place| match place {
        1 => assert!(ring.0.put(1), "the ring is empty"),
        2 => {
            while AWAY.load(Acquire) == NEXT {
                spin_loop();
            }
            for number in 2..2 + BEHIND {
                assert!(ring.0.put(number), "the ring has room");
            }
            is_behind.store(true, Release);
        }
        _ => {
            let mut expected = 1;
            while expected < 2 + BEHIND {
                let all_are_there = is_behind.load(Acquire);
                // SAFETY: only this CPU takes something out.
                let value = unsafe { ring.0.take() };
                // Still away after the value was taken.
                let is_away = AWAY.load(Acquire) == IS_AWAY;
                if let Some(value) = value {
                    meanwhile.fetch_add(usize::from(is_away), Relaxed);
                    wrong.fetch_add(usize::from(value != expected), Relaxed);
                    expected += 1;
                } else if all_are_there {
                    LOOKED.fetch_add(1, Release);
                }
                spin_loop();
            }
        }
    });
    let looked = LOOKED.load(Relaxed);
    let [meanwhile, wrong] = [meanwhile, wrong].map(AtomicUsize::into_inner);
    print!(
        "MANY_RING writer_cut_off cpus=3 filled_behind={BEHIND} looked={looked} \
         taken_meanwhile={meanwhile} wrong_afterwards={wrong}"
    );
    tries.ends(looked >= LOOKS && meanwhile == 0 && wrong == 0);
}

/// Each CPU takes two things and gives them back in the same order, so the first one is the first of
/// the list again while the second one was not there. There are exactly two for each CPU: nobody ever
/// finds the list empty, unless something is lost.
///
/// Without a count a CPU that has read the list before that exchanges it by mistake. Every number in
/// the list stays one of a thing, so a broken list leads nowhere else.
fn free_list<const COUNTED: u32>(tries: &mut Tries) {
    const STEPS: usize = 20_000;
    const THINGS: usize = 2 * MOST + 1;

    let mut rounds_wrong_in_all = 0;
    for count in counts() {
        let rounds = if COUNTED > 0 { 1 } else { 20 };
        let [taken, twice, missing] = [const { AtomicUsize::new(0) }; 3];
        let mut rounds_wrong = 0;
        for _ in 0..rounds {
            let list = Apart(FreeList::<Real, THINGS, COUNTED>::NEW);
            let holders = [const { Apart(AtomicU8::new(0)) }; THINGS];
            (1..=2 * count).for_each(|thing| list.0.put(thing));
            let over = AtomicBool::new(false);
            run::on(first(count), "free_list", LIMIT_US, &|_| {
                let mut steps = 0;
                while steps < STEPS && !over.load(Relaxed) {
                    steps += 1;
                    let things = [list.0.take(), list.0.take()];
                    for thing in things {
                        let wrong = match thing {
                            None => &missing,
                            Some(thing) if holders[thing].0.fetch_add(1, AcqRel) > 0 => &twice,
                            Some(_) => continue,
                        };
                        // The first one that notices ends the round.
                        if !over.swap(true, AcqRel) {
                            wrong.fetch_add(1, Relaxed);
                        }
                    }
                    for thing in things.into_iter().flatten() {
                        holders[thing].0.fetch_sub(1, AcqRel);
                        list.0.put(thing);
                    }
                }
                taken.fetch_add(2 * steps, Relaxed);
            });
            let is_whole = (0..2 * count).all(|_| list.0.take().is_some());
            let is_wrong = over.into_inner() || !is_whole || list.0.take().is_some();
            rounds_wrong += usize::from(is_wrong);
        }
        let [taken, twice, missing] = [taken, twice, missing].map(AtomicUsize::into_inner);
        print!(
            "FREE_LIST counted_bits={COUNTED} cpus={count} rounds={rounds} taken={taken} \
             rounds_wrong={rounds_wrong} twice={twice} missing={missing}"
        );
        tries.ends(rounds_wrong == 0 || COUNTED == 0 && count > 1);
        rounds_wrong_in_all += rounds_wrong;
    }
    if COUNTED == 0 && wake::there() > 1 {
        print!("FREE_LIST counted_bits=0 rounds_wrong_in_all={rounds_wrong_in_all}");
        tries.ends(rounds_wrong_in_all > 0);
    }
}

/// Words that belong together: all follow from the first.
fn words(number: usize) -> [usize; 4] {
    [number, 3 * number, !number, number ^ 0x5555]
}

/// The first CPU writes, with so many pauses in between, and the others read.
fn numbered(tries: &mut Tries, count: usize, pauses: usize) {
    const WRITES: usize = 50_000;

    let numbered = Apart(Numbered::<Real, 4>::NEW);
    // SAFETY: nobody else is here yet.
    unsafe { numbered.0.write(words(0)) };
    let over = AtomicBool::new(false);
    let [reads, again, longest, torn] = [const { AtomicUsize::new(0) }; 4];
    run::on(first(count), "numbered", LIMIT_US, &|place| {
        if place == 0 {
            for number in 1..=WRITES {
                // SAFETY: only this CPU writes.
                unsafe { numbered.0.write(words(number)) };
                (0..pauses).for_each(|_| spin_loop());
            }
            over.store(true, Release);
            return;
        }
        let [mut own_reads, mut own_again, mut own_longest, mut own_torn] = [0; 4];
        let mut in_a_row = 0;
        while !over.load(Acquire) {
            if let Some(values) = numbered.0.try_read() {
                own_reads += 1;
                own_torn += usize::from(values != words(values[0]));
                in_a_row = 0;
            } else {
                own_again += 1;
                in_a_row += 1;
                own_longest = own_longest.max(in_a_row);
                spin_loop();
            }
        }
        reads.fetch_add(own_reads, Relaxed);
        again.fetch_add(own_again, Relaxed);
        longest.fetch_max(own_longest, Relaxed);
        torn.fetch_add(own_torn, Relaxed);
    });
    let [reads, again, longest, torn] = [reads, again, longest, torn].map(AtomicUsize::into_inner);
    print!(
        "NUMBERED cpus={count} writes={WRITES} pauses_between={pauses} reads={reads} torn={torn} \
         again={again} most_in_a_row={longest}"
    );
    tries.ends(torn == 0 && numbered.0.read() == words(WRITES));
}

/// When the writer uses the old copy again.
#[derive(Clone, Copy)]
enum How {
    /// Without asking anybody.
    AtOnce,
    /// When every CPU was outside once.
    Inside,
    /// The same, but the readers stay inside and only say that they hold nothing.
    HoldNothing,
    /// When no CPU has marked it.
    Marks,
}

/// Two copies. The first CPU writes the one that is not in use, exchanges them, and goes on with the
/// other one as soon as it may.
fn replaced(tries: &mut Tries, count: usize, how: How) {
    const TIMES: usize = 20_000;

    // An address is not 0. Here it is the number of the copy + 1.
    let copies: [_; 2] = [const { Apart([const { AtomicUsize::new(0) }; 4]) }; 2];
    let write = |copy: usize, number| {
        for (word, value) in copies[copy - 1].0.iter().zip(words(number)) {
            word.store(value, Relaxed);
        }
    };
    let current = Apart(AtomicUsize::new(1));
    write(1, 0);
    let inside = Inside::<Real, MOST>::NEW;
    let marks = Marks::<Real, MOST>::NEW;
    let over = AtomicBool::new(false);
    let [times, reads, torn] = [const { AtomicUsize::new(0) }; 3];

    run::on(first(count), "replaced", LIMIT_US, &|place| {
        if place == 0 {
            let mut unused = 2;
            let mut number = 0;
            // What has to go wrong goes on until it does.
            let is_missing = || matches!(how, How::AtOnce) && torn.load(Relaxed) == 0;
            while number < TIMES || is_missing() && number < 100 * TIMES {
                number += 1;
                write(unused, number);
                unused = match how {
                    How::AtOnce => current.0.swap(unused, AcqRel),
                    How::Inside | How::HoldNothing => inside.replace(&current.0, unused),
                    How::Marks => marks.replace(&current.0, unused),
                };
            }
            times.store(number, Relaxed);
            over.store(true, Release);
            return;
        }
        let read = |copy: usize| -> bool {
            let copy = &copies[copy - 1].0;
            let values = array::from_fn(|index| copy[index].load(Relaxed));
            values != words(values[0])
        };
        let mut own_reads = 0;
        if matches!(how, How::HoldNothing) {
            inside.enter(place);
        }
        while !over.load(Acquire) {
            let is_torn = match how {
                How::AtOnce => read(current.0.load(Acquire)),
                How::Inside => {
                    inside.enter(place);
                    let is_torn = read(current.0.load(Acquire));
                    inside.leave(place);
                    is_torn
                }
                How::HoldNothing => {
                    let is_torn = read(current.0.load(Acquire));
                    inside.hold_nothing(place);
                    is_torn
                }
                How::Marks => {
                    let is_torn = read(marks.enter(place, &current.0));
                    marks.leave(place);
                    is_torn
                }
            };
            own_reads += 1;
            if is_torn {
                torn.fetch_add(1, Relaxed);
            }
        }
        if matches!(how, How::HoldNothing) {
            inside.leave(place);
        }
        reads.fetch_add(own_reads, Relaxed);
    });

    let [times, reads, torn] = [times, reads, torn].map(AtomicUsize::into_inner);
    let name = match how {
        How::AtOnce => "at_once",
        How::Inside => "all_were_outside",
        How::HoldNothing => "all_hold_nothing",
        How::Marks => "no_mark",
    };
    print!("REPLACED used_again={name} cpus={count} times={times} reads={reads} torn={torn}");
    tries.ends(reads > 0 && (torn > 0) == matches!(how, How::AtOnce));
}
