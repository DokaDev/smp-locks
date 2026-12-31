// SPDX-License-Identifier: GPL-2.0-or-later
//! The structures that need no lock against the same with one, and words of different CPUs in one line
//! of the cache.

use core::hint::spin_loop;
use core::sync::atomic::{
    AtomicU64, AtomicUsize,
    Ordering::{self, Acquire, Relaxed},
};

use two_at_once::Lock;
use two_at_once::counter::Counter;
use two_at_once::many_ring::ManyRing;
use two_at_once::mcs::Mcs;
use two_at_once::memory::{Memory, Plain, Real};
use two_at_once::numbered::Numbered;
use two_at_once::read_first::ReadFirst;
use two_at_once::replaced::{Inside, Marks};
use two_at_once::ring::Ring;

use super::{FOR_US, Rows, numbers, rate};
use crate::cpu::{self, MOST};
use crate::tries::Apart;
use crate::{apic, wake};

/// As `Real`, but nothing has a line of the cache of its own.
struct InOneLine;

impl Memory for InOneLine {
    type Word = <Real as Memory>::Word;
    type Plain = <Real as Memory>::Plain;
    type OwnWord = Self::Word;
    type OwnPlain = Self::Plain;

    fn fence(order: Ordering) {
        Real::fence(order);
    }

    fn pause() {
        Real::pause();
    }
}

type PlainWord = <Real as Memory>::Plain;

pub fn all(rows: &mut Rows) {
    for count in numbers() {
        counters(rows, *count);
        neighbours(rows, *count);
        readers(rows, *count);
    }
    if wake::there() > 1 {
        ring::<Real>(rows, "ring_apart");
        ring::<InOneLine>(rows, "ring_in_one_line");
        for count in numbers().iter().filter(|count| **count > 1) {
            many_ring::<Real>(rows, *count, "many_ring_apart");
            many_ring::<InOneLine>(rows, *count, "many_ring_in_one_line");
            ring_with_lock::<ReadFirst<Real>>(rows, *count, "read_first");
            ring_with_lock::<Mcs<Real>>(rows, *count, "mcs");
        }
    }
}

/// A lock with a place for each CPU, and what is behind it.
struct Behind<L: Lock<Real>, T> {
    lock: Apart<L>,
    places: [Apart<L::Place>; MOST],
    data: Apart<T>,
}

impl<L: Lock<Real>, T> Behind<L, T> {
    fn new(data: T) -> Self {
        Behind {
            lock: Apart(L::NEW),
            places: [const { Apart(L::NEW_PLACE) }; MOST],
            data: Apart(data),
        }
    }

    fn with<R>(&self, place: usize, request: impl FnOnce(&T) -> R) -> R {
        // SAFETY: each CPU has a place of its own, that outlives the lock.
        unsafe { self.lock.0.lock(&self.places[place].0) };
        let result = request(&self.data.0);
        // SAFETY: taken above, with the same place.
        unsafe { self.lock.0.unlock(&self.places[place].0) };
        result
    }
}

/// Each CPU adds 1 again and again.
fn counters(rows: &mut Rows, count: usize) {
    let mut row = |name: &str, add: &(dyn Fn(usize) + Sync), sum: &dyn Fn() -> usize| {
        let rate = rate(count, FOR_US, |place| {
            add(place);
            true
        });
        rate.print(
            rows,
            format_args!("COUNTER how={name} cpus={count}"),
            0..count,
            1,
        );
        rows.check(sum() as u64 == rate.all());
    };
    let word = Apart(AtomicUsize::new(0));
    let add = |_| _ = word.0.fetch_add(1, Relaxed);
    row("one_word", &add, &|| word.0.load(Relaxed));
    let one_line = Apart(Counter::<Real, MOST>::NEW);
    let add = |place| one_line.0.add(place, 1);
    row("parts_in_one_line", &add, &|| one_line.0.sum());
    let parts = [const { Apart(Counter::<Real, 1>::NEW) }; MOST];
    let add = |place: usize| parts[place].0.add(0, 1);
    row("parts_apart", &add, &|| {
        parts.iter().map(|part| part.0.sum()).sum()
    });
    let behind = Behind::<ReadFirst<Real>, PlainWord>::new(Plain::ZERO);
    row(
        "lock_read_first",
        &|place| behind.with(place, add_one),
        &|| behind.with(0, read),
    );
    let behind = Behind::<Mcs<Real>, PlainWord>::new(Plain::ZERO);
    row("lock_mcs", &|place| behind.with(place, add_one), &|| {
        behind.with(0, read)
    });
}

