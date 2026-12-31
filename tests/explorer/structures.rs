// SPDX-License-Identifier: GPL-2.0-or-later
//! Cases for what goes without a lock.

use std::sync::atomic::Ordering::{Acquire, Relaxed, Release};

use two_at_once::counter::Counter;
use two_at_once::free_list::FreeList;
use two_at_once::many_ring::ManyRing;
use two_at_once::memory::{Memory, Plain, Word};
use two_at_once::numbered::Numbered;
use two_at_once::replaced::{Inside, Marks};
use two_at_once::ring::Ring;

use crate::flows::{Alone, Case, Explored, Shared, say};

const MINUS_ONE: usize = usize::MAX;

/// The first two CPUs add twice each, the third one reads the sum twice.
pub struct Sums {
    counter: Counter<Explored, 2>,
}

impl Sums {
    pub fn new() -> Self {
        Self {
            counter: Counter::NEW,
        }
    }
}

impl Case for Sums {
    fn cpus(&self) -> usize {
        3
    }

    fn cpu(&self, me: usize) {
        if me < 2 {
            self.counter.add(me, 1);
            self.counter.add(me, 1);
        } else {
            let first = self.counter.sum();
            let second = self.counter.sum();
            assert!(first <= second && second <= 4, "a sum that never was");
        }
    }

    fn end(&self, _said: &mut Vec<usize>) {
        assert_eq!(self.counter.sum(), 4, "additions");
    }
}

/// CPU 0 adds 1, and only then CPU 1 subtracts 1. CPU 2 reads the sum: 0, 1, or -1, which never was.
pub struct SumsWithLess {
    counter: Counter<Explored, 2>,
    added: Shared,
}

impl SumsWithLess {
    pub fn new() -> Self {
        Self {
            counter: Counter::NEW,
            added: Shared::ZERO,
        }
    }
}

impl Case for SumsWithLess {
    fn cpus(&self) -> usize {
        3
    }

    fn cpu(&self, me: usize) {
        match me {
            0 => {
                self.counter.add(0, 1);
                self.added.store(1, Release);
            }
            1 => {
                while self.added.load(Acquire) == 0 {
                    Explored::pause();
                }
                self.counter.add(1, MINUS_ONE);
            }
            _ => assert_ne!(self.counter.sum(), MINUS_ONE, "a sum that never was"),
        }
    }
}

/// An interrupt adds to the same part as the code that it has cut off.
pub struct SumsInInterrupt {
    at_once: bool,
    counter: Counter<Explored, 1>,
}

impl SumsInInterrupt {
    pub fn new(at_once: bool) -> Self {
        Self {
            at_once,
            counter: Counter::NEW,
        }
    }

    fn add(&self) {
        if self.at_once {
            self.counter.add_at_once(0, 1);
        } else {
            self.counter.add(0, 1);
        }
    }
}

impl Case for SumsInInterrupt {
    fn cpus(&self) -> usize {
        1
    }

    fn cpu(&self, _me: usize) {
        self.add();
    }

    fn interrupted(&self) -> &[usize] {
        &[0]
    }

    fn interrupt(&self, _me: usize) {
        self.add();
        say(1);
    }

    fn end(&self, said: &mut Vec<usize>) {
        assert_eq!(self.counter.sum(), 1 + said.len(), "additions");
    }
}

/// CPU 0 puts the numbers from 1 to `COUNT` in, CPU 1 takes them out.
pub struct OneToOne<const SLOTS: usize, const COUNT: usize> {
    ring: Ring<Explored, SLOTS>,
}

impl<const SLOTS: usize, const COUNT: usize> OneToOne<SLOTS, COUNT> {
    pub fn new() -> Self {
        Self::with(Ring::NEW)
    }

    pub fn with(ring: Ring<Explored, SLOTS>) -> Self {
        Self { ring }
    }
}

impl<const SLOTS: usize, const COUNT: usize> Case for OneToOne<SLOTS, COUNT> {
    fn cpus(&self) -> usize {
        2
    }

    fn cpu(&self, me: usize) {
        for value in 1..=COUNT {
            // SAFETY: one CPU puts and one takes.
            unsafe {
                if me == 0 {
                    while !self.ring.put(value) {
                        Explored::pause();
                    }
                } else {
                    let taken = loop {
                        if let Some(taken) = self.ring.take() {
                            break taken;
                        }
                        Explored::pause();
                    };
                    assert_eq!(taken, value, "taken");
                }
            }
        }
    }

    fn end(&self, _said: &mut Vec<usize>) {
        // SAFETY: all have ended.
        assert_eq!(unsafe { self.ring.take() }, None);
    }
}

