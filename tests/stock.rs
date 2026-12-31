// SPDX-License-Identifier: GPL-2.0-or-later
//! How often the stock of one CPU goes to the common allocator, compared with the two stacks of
//! Bonwick and Adams (2001). One CPU, all orders of taking and giving up to a length.

use std::cell::RefCell;

use two_at_once::memory::Real;
use two_at_once::stock::{Common, Stock};

const LENGTH: usize = 16;

/// Has always more pages, and counts how often it is asked.
struct Visits(RefCell<usize>);

impl Common for Visits {
    fn take(&self, count: usize, keep: impl FnMut(usize)) {
        *self.0.borrow_mut() += 1;
        (0..count).for_each(keep);
    }

    fn give(&self, pages: impl Iterator<Item = usize>) {
        *self.0.borrow_mut() += 1;
        pages.for_each(drop);
    }
}

/// How many pages lie in the two stacks. The second one is always full or empty.
#[derive(Default)]
struct Two {
    first: usize,
    second: usize,
    visits: usize,
}

impl Two {
    fn request(&mut self, takes: bool, size: usize) {
        let (unfit, fit) = if takes { (0, size) } else { (size, 0) };
        if self.first == unfit {
            if self.second != fit {
                self.visits += 1;
                self.second = fit;
            }
            std::mem::swap(&mut self.first, &mut self.second);
        }
        self.first = if takes {
            self.first - 1
        } else {
            self.first + 1
        };
    }
}

/// For each order: the requests that went to the common allocator.
fn each_order<const ROOM: usize, const MOVED: usize>(mut check: impl FnMut(&[usize])) {
    for order in 0..1 << LENGTH {
        let stock = Stock::<Real, ROOM, MOVED>::NEW;
        let common = Visits(RefCell::new(0));
        let mut two = Two::default();
        let mut visits = Vec::new();
        for request in 0..LENGTH {
            let takes = order >> request & 1 == 0;
            let before = *common.0.borrow();
            // SAFETY: there is only this thread.
            unsafe {
                if takes {
                    assert!(stock.take(&common).is_some());
                } else {
                    stock.give(&common, 0);
                }
            }
            if *common.0.borrow() > before {
                visits.push(request);
            }
            if ROOM == 2 * MOVED {
                two.request(takes, MOVED);
                assert_eq!(visits.len(), two.visits, "visits, order {order:b}");
                assert_eq!(stock.count(), two.first + two.second, "order {order:b}");
            }
        }
        check(&visits);
    }
}

/// The most visits that an order needs, and the fewest requests from one visit to the next.
fn worst<const ROOM: usize, const MOVED: usize>() -> (usize, usize) {
    let (mut most, mut nearest) = (0, LENGTH);
    each_order::<ROOM, MOVED>(|visits| {
        most = most.max(visits.len());
        let apart = visits.windows(2).map(|pair| pair[1] - pair[0]);
        nearest = apart.fold(nearest, usize::min);
    });
    (most, nearest)
}

#[test]
fn twice_the_room_is_like_two_stacks() {
    assert_eq!(worst::<2, 1>(), (16, 1));
    assert_eq!(worst::<4, 2>(), (8, 2));
    assert_eq!(worst::<8, 4>(), (4, 4));
    assert_eq!(worst::<16, 8>(), (2, 8));
}

#[test]
fn moved_as_a_whole_every_second_request_can_be_a_visit() {
    assert_eq!(worst::<2, 2>(), (8, 2));
    assert_eq!(worst::<4, 4>(), (8, 2));
    assert_eq!(worst::<8, 8>(), (8, 2));
}