/// Both only behind a lock.
fn add_one(word: &PlainWord) {
    // SAFETY: the lock around it keeps all others out.
    unsafe { word.write(word.read() + 1) };
}

fn read(word: &PlainWord) -> usize {
    // SAFETY: as above.
    unsafe { word.read() }
}

/// Each CPU adds to a word of its own. Only where the words lie is different.
fn neighbours(rows: &mut Rows, count: usize) {
    const WORDS: usize = 128 / 8;

    for bytes in [8, 64, 128] {
        for locked in [false, true] {
            let words = [const { Apart([const { AtomicU64::new(0) }; WORDS]) }; MOST];
            let word = |place: usize| {
                let index = place * bytes / 8;
                &words[index / WORDS].0[index % WORDS]
            };
            let rate = rate(count, FOR_US, |place| {
                let word = word(place);
                if locked {
                    word.fetch_add(1, Relaxed);
                } else {
                    word.store(word.load(Relaxed) + 1, Relaxed);
                }
                true
            });
            rate.print(
                rows,
                format_args!("NEIGHBOURS bytes={bytes} locked={locked} cpus={count}"),
                0..count,
                1,
            );
            let sum: u64 = (0..count).map(|place| word(place).load(Relaxed)).sum();
            rows.check(sum == rate.all());
        }
    }
}

/// Words that belong together: all follow from the first.
fn words(number: usize) -> [usize; 4] {
    [number, 3 * number, !number, number ^ 0x5555]
}

type Words = [AtomicUsize; 4];

fn write(copy: &Words, number: usize) {
    for (word, value) in copy.iter().zip(words(number)) {
        word.store(value, Relaxed);
    }
}

fn read_words(copy: &Words) -> [usize; 4] {
    core::array::from_fn(|index| copy[index].load(Relaxed))
}

/// Name, and what a reader and the writer do. They get the place of the CPU, and the writer a number that
/// the words follow from.
type ReadersRow<'a> =
    dyn FnMut(&str, &(dyn Fn(usize) -> [usize; 4] + Sync), &(dyn Fn(usize, usize) + Sync)) + 'a;

/// All read four words, and the last CPU writes them every 10 us, if it is not alone.
fn readers(rows: &mut Rows, count: usize) {
    const BETWEEN_WRITES_US: u64 = 10;

    let readers = (count - 1).max(1);
    let torn = AtomicU64::new(0);
    let number = AtomicUsize::new(0);
    let mut row = |name: &str,
                   read: &(dyn Fn(usize) -> [usize; 4] + Sync),
                   write: &(dyn Fn(usize, usize) + Sync)| {
        let rate = rate(count, FOR_US, |place| {
            if place < readers {
                let values = read(place);
                if values != words(values[0]) {
                    torn.fetch_add(1, Relaxed);
                }
                return true;
            }
            write(place, number.fetch_add(1, Relaxed) + 1);
            let until = cpu::now() + apic::from_us(BETWEEN_WRITES_US);
            while cpu::now() < until {
                spin_loop();
            }
            false
        });
        rate.print(
            rows,
            format_args!("READERS how={name} cpus={count}"),
            0..readers,
            1,
        );
        rows.check(torn.load(Relaxed) == 0);
    };

    let numbered = Apart(Numbered::<Real, 4>::NEW);
    // SAFETY: only one CPU writes, and no interrupt reads.
    let write_numbered = |_, number| unsafe { numbered.0.write(words(number)) };
    write_numbered(0, 0);
    row("numbered", &|_| numbered.0.read(), &write_numbered);

    inside::<Real>(&mut row, "inside_apart");
    inside::<InOneLine>(&mut row, "inside_in_one_line");
    marks::<Real>(&mut row, "marks_apart");
    marks::<InOneLine>(&mut row, "marks_in_one_line");

    let behind = Behind::<ReadFirst<Real>, Words>::new(first());
    row(
        "lock_read_first",
        &|place| behind.with(place, read_words),
        &|place, number| behind.with(place, |copy| write(copy, number)),
    );
    let behind = Behind::<Mcs<Real>, Words>::new(first());
    row(
        "lock_mcs",
        &|place| behind.with(place, read_words),
        &|place, number| behind.with(place, |copy| write(copy, number)),
    );
}

fn first() -> Words {
    let copy = [const { AtomicUsize::new(0) }; 4];
    write(&copy, 0);
    copy
}

