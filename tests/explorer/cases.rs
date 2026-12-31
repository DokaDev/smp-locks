// SPDX-License-Identifier: GPL-2.0-or-later
//! What is tried with the library.

use two_at_once::Lock;
use two_at_once::clh::Clh;
use two_at_once::exchange::Exchange;
use two_at_once::mcs::Mcs;
use two_at_once::read_first::ReadFirst;
use two_at_once::ticket::Ticket;

use crate::flows::{Case, Explored};
use crate::interrupts::{Interrupted, When};
use crate::locks::{Ask, Count};

pub struct Named {
    pub name: &'static str,
    pub make: fn() -> Box<dyn Case>,
    pub extent: Extent,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Extent {
    All,
    /// All orders of steps too, but that takes longer than seconds.
    Long,
    /// Too many for all: so many orders by chance.
    Chance(usize),
}

/// A part of the library, with all cases that nothing may go wrong in.
pub struct Part {
    pub name: &'static str,
    pub cases: Vec<Named>,
}

const fn named(name: &'static str, extent: Extent, make: fn() -> Box<dyn Case>) -> Named {
    Named { name, make, extent }
}

const fn case(name: &'static str, make: fn() -> Box<dyn Case>) -> Named {
    named(name, Extent::All, make)
}

const fn long(name: &'static str, make: fn() -> Box<dyn Case>) -> Named {
    named(name, Extent::Long, make)
}

/// CPUs x rounds.
macro_rules! counts {
    ($lock:ty) => {
        vec![
            case("2x1", || Box::new(Count::<$lock, 2, 1>::new())),
            case("2x2", || Box::new(Count::<$lock, 2, 2>::new())),
            case("3x1", || Box::new(Count::<$lock, 3, 1>::new())),
            case("3x2", || Box::new(Count::<$lock, 3, 2>::new())),
            case("4x1", || Box::new(Count::<$lock, 4, 1>::new())),
            long("3x3", || Box::new(Count::<$lock, 3, 3>::new())),
            long("4x2", || Box::new(Count::<$lock, 4, 2>::new())),
            named("6x4", Extent::Chance(20_000), || {
                Box::new(Count::<$lock, 6, 4>::new())
            }),
        ]
    };
}

macro_rules! asks {
    ($lock:ty) => {
        [
            case("ask 2x1", || Box::new(Ask::<$lock, 2, 1>::new())),
            case("ask 2x2", || Box::new(Ask::<$lock, 2, 2>::new())),
            case("ask 3x1", || Box::new(Ask::<$lock, 3, 1>::new())),
            long("ask 3x2", || Box::new(Ask::<$lock, 3, 2>::new())),
        ]
    };
}

macro_rules! lock {
    ($name:literal, $lock:ty) => {{
        let mut cases = counts!($lock);
        cases.extend(asks!($lock));
        Part { name: $name, cases }
    }};
}

pub fn parts() -> Vec<Part> {
    vec![
        lock!("exchange", Exchange<Explored>),
        lock!("read-first", ReadFirst<Explored>),
        lock!("growing", ReadFirst<Explored, 4>),
        lock!("ticket", Ticket<Explored>),
        lock!("mcs", Mcs<Explored>),
        Part {
            name: "clh",
            cases: counts!(Clh<Explored>),
        },
        Part {
            name: "interrupt",
            cases: vec![
                case("off", || interrupted::<Ticket<Explored>, 2>(When::Off)),
                case("off exchange", || {
                    interrupted::<Exchange<Explored>, 2>(When::Off)
                }),
                case("off mcs", || interrupted::<Mcs<Explored>, 2>(When::Off)),
                case("off clh", || interrupted::<Clh<Explored>, 2>(When::Off)),
            ],
        },
    ]
}

fn interrupted<L: Lock<Explored> + 'static, const CPUS: usize>(when: When) -> Box<dyn Case> {
    Box::new(Interrupted::<L, CPUS>::new(when))
}

/// Mistakes that somebody could make who uses the library, with a part of what has to come out.
pub fn wrong() -> Vec<(Named, &'static str)> {
    const STUCK: &str = "nobody can go on";
    vec![
        (
            case("interrupt on", || {
                interrupted::<Ticket<Explored>, 1>(When::On)
            }),
            STUCK,
        ),
        (
            case("interrupt off too late", || {
                interrupted::<Ticket<Explored>, 1>(When::OffTooLate)
            }),
            STUCK,
        ),
        (
            case("interrupt on too early", || {
                interrupted::<Ticket<Explored>, 1>(When::OnTooEarly)
            }),
            STUCK,
        ),
    ]
}
