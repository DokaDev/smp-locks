// SPDX-License-Identifier: GPL-2.0-or-later
//! A stock of pages for each CPU in front of the allocator and its lock. With room for as many pages as
//! are moved at once it is like one stack, with room for twice as many like two that are exchanged.

use core::cell::UnsafeCell;
use core::sync::atomic::{
    AtomicU8, AtomicU64, AtomicUsize,
    Ordering::{AcqRel, Relaxed},
};

use two_at_once::Lock;
use two_at_once::exchange::Exchange;
use two_at_once::memory::Real;
use two_at_once::stock::{Common, Stock};
use which_page_next::buddy::Buddy;
use which_page_next::memory_map::MemoryMap;
use which_page_next::{PageAllocator, PageRange};

use super::pages::{Access, Locked, POOL, Shared, map_of_pool, with};
use super::{Apart, LIMIT_US, Tries, counts, first};
use crate::cpu::{self, MOST};
use crate::{apic, memory, run};

/// Pages that go between a stock and the allocator at once.
pub const MOVED: usize = 16;

type Stocks<const ROOM: usize> = [Apart<Stock<Real, ROOM, MOVED>>; MOST];

/// The allocator behind its lock, for all CPUs.
pub struct All<L: Lock<Real>> {
    access: Locked<L>,
    shared: Shared,
    first_page: u64,
    /// How often the lock was taken for a request. Both are only written with the lock held: a locked
    /// addition by all CPUs would be a second thing that they want, and be measured too.
    visits: AtomicU64,
    refused: AtomicU64,
}

/// For the CPU that holds the lock.
fn add_one(word: &AtomicU64) {
    word.store(word.load(Relaxed) + 1, Relaxed);
}

/// The same for the CPU with this place.
pub struct Behind<'a, L: Lock<Real>>(pub &'a All<L>, pub usize);

impl<L: Lock<Real>> Common for Behind<'_, L> {
    fn take(&self, count: usize, mut keep: impl FnMut(usize)) {
        let Behind(all, place) = self;
        with(&all.access, &all.shared, *place, |buddy| {
            add_one(&all.visits);
            for _ in 0..count {
                let Ok(range) = buddy.alloc(1, 1) else {
                    break;
                };
                keep(range.first as usize);
            }
        });
    }

    fn give(&self, pages: impl Iterator<Item = usize>) {
        let Behind(all, place) = self;
        with(&all.access, &all.shared, *place, |buddy| {
            add_one(&all.visits);
            for page in pages {
                let range = PageRange {
                    first: page as u64,
                    count: 1,
                };
                // SAFETY: nobody here ever writes to a page.
                if unsafe { buddy.free(range) }.is_err() {
                    add_one(&all.refused);
                }
            }
        });
    }
}

impl<L: Lock<Real>> All<L> {
    pub fn new(map: &MemoryMap) -> Self {
        let (first_page, bytes) = map_of_pool(map);
        let pool = MemoryMap::from_bytes(&bytes, 24).expect("a map with two entries");
        // SAFETY: the pool is free memory in the direct map, and no other try uses it meanwhile.
        let buddy = unsafe { Buddy::start(&pool, memory::direct_map()) }.ok();
        All {
            access: Locked::NEW,
            shared: Shared(UnsafeCell::new(buddy)),
            first_page,
            visits: AtomicU64::new(0),
            refused: AtomicU64::new(0),
        }
    }

    /// Whether every page is back, and none was ever refused.
    pub fn is_whole(&self) -> bool {
        let free = with(&self.access, &self.shared, 0, |buddy| buddy.free_pages());
        free == Some(POOL as u64) && self.refused.load(Relaxed) == 0
    }
}

pub fn all(tries: &mut Tries, map: &MemoryMap) {
    with_room::<{ MOVED }>(tries, map, "one");
    with_room::<{ 2 * MOVED }>(tries, map, "two");
}

fn with_room<const ROOM: usize>(tries: &mut Tries, map: &MemoryMap, name: &str) {
    at_the_limit::<ROOM>(tries, map, name);
    for count in counts() {
        take_and_give::<ROOM>(tries, map, name, count);
        in_interrupts::<ROOM>(tries, map, name, count);
        if count > 1 {
            left_in_stocks::<ROOM>(tries, map, name, count);
        }
    }
}

