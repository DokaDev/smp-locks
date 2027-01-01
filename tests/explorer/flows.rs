// SPDX-License-Identifier: GPL-2.0-or-later
//! The CPUs of a case, and what they do on their way: each one runs ordinary code on a stack of its
//! own and comes here before each operation on the memory.
//!
//! A flow is a CPU, or an interrupt on one. Outside of all flows, in the end of a case for example or
//! while it is made, the words are ordinary memory. What they hold when the case is made is what they
//! hold before the first step.

use std::any::Any;
use std::cell::{Cell, RefCell};
use std::panic::{self, AssertUnwindSafe, Location};
use std::process;
use std::sync::Once;
use std::sync::atomic::AtomicUsize;
use std::sync::atomic::Ordering::{self, Relaxed};

use smp_locks::memory::{Memory, Plain, Word};

use crate::hash::Hasher;
use crate::stacks::{Image, Stack, switch};

/// Something to try. The words that the CPUs share lie in it, not behind a pointer.
pub trait Case {
    fn cpus(&self) -> usize;

    /// What the CPU `me` does. Whatever it needs to know for itself has to be on its stack.
    fn cpu(&self, me: usize);

    /// The CPUs that are interrupted, each one once and at any step or not at all.
    fn interrupted(&self) -> &[usize] {
        &[]
    }

    fn interrupt(&self, _me: usize) {}

    /// After all have ended, with what they have said, one after the other. Panics if something is
    /// wrong. What is in `said` afterwards is the result.
    fn end(&self, _said: &mut Vec<usize>) {}
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum What {
    Load,
    Store(usize),
    Swap(usize),
    /// Old and new value.
    CompareExchange(usize, usize),
    /// Only the bits of the second one are kept.
    Add(usize, usize),
    Fence,
    Read,
    Write(usize),
    Pause,
    Say(usize),
    /// Whether they are on from now on.
    Interrupts(bool),
    /// The start of an interrupt.
    Begin,
    End,
    Panicked,
}

#[derive(Clone, Copy)]
pub struct Op {
    pub what: What,
    /// Number of the word, or of the plain word.
    pub word: usize,
    pub order: Ordering,
    /// Of a compare and exchange that finds another value.
    pub failure: Ordering,
    pub site: &'static Location<'static>,
}

impl Op {
    #[track_caller]
    const fn new(what: What) -> Self {
        Self {
            what,
            word: 0,
            order: Relaxed,
            failure: Relaxed,
            site: Location::caller(),
        }
    }

