// SPDX-License-Identifier: GPL-2.0-or-later
//! The stacks. Each CPU has three, and the page below each of them is not mapped.

use core::cell::UnsafeCell;
use core::fmt;
use core::ops::Range;

use crate::cpu::MOST;
use crate::memory;

const GUARD: usize = 4096;
/// With the guard page: 32, 16 and 16 KiB.
const SIZE: usize = 64 << 10;

/// Of one CPU.
#[repr(C, align(4096))]
pub struct Stacks(UnsafeCell<[u8; SIZE]>);

// SAFETY: only the CPU that a stack belongs to uses it, as a stack.
unsafe impl Sync for Stacks {}

pub static STACKS: [Stacks; MOST] = [const { Stacks(UnsafeCell::new([0; SIZE])) }; MOST];

/// Distance between the stacks of two CPUs. The main stack of each is the last one.
pub const STRIDE: usize = SIZE;

#[derive(Clone, Copy, PartialEq)]
pub enum Kind {
    /// Also for the machine check, which ends the machine like a double fault.
    DoubleFault,
    Nmi,
    Main,
}

#[derive(Clone, Copy)]
pub struct Stack {
    pub cpu: usize,
    pub kind: Kind,
}

impl Stack {
    pub fn all() -> impl Iterator<Item = Stack> {
        (0..MOST).flat_map(|cpu| {
            [Kind::DoubleFault, Kind::Nmi, Kind::Main]
                .into_iter()
                .map(move |kind| Stack { cpu, kind })
        })
    }

    /// The guard page is the first one.
    fn whole(self) -> Range<u64> {
        let first = &raw const STACKS[self.cpu] as u64;
        let (start, end) = match self.kind {
            Kind::DoubleFault => (0, 16 << 10),
            Kind::Nmi => (16 << 10, 32 << 10),
            Kind::Main => (32 << 10, SIZE),
        };
        first + start as u64..first + end as u64
    }

    pub fn top(self) -> u64 {
        self.whole().end
    }

    pub fn guard(self) -> Range<u64> {
        let first = self.whole().start;
        first..first + GUARD as u64
    }
}

impl fmt::Display for Stack {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        let kind = match self.kind {
            Kind::DoubleFault => "double_fault",
            Kind::Nmi => "nmi",
            Kind::Main => "main",
        };
        write!(f, "{kind} of_cpu={}", self.cpu)
    }
}

/// Before the other CPUs start, because each keeps what it has read from the tables.
pub fn take_out_guards() {
    for stack in Stack::all() {
        // SAFETY: nobody uses the page. That is what it is for.
        unsafe { memory::unmap(stack.guard().start) };
    }
}

/// Calls itself until the stack is full.
#[inline(never)]
#[allow(unconditional_recursion)]
pub fn fill(depth: u64) -> u64 {
    core::hint::black_box(fill(core::hint::black_box(depth) + 1)) + depth
}
