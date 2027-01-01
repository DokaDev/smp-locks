// SPDX-License-Identifier: GPL-2.0-or-later
//! What is tried with the library.

use smp_locks::Lock;
use smp_locks::clh::Clh;
use smp_locks::exchange::Exchange;
use smp_locks::many_ring::ManyRing;
use smp_locks::mcs::Mcs;
use smp_locks::read_first::ReadFirst;
use smp_locks::ring::Ring;
use smp_locks::ticket::Ticket;

use crate::flows::{Case, Explored};
use crate::gives_up::{GivesUp, Impatient};
use crate::interrupts::{Interrupted, When};
use crate::locks::{Ask, Count, Counted};
use crate::narrow::Narrow;
use crate::orders::{BACK, Orders, Takes, Told};
use crate::stocks::{Extra, Off, Pages};
use crate::structures::{
    Act, Copies, CutOffInRing, ManyToOne, OneToOne, Pairs, ReadInInterrupt, Sums, SumsInInterrupt,
    SumsWithLess, Things, Until,
};
use crate::without::{How, Without};

pub struct Named {
    pub name: &'static str,
    pub make: fn() -> Box<dyn Case>,
    pub extent: Extent,
    /// If something has to go wrong: a part of the text that says what. On x86, by the language.
    pub wrong: [Option<&'static str>; 2],
}

impl Named {
    const fn wrong(self, text: &'static str) -> Self {
        self.wrong_each(text, text)
    }

    const fn wrong_each(self, on_x86: &'static str, by_language: &'static str) -> Self {
        Self {
            wrong: [Some(on_x86), Some(by_language)],
            ..self
        }
    }