    pub fn hash(&self, hasher: &mut Hasher) {
        let (kind, a, b) = match self.what {
            What::Load => (0, 0, 0),
            What::Store(value) => (1, value, 0),
            What::Swap(value) => (2, value, 0),
            What::CompareExchange(old, new) => (3, old, new),
            What::Add(value, kept) => (4, value, kept),
            What::Fence => (5, 0, 0),
            What::Read => (6, 0, 0),
            What::Write(value) => (7, value, 0),
            What::Pause => (8, 0, 0),
            What::Say(value) => (9, value, 0),
            What::Interrupts(on) => (10, usize::from(on), 0),
            What::Begin => (11, 0, 0),
            What::End => (12, 0, 0),
            What::Panicked => (13, 0, 0),
        };
        let orders = (self.order as u64) << 8 | self.failure as u64;
        let site = u64::from(self.site.line()) << 16 | u64::from(self.site.column());
        hasher.words(&[
            kind | (self.word as u64) << 8 | orders << 16 | site << 32,
            a as u64,
            b as u64,
        ]);
    }
}

/// A word outside of all flows, and its value before the first step.
struct Home {
    address: *const AtomicUsize,
    first: usize,
}

struct Host {
    case: Cell<Option<*const dyn Case>>,
    /// The flow that runs now.
    flow: Cell<Option<usize>>,
    host_stack: Cell<usize>,
    flow_stack: Cell<usize>,
    asked: Cell<Op>,
    answer: Cell<usize>,
    /// For every 8 bytes of the case: which word is there, or `UNKNOWN`.
    numbers: RefCell<Vec<u8>>,
    words: RefCell<Vec<Home>>,
    plains: RefCell<Vec<Home>>,
    /// The code of the case runs, not that of the search.
    in_case: Cell<bool>,
    panic: RefCell<String>,
}

const UNKNOWN: u8 = u8::MAX;
const PLAIN: u8 = 0x80;

thread_local! {
    static HOST: Host = const {
        Host {
            case: Cell::new(None),
            flow: Cell::new(None),
            host_stack: Cell::new(0),
            flow_stack: Cell::new(0),
            asked: Cell::new(Op::new(What::End)),
            answer: Cell::new(0),
            numbers: RefCell::new(Vec::new()),
            words: RefCell::new(Vec::new()),
            plains: RefCell::new(Vec::new()),
            in_case: Cell::new(false),
            panic: RefCell::new(String::new()),
        }
    };
}

impl Host {
    /// Numbers are given in the order of the first use.
    fn number(&self, address: *const AtomicUsize, plain: bool) -> usize {
        let case = self.case.get().expect("no case is running");
        let offset = (address as usize).wrapping_sub(case.cast::<u8>() as usize) / 8;
        let mut numbers = self.numbers.borrow_mut();
        let number = numbers
            .get_mut(offset)
            .expect("a word lies outside of the case");
        if *number == UNKNOWN {
            let homes = if plain { &self.plains } else { &self.words };
            let mut homes = homes.borrow_mut();
            // SAFETY: the word lies in the case, which outlives the search.
            let first = unsafe { (*address).load(Relaxed) };
            *number = homes.len() as u8 | if plain { PLAIN } else { 0 };
            homes.push(Home { address, first });
        }
        usize::from(*number & !PLAIN)
    }
}

/// How a value is written for a reader: many are addresses of words.
pub fn name_of(value: usize) -> String {
    HOST.with(|host| {
        let of = |homes: &RefCell<Vec<Home>>| {
            let homes = homes.borrow();
            homes.iter().position(|home| home.address as usize == value)
        };
        match (of(&host.words), of(&host.plains)) {
            (Some(word), _) => format!("[word {word}]"),
            (None, Some(plain)) => format!("[plain word {plain}]"),
            _ => value.to_string(),
        }
    })
}

/// Stops this flow until the search lets it go on with this operation.
fn ask(host: &Host, op: Op) -> usize {
    host.asked.set(op);
    // SAFETY: the search has left its stack pointer there before it switched to this flow.
    unsafe { switch(host.flow_stack.as_ptr(), host.host_stack.get()) };
    host.answer.get()
}

/// For what is nothing outside of all flows.
fn ask_if_inside(op: Op) {
    HOST.with(|host| {
        if host.flow.get().is_some() {
            ask(host, op);
        }
    });
}

/// `None` outside of all flows.
fn ask_about(address: &AtomicUsize, plain: bool, op: Op) -> Option<usize> {
    HOST.with(|host| {
        host.case.get()?;
        let word = host.number(address, plain);
        host.flow.get()?;
        Some(ask(host, Op { word, ..op }))
    })
}

extern "C" fn entry() -> ! {
    HOST.with(|host| {
        // SAFETY: the case outlives the search.
        let case = unsafe { &*host.case.get().expect("a case is running") };
        let flow = host.flow.get().expect("a flow is running");
        let result: Result<(), Box<dyn Any + Send>> =
            panic::catch_unwind(AssertUnwindSafe(|| match flow.checked_sub(case.cpus()) {
                None => case.cpu(flow),
                Some(interrupt) => {
                    ask(host, Op::new(What::Begin));
                    case.interrupt(case.interrupted()[interrupt]);
                }
            }));
        let last = if result.is_ok() {
            What::End
        } else {
            What::Panicked
        };
        drop(result);
        ask(host, Op::new(last));
    });
    process::abort();
}

/// The flow that runs now.
pub fn current() -> Option<usize> {
    HOST.with(|host| host.flow.get())
}

/// Adds to what this flow has said, which is a part of the result.
#[track_caller]
pub fn say(value: usize) {
    ask_if_inside(Op::new(What::Say(value)));
}

/// Interrupts on this CPU, off or on.
#[track_caller]
pub fn interrupts(on: bool) {
    ask_if_inside(Op::new(What::Interrupts(on)));
}

/// A state of a flow and the operation that it is about to do.
pub struct Stop {
    pub image: Image,
    pub op: Op,
    pub hash: u128,
}

/// The stacks for one case. While it exists, this thread of the operating system runs no other.
pub struct Flows<'a> {
    case: &'a dyn Case,
    stacks: Vec<Stack>,
}