/// One CPU whose stock has just run over takes two pages and gives two back, again and again.
fn at_the_limit<const ROOM: usize>(tries: &mut Tries, map: &MemoryMap, name: &str) {
    const TURNS: u64 = 1_000;

    let all = All::<Exchange<Real>>::new(map);
    let stock = Stock::<Real, ROOM, MOVED>::NEW;
    let visits = AtomicU64::new(0);
    run::on(&[0], "stock", LIMIT_US, &|place| {
        let common = Behind(&all, place);
        // SAFETY: only this CPU uses the stock, and no interrupt does.
        unsafe {
            let mut pages = [const { None }; 4 * MOVED];
            pages.fill_with(|| stock.take(&common));
            let mut pages = pages.into_iter().flatten();
            let full = all.visits.load(Relaxed);
            while all.visits.load(Relaxed) == full {
                stock.give(
                    &common,
                    pages.next().expect("more pages than there is room for"),
                );
            }
            let before = all.visits.load(Relaxed);
            for _ in 0..TURNS {
                let pages = [stock.take(&common), stock.take(&common)];
                for page in pages.into_iter().flatten() {
                    stock.give(&common, page);
                }
            }
            visits.store(all.visits.load(Relaxed) - before, Relaxed);
            pages.for_each(|page| stock.give(&common, page));
            stock.empty(&common);
        }
    });
    let visits = visits.into_inner();
    print!(
        "STOCK_LIMIT stacks={name} moved={MOVED} requests={} visits={visits}",
        4 * TURNS
    );
    // Two stacks are there for exactly this.
    tries.ends(all.is_whole() && (visits == 0) == (ROOM > MOVED));
}

/// Each CPU takes some pages, looks whether somebody else has one of them, and gives them back.
fn take_and_give<const ROOM: usize>(tries: &mut Tries, map: &MemoryMap, name: &str, count: usize) {
    const TURNS: usize = 2_000;
    /// 1 to so many pages in each turn.
    const HELD: usize = 32;

    let all = All::<Exchange<Real>>::new(map);
    let stocks: Stocks<ROOM> = [const { Apart(Stock::NEW) }; MOST];
    static HOLDERS: [AtomicU8; POOL] = [const { AtomicU8::new(0) }; POOL];
    HOLDERS.iter().for_each(|holder| holder.store(0, Relaxed));
    let [requests, twice, none] = [const { AtomicU64::new(0) }; 3];

    run::on(first(count), "stock", LIMIT_US, &|place| {
        let common = Behind(&all, place);
        let stock = &stocks[place].0;
        let holder = |page: usize| &HOLDERS[page - all.first_page as usize];
        let mut own_requests = 0;
        for turn in 0..TURNS {
            let mixed = ((turn * MOST + place) as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15) >> 32;
            let mut held = [None; HELD];
            let held = &mut held[..=mixed as usize % HELD];
            for entry in held.iter_mut() {
                // SAFETY: only this CPU uses the stock, and no interrupt does.
                *entry = unsafe { stock.take(&common) };
                match entry {
                    Some(page) => {
                        let others = holder(*page).fetch_add(1, AcqRel);
                        twice.fetch_add(u64::from(others > 0), Relaxed);
                    }
                    None => _ = none.fetch_add(1, Relaxed),
                }
            }
            own_requests += 2 * held.len() as u64;
            for page in held.iter().flatten() {
                holder(*page).fetch_sub(1, AcqRel);
                // SAFETY: as above.
                unsafe { stock.give(&common, *page) };
            }
        }
        requests.fetch_add(own_requests, Relaxed);
        // SAFETY: as above.
        unsafe { stock.empty(&common) };
    });

    let [requests, twice, none] = [requests, twice, none].map(AtomicU64::into_inner);
    print!(
        "STOCK stacks={name} cpus={count} requests={requests} visits={} twice={twice} \
         no_page={none}",
        all.visits.load(Relaxed)
    );
    tries.ends(all.is_whole() && twice == 0 && none == 0);
}