/// CPU 0 takes, all others put `COUNT` numbers in, which say from whom they are and which one it is.
pub struct ManyToOne<const CPUS: usize, const SLOTS: usize, const COUNT: usize> {
    ring: ManyRing<Explored, SLOTS>,
}

impl<const CPUS: usize, const SLOTS: usize, const COUNT: usize> ManyToOne<CPUS, SLOTS, COUNT> {
    pub fn new() -> Self {
        Self::with(ManyRing::NEW)
    }

    pub fn with(ring: ManyRing<Explored, SLOTS>) -> Self {
        Self { ring }
    }
}

impl<const CPUS: usize, const SLOTS: usize, const COUNT: usize> Case
    for ManyToOne<CPUS, SLOTS, COUNT>
{
    fn cpus(&self) -> usize {
        CPUS
    }

    fn cpu(&self, me: usize) {
        if me > 0 {
            for number in 0..COUNT {
                while !self.ring.put(me * 10 + number) {
                    assert!((CPUS - 1) * COUNT > SLOTS, "full with room for all");
                    Explored::pause();
                }
            }
            return;
        }
        let mut next = [0; CPUS];
        for _ in 0..(CPUS - 1) * COUNT {
            let taken = loop {
                // SAFETY: only this CPU takes.
                if let Some(taken) = unsafe { self.ring.take() } {
                    break taken;
                }
                Explored::pause();
            };
            let next = &mut next[taken / 10];
            assert_eq!(taken % 10, *next, "the next one of this CPU");
            *next += 1;
        }
    }

    fn end(&self, _said: &mut Vec<usize>) {
        // SAFETY: all have ended.
        assert_eq!(unsafe { self.ring.take() }, None);
    }
}

/// CPUs 1 and 2 put one number in each. When CPU 1 is done, CPU 0 takes: it should find something.
pub struct CutOffInRing {
    ring: ManyRing<Explored, 2>,
    done: Shared,
}

impl CutOffInRing {
    pub fn new() -> Self {
        Self {
            ring: ManyRing::NEW,
            done: Shared::ZERO,
        }
    }
}

impl Case for CutOffInRing {
    fn cpus(&self) -> usize {
        3
    }

    fn cpu(&self, me: usize) {
        if me > 0 {
            assert!(self.ring.put(me));
            if me == 1 {
                self.done.store(1, Release);
            }
            return;
        }
        while self.done.load(Acquire) == 0 {
            Explored::pause();
        }
        // SAFETY: only this CPU takes.
        let taken = unsafe { self.ring.take() };
        assert!(taken.is_some(), "found empty with a finished one in it");
    }
}

#[derive(Clone, Copy)]
pub enum Act {
    Take,
    /// The one taken first.
    Put,
}

/// Every CPU takes things from the list and puts them back. Whoever has one writes to it.
pub struct Things<const THINGS: usize, const COUNTED: u32> {
    acts: &'static [&'static [Act]],
    list: FreeList<Explored, THINGS, COUNTED>,
    owners: [Alone; THINGS],
}

impl<const THINGS: usize, const COUNTED: u32> Things<THINGS, COUNTED> {
    pub fn new(acts: &'static [&'static [Act]]) -> Self {
        Self {
            acts,
            list: FreeList::NEW,
            owners: [const { Alone::ZERO }; THINGS],
        }
    }

    /// Before the first step. Not in `new`: the words have to stay where they are from then on.
    pub fn filled(self) -> Box<Self> {
        let things = Box::new(self);
        for thing in (1..THINGS).rev() {
            things.list.put(thing);
        }
        things
    }
}

impl<const THINGS: usize, const COUNTED: u32> Case for Things<THINGS, COUNTED> {
    fn cpus(&self) -> usize {
        self.acts.len()
    }

    fn cpu(&self, me: usize) {
        let mut held = [0; 4];
        let (mut first, mut count) = (0, 0);
        for act in self.acts[me] {
            match act {
                Act::Take => {
                    if let Some(thing) = self.list.take() {
                        // SAFETY: if the list is right, nobody else has it now.
                        unsafe { self.owners[thing].write(me + 1) };
                        held[count] = thing;
                        count += 1;
                    }
                }
                Act::Put if first < count => {
                    let thing = held[first];
                    first += 1;
                    // SAFETY: as above.
                    unsafe {
                        assert_eq!(self.owners[thing].read(), me + 1, "still the owner");
                        self.owners[thing].write(0);
                    }
                    self.list.put(thing);
                }
                Act::Put => {}
            }
        }
        for thing in &held[first..count] {
            say(*thing);
        }
    }

    fn end(&self, said: &mut Vec<usize>) {
        let mut all = said.clone();
        while let Some(thing) = self.list.take() {
            assert!(all.len() < 2 * THINGS, "the list is a circle");
            all.push(thing);
        }
        all.sort_unstable();
        assert!(all.into_iter().eq(1..THINGS), "every thing once");
        said.clear();
    }
}