impl<'a> Flows<'a> {
    pub fn new(case: &'a dyn Case) -> Self {
        static HOOK: Once = Once::new();
        HOOK.call_once(|| {
            let default = panic::take_hook();
            panic::set_hook(Box::new(move |info| {
                HOST.with(|host| match host.in_case.get() {
                    true => {
                        let text = info.payload_as_str().unwrap_or("panic");
                        let at = info.location().map_or(String::new(), Location::to_string);
                        let text = text.replace('\n', ",");
                        *host.panic.borrow_mut() = format!("{text}, at {at}");
                    }
                    false => default(info),
                });
            }));
        });
        HOST.with(|host| {
            assert!(host.case.get().is_none());
            // SAFETY: only the lifetime changes, and `drop` takes the pointer away again.
            let forever = unsafe {
                std::mem::transmute::<*const (dyn Case + 'a), *const (dyn Case + 'static)>(case)
            };
            host.case.set(Some(forever));
            *host.numbers.borrow_mut() = vec![UNKNOWN; size_of_val(case).div_ceil(8)];
        });
        let count = case.cpus() + case.interrupted().len();
        Self {
            case,
            stacks: (0..count).map(|_| Stack::new()).collect(),
        }
    }

    pub fn count(&self) -> usize {
        self.stacks.len()
    }

    /// The CPU that a flow runs on.
    pub fn cpu(&self, flow: usize) -> usize {
        match flow.checked_sub(self.case.cpus()) {
            None => flow,
            Some(interrupt) => self.case.interrupted()[interrupt],
        }
    }

    pub fn start(&self, flow: usize) -> Stop {
        self.resume(flow, &self.stacks[flow].first(entry), 0)
    }

    /// The flow goes on from this state until its next operation.
    pub fn resume(&self, flow: usize, from: &Image, answer: usize) -> Stop {
        let stack = &self.stacks[flow];
        stack.restore(from);
        HOST.with(|host| {
            host.answer.set(answer);
            host.flow.set(Some(flow));
            host.in_case.set(true);
            // SAFETY: the stack is as it was when the flow left this stack pointer.
            unsafe { switch(host.host_stack.as_ptr(), from.stack_pointer) };
            host.in_case.set(false);
            host.flow.set(None);
            let image = stack.image(host.flow_stack.get());
            let op = host.asked.get();
            let mut hasher = Hasher::new();
            image.hash(&mut hasher);
            op.hash(&mut hasher);
            Stop {
                image,
                op,
                hash: hasher.finish(),
            }
        })
    }

    /// The values before the first step, of the words and the plain words that are known so far.
    pub fn first_values(&self) -> [Vec<usize>; 2] {
        HOST.with(|host| {
            [&host.words, &host.plains]
                .map(|homes| homes.borrow().iter().map(|home| home.first).collect())
        })
    }

    pub fn first_values_count(&self) -> [usize; 2] {
        HOST.with(|host| [host.words.borrow().len(), host.plains.borrow().len()])
    }

