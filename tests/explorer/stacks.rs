// SPDX-License-Identifier: GPL-2.0-or-later
//! Stacks that a CPU of the explorer runs on, and going back to an earlier state of one.

use std::alloc::{self, Layout};
use std::arch::naked_asm;
use std::ptr;

use crate::hash::Hasher;

const SIZE: usize = 64 * 1024;
/// `rbx`, `rbp`, `r12` to `r15`.
const PRESERVED: usize = 6;
/// So much below the stack pointer is cleared before a CPU goes on. A frame can have words that are
/// never written, and what an earlier try has left there would make equal states look different.
const CLEARED: usize = 512;

/// Writes the stack pointer to `save` and goes on where another call of this function had written
/// `load`.
///
/// # Safety
/// `load` comes from `save` of an earlier call, with the stack above it as it was then, or from
/// `Stack::first`.
#[unsafe(naked)]
pub unsafe extern "C" fn switch(save: *mut usize, load: usize) {
    naked_asm!(
        "push rbx",
        "push rbp",
        "push r12",
        "push r13",
        "push r14",
        "push r15",
        "mov [rdi], rsp",
        "mov rsp, rsi",
        "pop r15",
        "pop r14",
        "pop r13",
        "pop r12",
        "pop rbp",
        "pop rbx",
        "ret",
    )
}

/// All that a CPU knows for itself while it does not run: its stack from the stack pointer up, with
/// the registers that a call preserves on top.
pub struct Image {
    pub stack_pointer: usize,
    words: Box<[u64]>,
}

impl Image {
    pub fn hash(&self, hasher: &mut Hasher) {
        hasher.words(&self.words);
    }
}

pub struct Stack {
    base: *mut u8,
}

impl Stack {
    const LAYOUT: Layout = Layout::new::<[u128; SIZE / 16]>();

    pub fn new() -> Self {
        // SAFETY: the size is not 0.
        let base = unsafe { alloc::alloc_zeroed(Self::LAYOUT) };
        assert!(!base.is_null());
        Self { base }
    }

    fn top(&self) -> usize {
        self.base as usize + SIZE
    }

    /// The first switch to it begins `entry`.
    pub fn first(&self, entry: extern "C" fn() -> !) -> Image {
        let mut words = [0; PRESERVED + 2];
        // Above it stays one word of 0, where a function looks for its return address. With it the
        // stack is aligned as after a call.
        words[PRESERVED] = entry as usize as u64;
        Image {
            stack_pointer: self.top() - size_of_val(&words),
            words: words.into(),
        }
    }

    /// What is there now, if the CPU has stopped with this stack pointer.
    pub fn image(&self, stack_pointer: usize) -> Image {
        let used = self.top() - stack_pointer;
        assert!(used < SIZE - CLEARED, "a stack is full");
        let mut words = vec![0; used / 8].into_boxed_slice();
        // SAFETY: the words lie in the stack, and nobody runs on it.
        unsafe {
            ptr::copy_nonoverlapping(stack_pointer as *const u64, words.as_mut_ptr(), used / 8)
        };
        Image {
            stack_pointer,
            words,
        }
    }

    /// The stack is again as it was when the image was taken.
    pub fn restore(&self, image: &Image) {
        // SAFETY: the words were in this stack, with room below them, and nobody runs on it.
        unsafe {
            ptr::copy_nonoverlapping(
                image.words.as_ptr(),
                image.stack_pointer as *mut u64,
                image.words.len(),
            );
            ptr::write_bytes((image.stack_pointer - CLEARED) as *mut u8, 0, CLEARED);
        }
    }
}

impl Drop for Stack {
    fn drop(&mut self) {
        // SAFETY: allocated in `new` with the same layout.
        unsafe { alloc::dealloc(self.base, Self::LAYOUT) };
    }
}
