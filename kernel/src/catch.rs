// SPDX-License-Identifier: GPL-2.0-or-later
//! For code that works with something broken: if it ends in a panic, or in an exception because an address
//! was wrong, the CPU leaves it and goes on. Nothing that lies on the stack in between is dropped.

use core::arch::naked_asm;
use core::mem::MaybeUninit;
use core::sync::atomic::{AtomicU64, Ordering::Relaxed};

use crate::cpu;

#[derive(Clone, Copy)]
#[repr(u64)]
pub enum Caught {
    Panic = 1,
    /// A page fault or a general protection fault.
    Exception = 2,
}

/// `task` holds nothing that has to be given back.
pub fn catch<T: Copy, F: FnOnce() -> T>(task: F) -> Result<T, Caught> {
    struct Call<T, F> {
        task: Option<F>,
        result: MaybeUninit<T>,
    }
    extern "C" fn run<T, F: FnOnce() -> T>(call: *mut Call<T, F>) {
        // SAFETY: `call` is that of the caller, who waits, and nobody else has it.
        let call = unsafe { &mut *call };
        if let Some(task) = call.task.take() {
            call.result.write(task());
        }
    }
    let mut call = Call {
        task: Some(task),
        result: MaybeUninit::uninit(),
    };
    let way_back = &cpu::this().way_back;
    assert!(way_back.load(Relaxed) == 0, "one inside another");
    // SAFETY: `run` takes this argument, and `enter` keeps what a call has to keep.
    let how = unsafe {
        let run = run::<T, F> as extern "C" fn(*mut Call<T, F>);
        enter((&raw mut call).cast(), run as *const (), way_back)
    };
    match how {
        // SAFETY: `run` has come to its end and has written it.
        0 => Ok(unsafe { call.result.assume_init() }),
        1 => Err(Caught::Panic),
        _ => Err(Caught::Exception),
    }
}

/// From the stack pointer in `way_back` on: what `enter` has put there, and back to its caller with RAX.
macro_rules! leave {
    () => {
        "pop rdx
        mov qword ptr [rdx], 0
        pop r15
        pop r14
        pop r13
        pop r12
        pop rbp
        pop rbx
        ret"
    };
}

/// Calls `run(call)` and returns 0, or a number of `Caught` if `go_back_if_wanted` has led here.
#[unsafe(naked)]
unsafe extern "C" fn enter(call: *mut (), run: *const (), way_back: &AtomicU64) -> u64 {
    // 7 words and the address to return to: aligned to 16, as a call needs it.
    naked_asm!(
        "push rbx",
        "push rbp",
        "push r12",
        "push r13",
        "push r14",
        "push r15",
        "push rdx",
        "mov [rdx], rsp",
        "call rsi",
        "xor eax, eax",
        leave!(),
    )
}

/// Leaves `enter` in place of the task that it has called.
#[unsafe(naked)]
unsafe extern "C" fn leave_with(how: u64, stack: u64) -> ! {
    naked_asm!("mov rsp, rsi", "mov rax, rdi", leave!())
}

/// Called by a panic, or by an exception on the stack of what it has cut off. Returns if nobody waits
/// for it. An exception has turned interrupts off, and has counted as the beginning of a report.
pub fn go_back_if_wanted(how: Caught, interrupts_on: bool) {
    let own = cpu::this();
    let stack = own.way_back.load(Relaxed);
    if stack == 0 {
        return;
    }
    if let Caught::Exception = how {
        own.reports.fetch_sub(1, Relaxed);
    }
    if interrupts_on {
        cpu::interrupts_on();
    }
    // SAFETY: `enter` has put it there, and has not come to its end since.
    unsafe { leave_with(how as u64, stack) }
}