/// CPU 0 writes the pairs (1, 1), (2, 2) and so on, the others read `READS` times.
pub struct Pairs<const CPUS: usize, const WRITES: usize, const READS: usize> {
    pair: Numbered<Explored, 2>,
}

impl<const CPUS: usize, const WRITES: usize, const READS: usize> Pairs<CPUS, WRITES, READS> {
    pub fn new() -> Self {
        Self {
            pair: Numbered::NEW,
        }
    }
}

impl<const CPUS: usize, const WRITES: usize, const READS: usize> Case
    for Pairs<CPUS, WRITES, READS>
{
    fn cpus(&self) -> usize {
        CPUS
    }

    fn cpu(&self, me: usize) {
        if me == 0 {
            for value in 1..=WRITES {
                // SAFETY: only this CPU writes.
                unsafe { self.pair.write([value; 2]) };
            }
            return;
        }
        let mut last = 0;
        for _ in 0..READS {
            let [first, second] = self.pair.read();
            assert_eq!(first, second, "one old and one new");
            assert!(first >= last, "older than before");
            last = first;
        }
    }

    fn end(&self, _said: &mut Vec<usize>) {
        assert_eq!(self.pair.try_read(), Some([WRITES; 2]));
    }
}

/// An interrupt reads on the CPU that writes.
pub struct ReadInInterrupt {
    pair: Numbered<Explored, 2>,
}

impl ReadInInterrupt {
    pub fn new() -> Self {
        Self {
            pair: Numbered::NEW,
        }
    }
}

impl Case for ReadInInterrupt {
    fn cpus(&self) -> usize {
        1
    }

    fn cpu(&self, _me: usize) {
        // SAFETY: only this CPU writes. That an interrupt reads is the mistake.
        unsafe { self.pair.write([1; 2]) };
    }

    fn interrupted(&self) -> &[usize] {
        &[0]
    }

    fn interrupt(&self, _me: usize) {
        self.pair.read();
    }
}

#[derive(Clone, Copy)]
pub enum Until {
    /// Every reader was outside.
    Outside,
    /// The same, but the readers stay inside and say in between that they hold nothing.
    HoldNothing,
    NotMarked,
}

/// CPU 0 replaces a copy of two words `WRITES` times and uses the old copy for the next one. The others
/// read it `READS` times.
pub struct Copies<const CPUS: usize, const WRITES: usize, const READS: usize> {
    until: Until,
    /// The number of a copy, from 1 on.
    current: Shared,
    copies: [[Alone; 2]; 2],
    inside: Inside<Explored, CPUS>,
    marks: Marks<Explored, CPUS>,
}

impl<const CPUS: usize, const WRITES: usize, const READS: usize> Copies<CPUS, WRITES, READS> {
    pub fn new(until: Until) -> Box<Self> {
        let copies = Box::new(Self {
            until,
            current: Shared::ZERO,
            copies: [const { [const { Alone::ZERO }; 2] }; 2],
            inside: Inside::NEW,
            marks: Marks::NEW,
        });
        copies.current.store(1, Relaxed);
        copies
    }

    fn read(&self, copy: usize) {
        let [first, second] = &self.copies[copy - 1];
        // SAFETY: the writer leaves this copy alone, if the waiting is right.
        let (first, second) = unsafe { (first.read(), second.read()) };
        assert_eq!(first, second, "one old and one new");
    }
}

impl<const CPUS: usize, const WRITES: usize, const READS: usize> Case
    for Copies<CPUS, WRITES, READS>
{
    fn cpus(&self) -> usize {
        CPUS
    }

    fn cpu(&self, me: usize) {
        if me == 0 {
            let mut spare = 2;
            for value in 1..=WRITES {
                for word in &self.copies[spare - 1] {
                    // SAFETY: nobody uses this copy, if the waiting is right.
                    unsafe { word.write(value) };
                }
                spare = match self.until {
                    Until::NotMarked => self.marks.replace(&self.current, spare),
                    _ => self.inside.replace(&self.current, spare),
                };
            }
            return;
        }
        if let Until::HoldNothing = self.until {
            self.inside.enter(me);
        }
        for _ in 0..READS {
            match self.until {
                Until::Outside => {
                    self.inside.enter(me);
                    self.read(self.current.load(Acquire));
                    self.inside.leave(me);
                }
                Until::HoldNothing => {
                    self.read(self.current.load(Acquire));
                    self.inside.hold_nothing(me);
                }
                Until::NotMarked => {
                    self.read(self.marks.enter(me, &self.current));
                    self.marks.leave(me);
                }
            }
        }
        if let Until::HoldNothing = self.until {
            self.inside.leave(me);
        }
    }
}