    /// Runs the end of the case with these values. An `Err` is the text of a panic.
    pub fn end(&self, values: [&[usize]; 2], said: &mut Vec<usize>) -> Result<(), String> {
        HOST.with(|host| {
            let put = |values: [&[usize]; 2]| {
                for (homes, values) in [&host.words, &host.plains].iter().zip(values) {
                    for (home, value) in homes.borrow().iter().zip(values) {
                        // SAFETY: the word lies in the case, which outlives this.
                        unsafe { (*home.address).store(*value, Relaxed) };
                    }
                }
            };
            put(values);
            host.in_case.set(true);
            let result = panic::catch_unwind(AssertUnwindSafe(|| self.case.end(said)));
            host.in_case.set(false);
            let [words, plains] = self.first_values();
            put([&words, &plains]);
            result.map_err(|_| self.panic())
        })
    }

    /// What the last panic has said.
    pub fn panic(&self) -> String {
        HOST.with(|host| host.panic.take())
    }
}

impl Drop for Flows<'_> {
    fn drop(&mut self) {
        HOST.with(|host| {
            host.case.set(None);
            host.words.take();
            host.plains.take();
        });
    }
}

/// The memory of the explorer.
pub struct Explored;

pub struct Shared(AtomicUsize);

pub struct Alone(AtomicUsize);

impl Memory for Explored {
    type Word = Shared;
    type Plain = Alone;
    type OwnWord = Shared;
    type OwnPlain = Alone;

    #[track_caller]
    fn fence(order: Ordering) {
        ask_if_inside(Op {
            order,
            ..Op::new(What::Fence)
        });
    }

    #[track_caller]
    fn pause() {
        ask_if_inside(Op::new(What::Pause));
    }
}

impl Shared {
    /// Keeps only some bits of the sum.
    #[track_caller]
    pub fn add_within(&self, value: usize, kept: usize, order: Ordering) -> usize {
        let op = Op {
            order,
            ..Op::new(What::Add(value, kept))
        };
        ask_about(&self.0, false, op).unwrap_or_else(|| {
            // There is only one CPU outside of the flows, and a read cannot have every order that an
            // addition can have.
            let old = self.0.load(Relaxed);
            self.0.store(old.wrapping_add(value) & kept, Relaxed);
            old
        })
    }
}

impl Word for Shared {
    const ZERO: Self = Self(AtomicUsize::new(0));

    #[track_caller]
    fn load(&self, order: Ordering) -> usize {
        let op = Op {
            order,
            ..Op::new(What::Load)
        };
        ask_about(&self.0, false, op).unwrap_or_else(|| self.0.load(order))
    }

    #[track_caller]
    fn store(&self, value: usize, order: Ordering) {
        let op = Op {
            order,
            ..Op::new(What::Store(value))
        };
        if ask_about(&self.0, false, op).is_none() {
            self.0.store(value, order);
        }
    }

    #[track_caller]
    fn swap(&self, value: usize, order: Ordering) -> usize {
        let op = Op {
            order,
            ..Op::new(What::Swap(value))
        };
        ask_about(&self.0, false, op).unwrap_or_else(|| self.0.swap(value, order))
    }

    #[track_caller]
    fn compare_exchange(
        &self,
        old: usize,
        new: usize,
        success: Ordering,
        failure: Ordering,
    ) -> Result<usize, usize> {
        let op = Op {
            order: success,
            failure,
            ..Op::new(What::CompareExchange(old, new))
        };
        match ask_about(&self.0, false, op) {
            Some(found) if found == old => Ok(found),
            Some(found) => Err(found),
            None => self.0.compare_exchange(old, new, success, failure),
        }
    }

    #[track_caller]
    fn fetch_add(&self, value: usize, order: Ordering) -> usize {
        self.add_within(value, usize::MAX, order)
    }
}

impl Plain for Alone {
    const ZERO: Self = Self(AtomicUsize::new(0));

    #[track_caller]
    unsafe fn read(&self) -> usize {
        ask_about(&self.0, true, Op::new(What::Read)).unwrap_or_else(|| self.0.load(Relaxed))
    }

    #[track_caller]
    unsafe fn write(&self, value: usize) {
        if ask_about(&self.0, true, Op::new(What::Write(value))).is_none() {
            self.0.store(value, Relaxed);
        }
    }
}