    /// Whether this case is not tried with this memory. Here each is tried with both. Others who use this
    /// explorer have cases with too many states by the rules of the language.
    pub fn leaves_out(&self, _memory: &str) -> bool {
        false
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Extent {
    All,
    /// All orders of steps too, but that takes longer than seconds.
    Long,
    /// Too many for all: so many orders by chance.
    Chance(usize),
}

/// A part of the library with its cases.
pub struct Part {
    pub name: &'static str,
    /// Where the orders stand that are made weaker with these cases. Empty if other parts do that.
    pub source: &'static str,
    pub cases: Vec<Named>,
}

const fn named(name: &'static str, extent: Extent, make: fn() -> Box<dyn Case>) -> Named {
    Named {
        name,
        make,
        extent,
        wrong: [None; 2],
    }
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
    ($name:literal, $source:literal, $lock:ty) => {{
        let mut cases = counts!($lock);
        cases.extend(asks!($lock));
        Part {
            name: $name,
            source: $source,
            cases,
        }
    }};
}

pub fn parts() -> Vec<Part> {
    vec![
        Part {
            name: "without-lock",
            source: "",
            cases: vec![case("add at once", || without(How::AddAtOnce))],
        },
        lock!("exchange", "src/exchange.rs", Exchange<Explored>),
        lock!("read-first", "src/read_first.rs", ReadFirst<Explored>),
        lock!("growing", "src/read_first.rs", ReadFirst<Explored, 4>),
        {
            let mut ticket = lock!("ticket", "src/ticket.rs", Ticket<Explored>);
            let count = case("count", || Box::new(Counted::new()));
            ticket.cases.push(count);
            ticket
        },
        Part {
            name: "gives-up",
            source: "",
            cases: vec![
                case("exchange", || {
                    Box::new(GivesUp::<Exchange<Impatient>>::new())
                }),
                case("read first", || {
                    Box::new(GivesUp::<ReadFirst<Impatient>>::new())
                }),
                case("growing", || {
                    Box::new(GivesUp::<ReadFirst<Impatient, 4>>::new())
                }),
                case("ticket", || Box::new(GivesUp::<Ticket<Impatient>>::new())).wrong(STUCK),
                case("mcs", || Box::new(GivesUp::<Mcs<Impatient>>::new())).wrong(STUCK),
                case("clh", || Box::new(GivesUp::<Clh<Impatient>>::new())).wrong(STUCK),
            ],
        },
        lock!("mcs", "src/mcs.rs", Mcs<Explored>),
        Part {
            name: "clh",
            source: "src/clh.rs",
            cases: counts!(Clh<Explored>),
        },
        Part {
            name: "ticket-runs-over",
            source: "",
            cases: vec![
                case("64 bits 2x3", || {
                    Box::new(Count::<_, 2, 3>::with(at_the_end::<Ticket<_>, 2>(
                        usize::MAX,
                    )))
                }),
                case("64 bits 3x2", || {
                    Box::new(Count::<_, 3, 2>::with(at_the_end::<Ticket<_>, 2>(
                        usize::MAX,
                    )))
                }),
            ],
        },
        Part {
            name: "counter",
            source: "src/counter.rs",
            cases: vec![
                case("sums", || Box::new(Sums::new())),
                case("in interrupt", || Box::new(SumsInInterrupt::new(true))),
            ],
        },
        Part {
            name: "ring",
            source: "src/ring.rs",
            cases: vec![
                case("1 slot, 3", || Box::new(OneToOne::<1, 3>::new())),
                case("2 slots, 4", || Box::new(OneToOne::<2, 4>::new())),
                case("2 slots, 3, runs over", || {
                    Box::new(OneToOne::<2, 3>::with(at_the_end::<Ring<_, 2>, 4>(
                        usize::MAX,
                    )))
                }),
                case("4 slots, 6", || Box::new(OneToOne::<4, 6>::new())),
            ],
        },
        Part {
            name: "many-ring",
            source: "src/many_ring.rs",
            cases: vec![
                case("2 CPUs, 2 slots, 3", || {
                    Box::new(ManyToOne::<2, 2, 3>::new())
                }),
                case("2 CPUs, 2 slots, 3, runs over", || {
                    // Free for the last round before the numbers run over.
                    let ring = at_the_end::<ManyRing<_, 2>, 6>(usize::MAX - 1);
                    Box::new(ManyToOne::<2, 2, 3>::with(ring))
                }),
                case("3 CPUs, 2 slots, 1", || {
                    Box::new(ManyToOne::<3, 2, 1>::new())
                }),
                case("3 CPUs, 2 slots, 2", || {
                    Box::new(ManyToOne::<3, 2, 2>::new())
                }),
                long("4 CPUs, 2 slots, 1", || {
                    Box::new(ManyToOne::<4, 2, 1>::new())
                }),
            ],
        },
        Part {
            name: "free-list",
            source: "src/free_list.rs",
            cases: vec![
                case("back again", || Things::<3, 32>::new(BACK_AGAIN).filled()),
                case("back again, 2 bits", || {
                    Things::<3, 2>::new(BACK_AGAIN).filled()
                }),
                case("take and put", || {
                    Things::<3, 32>::new(TAKE_AND_PUT).filled()
                }),
                case("three", || Things::<3, 32>::new(THREE_TAKE).filled()),
            ],
        },
        Part {
            name: "numbered",
            source: "src/numbered.rs",
            cases: vec![
                case("2 CPUs, 2 writes, 2 reads", || {
                    Box::new(Pairs::<2, 2, 2>::new())
                }),
                case("3 CPUs, 1 write, 1 read", || {
                    Box::new(Pairs::<3, 1, 1>::new())
                }),
                long("3 CPUs, 2 writes, 1 read", || {
                    Box::new(Pairs::<3, 2, 1>::new())
                }),
            ],
        },
        Part {
            name: "replaced",
            source: "src/replaced.rs",
            cases: vec![
                case("inside, 2 CPUs", || Copies::<2, 2, 2>::new(Until::Outside)),
                case("hold nothing, 2 CPUs", || {
                    Copies::<2, 2, 3>::new(Until::HoldNothing)
                }),
                case("marks, 2 CPUs", || Copies::<2, 2, 2>::new(Until::NotMarked)),
                case("inside, 3 CPUs", || Copies::<3, 2, 1>::new(Until::Outside)),
                case("marks, 3 CPUs", || Copies::<3, 2, 1>::new(Until::NotMarked)),
                case("hold nothing, 3 CPUs", || {
                    Copies::<3, 2, 2>::new(Until::HoldNothing)
                }),
            ],
        },
        Part {
            name: "interrupt",
            source: "",
            cases: vec![
                case("off", || interrupted::<Ticket<Explored>, 2>(When::Off)),
                case("off exchange", || {
                    interrupted::<Exchange<Explored>, 2>(When::Off)
                }),
                case("off mcs", || interrupted::<Mcs<Explored>, 2>(When::Off)),
                case("off clh", || interrupted::<Clh<Explored>, 2>(When::Off)),
            ],
        },
        Part {
            name: "order",
            source: "src/order.rs",
            cases: vec![
                case("same", || {
                    Box::new(Orders::<2>::new(SAME, true, Told::Never))
                }),
                case("two", || {
                    Box::new(Orders::<2>::new(TWO, true, Told::Always))
                }),
                case("three", || {
                    Box::new(Orders::<3>::new(THREE, true, Told::Always))
                }),
                case("given back between", || {
                    Box::new(Orders::<2>::new(BETWEEN, true, Told::Always))
                }),
                case("interrupt between", || {
                    Box::new(Orders::<2>::new(BETWEEN_BY_INTERRUPT, true, Told::Always))
                }),
                case("two steps at once", || {
                    Box::new(Orders::<2>::new(AT_ONCE, true, Told::Always))
                }),
                case("one kind twice", || {
                    Box::new(Orders::<1>::new(TWICE, true, Told::Always))
                }),
                case("interrupt", || {
                    Box::new(Orders::<1>::new(IN_INTERRUPT, true, Told::WithInterrupt))
                }),
                case("interrupt off", || {
                    Box::new(Orders::<1>::new(OFF, true, Told::Never))
                }),
                case("interrupt by way", || {
                    Box::new(Orders::<2>::new(BY_WAY, true, Told::WithInterrupt))
                }),
                case("interrupt by way, off", || {
                    Box::new(Orders::<2>::new(BY_WAY_OFF, true, Told::Never))
                }),
            ],
        },
        Part {
            name: "stock",
            source: "src/stock.rs",
            cases: vec![
                case("1 of 1", || {
                    Pages::<3, 1, 1>::new(TAKE_TWO_AND_PUT, Extra::Nothing)
                }),
                case("1 of 2", || {
                    Pages::<4, 2, 1>::new(TAKE_TWO_AND_PUT, Extra::Nothing)
                }),
                case("2 of 2", || {
                    Pages::<5, 2, 2>::new(TAKE_TWO_AND_PUT, Extra::Nothing)
                }),
                case("1 of 2, enough", || {
                    Pages::<5, 2, 1>::new(TAKE_TWO_AND_PUT, Extra::Enough)
                }),
                case("1 of 2, gives back", || {
                    Pages::<5, 2, 1>::new(MORE_THAN_ROOM, Extra::Nothing)
                }),
                case("2 of 2, gives back", || {
                    Pages::<6, 2, 2>::new(MORE_THAN_ROOM, Extra::Nothing)
                }),
                case("3 CPUs", || {
                    Pages::<4, 2, 1>::new(THREE_TAKE, Extra::Nothing)
                }),
                case("interrupts off", || {
                    Pages::<4, 2, 1>::new(TAKE_AND_PUT, Extra::Interrupt(Off::AllTheTime))
                }),
            ],
        },
        Part {
            name: "wrong",
            source: "",
            cases: mistakes(),
        },
    ]
}

/// Something that consists of `WORDS` words, all with this value.
fn at_the_end<T, const WORDS: usize>(value: usize) -> T {
    const { assert!(size_of::<T>() == size_of::<[usize; WORDS]>()) };
    // SAFETY: the words of the explorer are one ordinary word each.
    unsafe { std::mem::transmute_copy(&[value; WORDS]) }
}

const fn takes(kinds: &'static [usize]) -> Takes {
    Takes {
        kinds,
        interrupts_on: false,
    }
}

const fn takes_on(kinds: &'static [usize]) -> Takes {
    Takes {
        kinds,
        interrupts_on: true,
    }
}

static SAME: &[Takes] = &[takes(&[1, 2]), takes(&[1, 2])];
static TWO: &[Takes] = &[takes(&[1, 2]), takes(&[2, 1])];
static THREE: &[Takes] = &[takes(&[1, 2]), takes(&[2, 3]), takes(&[3, 1])];
/// The circle is that of 1 and 3.
static BETWEEN: &[Takes] = &[takes(&[1, 2, BACK, 3]), takes(&[3, 1])];
/// The circle is that of 1 and 2, whether the interrupt comes or not.
static BETWEEN_BY_INTERRUPT: &[Takes] = &[takes_on(&[1, 2]), takes(&[2, 1]), takes(&[3])];
/// While CPU 1 adds that 2 comes after 1, CPU 0 adds that an interrupt can come after 1.
static AT_ONCE: &[Takes] = &[takes_on(&[1]), takes(&[1, 2, BACK, BACK, 2, 1])];
static TWICE: &[Takes] = &[takes(&[1, 1])];
static IN_INTERRUPT: &[Takes] = &[takes_on(&[1]), takes(&[1])];
static OFF: &[Takes] = &[takes(&[1]), takes(&[1])];
/// The interrupt wants 1. CPU 1 may have that and wait for 2, which the code holds that was cut off.
static BY_WAY: &[Takes] = &[takes_on(&[2]), takes(&[1, 2]), takes(&[1])];
static BY_WAY_OFF: &[Takes] = &[takes(&[2]), takes(&[1, 2]), takes(&[1])];

/// CPUs x rounds with a ticket lock whose words have so few bits that the numbers run over, and never
/// more CPUs than numbers.
pub fn narrow() -> Vec<Named> {
    vec![
        case("1 bit 2x3", || {
            Box::new(Count::<Ticket<Narrow<1>>, 2, 3, _>::new())
        }),
        case("2 bits 3x3", || {
            Box::new(Count::<Ticket<Narrow<2>>, 3, 3, _>::new())
        }),
        case("2 bits 4x2", || {
            Box::new(Count::<Ticket<Narrow<2>>, 4, 2, _>::new())
        }),
    ]
}

fn interrupted<L: Lock<Explored> + 'static, const CPUS: usize>(when: When) -> Box<dyn Case> {
    Box::new(Interrupted::<L, CPUS>::new(when))
}

fn without(how: How) -> Box<dyn Case> {
    Box::new(Without::new(how))
}

/// What somebody could do wrong who has no agreement, or does not keep it.
fn mistakes() -> Vec<Named> {
    vec![
        case("add", || without(How::Add)).wrong("additions"),
        case("add plain", || without(How::AddPlain)).wrong(NOT_ORDERED),
        case("two words", || without(How::TwoWords)).wrong("one old and one new"),
        case("ends with lock", || without(How::EndsWithLock)).wrong(STUCK),
        case("ends with lock, no pause", || {
            without(How::EndsWithLockNoPause)
        })
        .wrong("no end"),
        case("ticket 1 bit 3x1", || {
            Box::new(Count::<Ticket<Narrow<1>>, 3, 1, _>::new())
        })
        .wrong(NOT_ORDERED),
        case("ticket 1 bit ask", || {
            Box::new(Ask::<Ticket<Narrow<1>>, 2, 2, _>::new())
        })
        .wrong(NOT_ORDERED),
        case("interrupt on", || {
            interrupted::<Ticket<Explored>, 1>(When::On)
        })
        .wrong(STUCK),
        case("interrupt off too late", || {
            interrupted::<Ticket<Explored>, 1>(When::OffTooLate)
        })
        .wrong(STUCK),
        case("interrupt on too early", || {
            interrupted::<Ticket<Explored>, 1>(When::OnTooEarly)
        })
        .wrong(STUCK),
        case("two orders", || {
            Box::new(Orders::<2>::new(TWO, false, Told::Always))
        })
        .wrong(STUCK),
        case("three orders", || {
            Box::new(Orders::<3>::new(THREE, false, Told::Always))
        })
        .wrong(STUCK),
        case("interrupt by way", || {
            Box::new(Orders::<2>::new(BY_WAY, false, Told::Always))
        })
        .wrong(STUCK),
        case("sum with less", || Box::new(SumsWithLess::new())).wrong("a sum that never was"),
        case("sum in interrupt", || Box::new(SumsInInterrupt::new(false))).wrong("additions"),
        case("numbered, read in interrupt", || {
            Box::new(ReadInInterrupt::new())
        })
        .wrong(STUCK),
        case("cut off in ring", || Box::new(CutOffInRing::new())).wrong("found empty"),
        // A thing is handed out twice, or its next owner does not see what the last one has done.
        case("list without count", || {
            Things::<3, 0>::new(BACK_AGAIN).filled()
        })
        .wrong_each("every thing once", NOT_ORDERED),
        case("list with 1 bit", || {
            Things::<4, 1>::new(BACK_AGAIN_FOUR).filled()
        })
        .wrong_each("every thing once", NOT_ORDERED),
        case("stock, interrupts on", || {
            Pages::<4, 2, 1>::new(TAKE_AND_PUT, Extra::Interrupt(Off::Never))
        })
        .wrong(STUCK),
        case("stock, interrupts off with the lock", || {
            Pages::<4, 2, 1>::new(TAKE_AND_PUT, Extra::Interrupt(Off::WithTheLock))
        })
        .wrong(NOT_ORDERED),
        case("stock, none left", || {
            Pages::<4, 3, 3>::new(THREE_TAKE, Extra::NoneLeft)
        })
        .wrong("none for this CPU, and in the stocks"),
    ]
}

const STUCK: &str = "nobody can go on";
const NOT_ORDERED: &str = "nothing orders that";

use Act::{Put, Take};

/// The list is 1, 2 (, 3). While CPU 0 takes, CPU 1 takes all and puts the first one back.
static BACK_AGAIN: &[&[Act]] = &[&[Take, Take], &[Take, Take, Put]];
static BACK_AGAIN_FOUR: &[&[Act]] = &[&[Take, Take], &[Take, Take, Take, Put]];
static TAKE_AND_PUT: &[&[Act]] = &[&[Take, Put, Take, Put], &[Take, Put, Take, Put]];
static TAKE_TWO_AND_PUT: &[&[Act]] = &[&[Take, Take, Put, Put], &[Take, Take, Put, Put]];
static MORE_THAN_ROOM: &[&[Act]] = &[&[Take, Take, Take, Put, Put, Put], &[Take, Put]];
static THREE_TAKE: &[&[Act]] = &[&[Take, Put], &[Take, Put], &[Take, Put]];
