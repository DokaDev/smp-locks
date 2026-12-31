// SPDX-License-Identifier: GPL-2.0-or-later
//! Cases for the stock of pages of each CPU. The common allocator is a pile here, made of words that
//! the explorer watches, behind a ticket lock.

use two_at_once::Lock;
use two_at_once::memory::Plain;
use two_at_once::stock::{Common, Stock};
use two_at_once::ticket::Ticket;

use crate::flows::{Alone, Case, Explored, interrupts, say};
use crate::structures::Act;

/// The pages from 1 to `PAGES` - 1.
struct Pile<const PAGES: usize> {
    lock: Ticket<Explored>,
    count: Alone,
    pages: [Alone; PAGES],
    /// No interrupts while a CPU has the lock.
    off: bool,
}

impl<const PAGES: usize> Pile<PAGES> {
    fn full(off: bool) -> Self {
        let pile = Self {
            off,
            lock: Ticket::NEW,
            count: Alone::ZERO,
            pages: [const { Alone::ZERO }; PAGES],
        };
        pile.give(1..PAGES);
        pile
    }

    fn locked(&self, work: impl FnOnce(&mut usize)) {
        if self.off {
            interrupts(false);
        }
        // SAFETY: a flow holds the lock once at a time, and only its holder uses the pile.
        unsafe {
            self.lock.lock(&());
            let mut count = self.count.read();
            work(&mut count);
            self.count.write(count);
            self.lock.unlock(&());
        }
        if self.off {
            interrupts(true);
        }
    }
}

impl<const PAGES: usize> Common for Pile<PAGES> {
    fn take(&self, wanted: usize, mut keep: impl FnMut(usize)) {
        self.locked(|count| {
            for _ in 0..wanted.min(*count) {
                *count -= 1;
                // SAFETY: this CPU holds the lock.
                keep(unsafe { self.pages[*count].read() });
            }
        });
    }

    fn give(&self, pages: impl Iterator<Item = usize>) {
        self.locked(|count| {
            for page in pages {
                // SAFETY: this CPU holds the lock.
                unsafe { self.pages[*count].write(page) };
                *count += 1;
            }
        });
    }
}

/// When interrupts are off.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Off {
    Never,
    WithTheLock,
    /// From the first look at the stock to the last.
    AllTheTime,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Extra {
    Nothing,
    /// An interrupt on CPU 0 takes a page.
    Interrupt(Off),
    /// Whoever gets none expects that none lies anywhere.
    NoneLeft,
    /// There are so many that nobody gets none.
    Enough,
}

/// Every CPU takes pages and gives them back. Whoever has one writes to it.
pub struct Pages<const PAGES: usize, const ROOM: usize, const MOVED: usize> {
    acts: &'static [&'static [Act]],
    extra: Extra,
    pile: Pile<PAGES>,
    stocks: [Stock<Explored, ROOM, MOVED>; 3],
    contents: [Alone; PAGES],
}

impl<const PAGES: usize, const ROOM: usize, const MOVED: usize> Pages<PAGES, ROOM, MOVED> {
    pub fn new(acts: &'static [&'static [Act]], extra: Extra) -> Box<Self> {
        Box::new(Self {
            acts,
            extra,
            pile: Pile::full(extra == Extra::Interrupt(Off::WithTheLock)),
            stocks: [const { Stock::NEW }; 3],
            contents: [const { Alone::ZERO }; PAGES],
        })
    }

    fn take(&self, me: usize, owner: usize) -> Option<usize> {
        // SAFETY: the stock of this CPU. If an interrupt may come in between, that is the mistake.
        let page = unsafe { self.stocks[me].take(&self.pile) }?;
        // SAFETY: if all is right, nobody else has this page now.
        unsafe { self.contents[page].write(owner) };
        Some(page)
    }

    fn give(&self, me: usize, owner: usize, page: usize) {
        // SAFETY: as in `take`.
        unsafe {
            assert_eq!(self.contents[page].read(), owner, "still the owner");
            self.contents[page].write(0);
            self.stocks[me].give(&self.pile, page);
        }
    }
}

impl<const PAGES: usize, const ROOM: usize, const MOVED: usize> Case for Pages<PAGES, ROOM, MOVED> {
    fn cpus(&self) -> usize {
        self.acts.len()
    }

    fn cpu(&self, me: usize) {
        let off = me == 0 && self.extra == Extra::Interrupt(Off::AllTheTime);
        let mut held = [0; 4];
        let (mut first, mut count) = (0, 0);
        for act in self.acts[me] {
            if off {
                interrupts(false);
            }
            match act {
                Act::Take => {
                    if let Some(page) = self.take(me, me + 1) {
                        held[count] = page;
                        count += 1;
                    } else if self.extra == Extra::Enough {
                        panic!("none, and there are enough");
                    } else if self.extra == Extra::NoneLeft {
                        let lying: usize = self.stocks.iter().map(Stock::count).sum();
                        assert_eq!(lying, 0, "none for this CPU, and in the stocks");
                    }
                }
                Act::Put if first < count => {
                    self.give(me, me + 1, held[first]);
                    first += 1;
                }
                Act::Put => {}
            }
            if off {
                interrupts(true);
            }
        }
        for page in &held[first..count] {
            say(*page);
        }
    }

    fn interrupted(&self) -> &[usize] {
        match self.extra {
            Extra::Interrupt(_) => &[0],
            _ => &[],
        }
    }

    fn interrupt(&self, me: usize) {
        const OWNER: usize = 100;
        if let Some(page) = self.take(me, OWNER) {
            self.give(me, OWNER, page);
        }
    }

    /// All are there, no matter where.
    fn end(&self, said: &mut Vec<usize>) {
        let mut all = said.clone();
        for stock in &self.stocks {
            // SAFETY: all have ended.
            unsafe { stock.empty(&self.pile) };
            assert_eq!(stock.count(), 0, "emptied");
        }
        self.pile.take(PAGES, |page| all.push(page));
        all.sort_unstable();
        assert!(all.into_iter().eq(1..PAGES), "every page once");
        said.clear();
    }
}
