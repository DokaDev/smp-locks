// SPDX-License-Identifier: GPL-2.0-or-later
//! The page allocator of which-page-next: each request behind the one lock, or from a stock for each CPU
//! in front of it.

use two_at_once::Lock;
use two_at_once::exchange::Exchange;
use two_at_once::memory::Real;
use two_at_once::stock::{Common, Stock};
use which_page_next::memory_map::MemoryMap;

use super::{FOR_US, LIMIT_US, Rows, numbers, rate};
use crate::cpu::MOST;
use crate::run;
use crate::tries::stock::{All, Behind, MOVED};
use crate::tries::{Apart, first, for_every_lock};

/// Pages that a CPU takes, one after the other, before it gives them back.
const HELD: [usize; 2] = [1, 24];

pub fn all(rows: &mut Rows, map: &MemoryMap) {
    for count in numbers() {
        for held in HELD {
            rows.for_each_lock(|rows| for_every_lock!(one_lock(rows, map, *count, held)));
            stock::<{ MOVED }>(rows, map, *count, held, "one");
            stock::<{ 2 * MOVED }>(rows, map, *count, held, "two");
        }
    }
}

fn one_lock<L: Lock<Real>>(
    rows: &mut Rows,
    map: &MemoryMap,
    count: usize,
    held: usize,
    name: &'static str,
) {
    if name != rows.lock {
        return;
    }
    let all = All::<L>::new(map);
    let rate = rate(count, FOR_US, |place| {
        let common = Behind(&all, place);
        let mut pages = [None; HELD[1]];
        for page in &mut pages[..held] {
            common.take(1, |taken| *page = Some(taken));
        }
        for page in pages.into_iter().flatten() {
            common.give([page].into_iter());
        }
        true
    });
    rate.print(
        rows,
        format_args!("PAGES by=lock lock={name} cpus={count} held={held}"),
        0..count,
        held as u64,
    );
    rows.check(all.is_whole());
}

fn stock<const ROOM: usize>(
    rows: &mut Rows,
    map: &MemoryMap,
    count: usize,
    held: usize,
    name: &str,
) {
    let all = All::<Exchange<Real>>::new(map);
    let stocks = [const { Apart(Stock::<Real, ROOM, MOVED>::NEW) }; MOST];
    let rate = rate(count, FOR_US, |place| {
        let common = Behind(&all, place);
        let stock = &stocks[place].0;
        let mut pages = [None; HELD[1]];
        // SAFETY: only this CPU uses the stock, and no interrupt does.
        unsafe {
            for page in &mut pages[..held] {
                *page = stock.take(&common);
            }
            for page in pages.into_iter().flatten() {
                stock.give(&common, page);
            }
        }
        true
    });
    run::on(first(count), "stock", LIMIT_US, &|place| {
        // SAFETY: as above.
        unsafe { stocks[place].0.empty(&Behind(&all, place)) };
    });
    rate.print(
        rows,
        format_args!("PAGES by=stock stacks={name} cpus={count} held={held}"),
        0..count,
        held as u64,
    );
    rows.check(all.is_whole());
}