/// The timer of each CPU takes a page from the stock of the code that it cuts off, and gives it back.
/// Interrupts are off during each request of the code, from before it looks into the stock.
fn in_interrupts<const ROOM: usize>(tries: &mut Tries, map: &MemoryMap, name: &str, count: usize) {
    const FOR_US: u64 = 20_000;
    const TICK_US: u64 = 20;
    /// Pages that the code holds, so that stocks run empty and over.
    const HELD: usize = 24;

    let all = All::<Exchange<Real>>::new(map);
    let stocks: Stocks<ROOM> = [const { Apart(Stock::NEW) }; MOST];
    static HOLDERS: [AtomicU8; POOL] = [const { AtomicU8::new(0) }; POOL];
    HOLDERS.iter().for_each(|holder| holder.store(0, Relaxed));
    let [turns, ticks, wrong] = [const { AtomicU64::new(0) }; 3];

    run::on(first(count), "stock", LIMIT_US, &|place| {
        let common = Behind(&all, place);
        let stock = &stocks[place].0;
        // Both only with interrupts off. A page that there is not, or that somebody has, is wrong.
        let take = || {
            // SAFETY: only this CPU uses the stock, and it is not cut off meanwhile.
            let page = unsafe { stock.take(&common) };
            let others =
                page.map(|page| HOLDERS[page - all.first_page as usize].fetch_add(1, AcqRel));
            wrong.fetch_add(u64::from(others != Some(0)), Relaxed);
            page
        };
        let give = |page: usize| {
            HOLDERS[page - all.first_page as usize].fetch_sub(1, AcqRel);
            // SAFETY: as above.
            unsafe { stock.give(&common, page) };
        };
        // The interrupt takes a page and gives it back the next time. If it gave it back at once, the stock
        // would be as before, and the code that it cuts off would not notice. The page, plus 1.
        let kept = AtomicUsize::new(0);
        let tick = || {
            ticks.fetch_add(1, Relaxed);
            match kept.load(Relaxed) {
                0 => kept.store(take().map_or(0, |page| page + 1), Relaxed),
                page => {
                    give(page - 1);
                    kept.store(0, Relaxed);
                }
            }
        };
        run::with_ticks(TICK_US, &tick, || {
            let begin = cpu::now();
            while cpu::now() - begin < apic::from_us(FOR_US) {
                turns.fetch_add(1, Relaxed);
                let mut held = [None; HELD];
                for entry in &mut held {
                    cpu::interrupts_off();
                    *entry = take();
                    cpu::interrupts_on();
                }
                for page in held.into_iter().flatten() {
                    cpu::interrupts_off();
                    give(page);
                    cpu::interrupts_on();
                }
            }
        });
        if let Some(page) = kept.load(Relaxed).checked_sub(1) {
            give(page);
        }
        // SAFETY: only this CPU uses the stock, and the timer has stopped.
        unsafe { stock.empty(&common) };
    });

    let [turns, ticks, wrong] = [turns, ticks, wrong].map(AtomicU64::into_inner);
    print!(
        "STOCK_INTERRUPT stacks={name} cpus={count} taken={} ticks={ticks} wrong={wrong}",
        turns * HELD as u64
    );
    tries.ends(all.is_whole() && ticks > 0 && wrong == 0);
}

/// The first CPU takes pages until it gets none, while the stocks of all others are full.
fn left_in_stocks<const ROOM: usize>(tries: &mut Tries, map: &MemoryMap, name: &str, count: usize) {
    let all = All::<Exchange<Real>>::new(map);
    let stocks: Stocks<ROOM> = [const { Apart(Stock::NEW) }; MOST];
    let others = &first(count)[1..];
    run::on(others, "stock", LIMIT_US, &|place| {
        let place = place + 1;
        let (common, stock) = (Behind(&all, place), &stocks[place].0);
        // SAFETY: only this CPU uses the stock, and no interrupt does.
        unsafe {
            let pages: [_; ROOM] = core::array::from_fn(|_| stock.take(&common));
            for page in pages.into_iter().flatten() {
                stock.give(&common, page);
            }
        }
    });

    static TAKEN: [AtomicUsize; POOL] = [const { AtomicUsize::new(0) }; POOL];
    let taken = AtomicUsize::new(0);
    let take_all = |place| {
        let (common, stock) = (Behind(&all, place), &stocks[place].0);
        // SAFETY: only this CPU uses the stock, and no interrupt does.
        while let Some(page) = unsafe { stock.take(&common) } {
            TAKEN[taken.fetch_add(1, Relaxed)].store(page, Relaxed);
        }
    };
    run::on(&[0], "stock", LIMIT_US, &take_all);
    let got = taken.load(Relaxed);
    let in_stocks: usize = stocks[1..count].iter().map(|stock| stock.0.count()).sum();

    run::on(others, "stock", LIMIT_US, &|place| {
        let place = place + 1;
        // SAFETY: as above.
        unsafe { stocks[place].0.empty(&Behind(&all, place)) };
    });
    run::on(&[0], "stock", LIMIT_US, &take_all);
    let got_then = taken.load(Relaxed);
    let pages = TAKEN[..got_then].iter().map(|page| page.load(Relaxed));
    Behind(&all, 0).give(pages);

    print!(
        "STOCK_LEFT stacks={name} cpus={count} pages={POOL} got={got} in_other_stocks={in_stocks} \
         got_after_they_were_emptied={got_then}"
    );
    let expected = (count - 1) * ROOM;
    tries.ends(
        all.is_whole() && in_stocks == expected && got == POOL - expected && got_then == POOL,
    );
}
