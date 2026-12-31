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
use two_at_once::memory::Real;
use two_at_once::numbered::Numbered;
use two_at_once::replaced::{Inside, Marks};
use two_at_once::ring::Ring;

use super::{Apart, LIMIT_US, Tries, counts, first};
use crate::cpu::{self, MOST};
use crate::{apic, run, wake};

pub fn all(tries: &mut Tries) {
    let one_line = Apart(Counter::<Real, MOST>::NEW);
    let own_lines = [const { Apart(Counter::<Real, 1>::NEW) }; MOST];
    counter(tries, "one_line", &one_line.0, |parts, cpu| (parts, cpu));
    counter_in_own_lines(tries, &own_lines);
    counter_and_interrupts(tries);
    if wake::there() > 1 {
        ring::<1>(tries);
        ring::<64>(tries);
        many_ring::<2>(tries);
        many_ring::<64>(tries);
    }
    free_list::<32>(tries);
    free_list::<0>(tries);
    numbered(tries);
    replaced(tries);
}