/// Two copies, of which one is current. An address is not 0, here it is the number of the copy + 1.
struct Copies {
    copies: [Apart<Words>; 2],
    current: Apart<AtomicUsize>,
    unused: AtomicUsize,
}

impl Copies {
    fn new() -> Self {
        Copies {
            copies: [Apart(first()), Apart(first())],
            current: Apart(AtomicUsize::new(1)),
            unused: AtomicUsize::new(2),
        }
    }

    fn at(&self, address: usize) -> &Words {
        &self.copies[address - 1].0
    }

    /// `replace` gives back the one that nobody reads any more.
    fn write(&self, number: usize, replace: impl FnOnce(&AtomicUsize, usize) -> usize) {
        let new = self.unused.load(Relaxed);
        write(self.at(new), number);
        self.unused.store(replace(&self.current.0, new), Relaxed);
    }
}

fn inside<M: Memory<Word = AtomicUsize>>(row: &mut ReadersRow, name: &str) {
    let inside = Apart(Inside::<M, MOST>::NEW);
    let copies = Copies::new();
    row(
        name,
        &|place| {
            inside.0.enter(place);
            let values = read_words(copies.at(copies.current.0.load(Acquire)));
            inside.0.leave(place);
            values
        },
        &|_, number| copies.write(number, |current, new| inside.0.replace(current, new)),
    );
}

fn marks<M: Memory<Word = AtomicUsize>>(row: &mut ReadersRow, name: &str) {
    let marks = Apart(Marks::<M, MOST>::NEW);
    let copies = Copies::new();
    row(
        name,
        &|place| {
            let values = read_words(copies.at(marks.0.enter(place, &copies.current.0)));
            marks.0.leave(place);
            values
        },
        &|_, number| copies.write(number, |current, new| marks.0.replace(current, new)),
    );
}

const SLOTS: usize = 64;

fn ring<M: Memory>(rows: &mut Rows, name: &str) {
    let ring = Apart(Ring::<M, SLOTS>::NEW);
    // SAFETY: only the second CPU puts something in.
    let put = |value| unsafe { ring.0.put(value) };
    // SAFETY: only the first CPU takes something out.
    let take = || unsafe { ring.0.take() };
    rings(rows, name, 2, put, take);
}

fn many_ring<M: Memory>(rows: &mut Rows, count: usize, name: &str) {
    let ring = Apart(ManyRing::<M, SLOTS>::NEW);
    // SAFETY: only the first CPU takes something out.
    let take = || unsafe { ring.0.take() };
    rings(rows, name, count, |value| ring.0.put(value), take);
}

/// From all others to the first CPU. What counts is what comes out.
fn rings(
    rows: &mut Rows,
    name: &str,
    count: usize,
    put: impl Fn(usize) -> bool + Sync,
    take: impl Fn() -> Option<usize> + Sync,
) {
    let rate = rate(count, FOR_US, |place| {
        let done = if place == 0 {
            take().is_some()
        } else {
            put(place)
        };
        if !done {
            spin_loop();
        }
        done
    });
    rate.print(rows, format_args!("RING how={name} cpus={count}"), 0..1, 1);
    let left = core::iter::from_fn(&take).count() as u64;
    let put_in: u64 = rate.turns[1..].iter().sum();
    rows.check(put_in == rate.turns[0] + left);
}

/// Everything plain, because the lock keeps the CPUs apart.
struct PlainRing {
    put: PlainWord,
    taken: PlainWord,
    slots: [PlainWord; SLOTS],
}

fn ring_with_lock<L: Lock<Real>>(rows: &mut Rows, count: usize, name: &str) {
    let behind = Behind::<L, _>::new(PlainRing {
        put: Plain::ZERO,
        taken: Plain::ZERO,
        slots: [const { PlainWord::ZERO }; SLOTS],
    });
    let put = |place: usize| {
        behind.with(place, |ring| {
            // SAFETY: the lock keeps all others out.
            unsafe {
                let put = ring.put.read();
                let has_room = put - ring.taken.read() < SLOTS;
                if has_room {
                    ring.slots[put % SLOTS].write(place);
                    ring.put.write(put + 1);
                }
                has_room
            }
        })
    };
    let take = || {
        behind.with(0, |ring| {
            // SAFETY: as above.
            unsafe {
                let taken = ring.taken.read();
                (taken != ring.put.read()).then(|| {
                    ring.taken.write(taken + 1);
                    ring.slots[taken % SLOTS].read()
                })
            }
        })
    };
    let name = match name {
        "mcs" => "lock_mcs",
        _ => "lock_read_first",
    };
    rings(rows, name, count, put, take);
}
