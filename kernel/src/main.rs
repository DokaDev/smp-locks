// SPDX-License-Identifier: GPL-2.0-or-later
//! Started by the loader of first-light. Wakes all CPUs and lets them use the same memory.
#![no_std]
#![no_main]

#[macro_use]
mod machine;
mod apic;
mod boot_info;
mod cpu;
mod exceptions;
mod memory;
mod report;
mod run;
mod segments;
mod stacks;
mod wake;

use core::arch::naked_asm;

use boot_info::BootInfo;
use stacks::{STACKS, STRIDE};

/// Leaves the stack of the loader, which has no guard page. BootInfo stays in `rdi`.
#[unsafe(naked)]
#[unsafe(no_mangle)]
extern "C" fn _start(info: *const BootInfo) -> ! {
    naked_asm!(
        "lea rsp, [rip + {stacks} + {stride}]",
        "xor ebp, ebp",
        "call {main}",
        "ud2",
        stacks = sym STACKS,
        stride = const STRIDE,
        main = sym main,
    )
}

extern "C" fn main(info: *const BootInfo) -> ! {
    segments::start(0);
    cpu::start(0);
    machine::Serial::start();
    println!("\nKERNEL_START");
    exceptions::start();
    // SAFETY: the loader passes the mapped, aligned address of BootInfo.
    let info = unsafe { BootInfo::check(info) };
    println!(
        "KERNEL virt={:#x} phys={:#x} size={:#x}",
        info.kernel_virt_base, info.kernel_phys_base, info.kernel_size
    );
    memory::start(info);
    stacks::take_out_guards();
    apic::start();
    wake::try_timer();
    let map = memory::map(info);
    let woken = wake::all(&map);
    let mut good = wake::print(&woken);
    on_purpose(info);
    if !cfg!(feature = "wake") {
        good &= try_run();
    }
    good &= wake::nobody_came_late(&woken);
    println!(
        "KERNEL_END good={good} interrupts_nobody_asked_for={}",
        apic::nobody_asked_count()
    );
    // A run that is made for a report does not get here.
    report::finish(if good {
        machine::SUCCESS
    } else {
        machine::FAILURE
    })
}

/// Every number of CPUs, and each of them alone: whether those that are called take part, and nobody
/// else.
fn try_run() -> bool {
    use core::sync::atomic::{AtomicU64, Ordering::Relaxed};

    let all: [usize; cpu::MOST] = core::array::from_fn(|number| number);
    let all = &all[..wake::there()];
    let mut good = true;
    let mut runs = 0;
    for cpus in (1..=all.len())
        .map(|count| &all[..count])
        .chain(all.chunks(1))
    {
        let took_part = AtomicU64::new(0);
        run::on(cpus, "take_part", 1_000_000, &|place| {
            // Each CPU adds a byte of its own.
            let number = cpu::this().number();
            took_part.fetch_add((place as u64 + 1) << (8 * number), Relaxed);
        });
        let expected = cpus
            .iter()
            .enumerate()
            .map(|(place, cpu)| (place as u64 + 1) << (8 * cpu))
            .sum();
        good &= took_part.load(Relaxed) == expected;
        runs += 1;
    }
    println!("RUNS {runs} good={good}");
    good
}

/// The runs that end in a report, if this is one.
fn on_purpose(info: &BootInfo) {
    let last = wake::there() - 1;
    let all: [usize; cpu::MOST] = core::array::from_fn(|number| number);
    let all = &all[..wake::there()];
    let behind = info.kernel_virt_base + info.kernel_size;
    let fault = |_| {
        // SAFETY: not sound, and meant to be: nothing is mapped behind the image, and the report of
        // the page fault is what this run is for.
        unsafe { (behind as *const u8).read_volatile() };
    };
    if cfg!(feature = "page-fault") {
        report::expect(exceptions::PAGE_FAULT, behind..behind + 1, 1);
        run::on(&[last], "page_fault", 1_000_000, &fault);
    }
    if cfg!(feature = "overflow") {
        let stack = stacks::Stack {
            cpu: last,
            kind: stacks::Kind::Main,
        };
        report::expect(exceptions::DOUBLE_FAULT, stack.guard(), 1);
        run::on(&[last], "overflow", 1_000_000, &|_| {
            stacks::fill(0);
        });
    }
    if cfg!(feature = "reports") {
        report::expect(exceptions::PAGE_FAULT, behind..behind + 1, all.len());
        run::on(all, "reports", 1_000_000, &fault);
    }
    if cfg!(feature = "too-long") {
        // All others are back.
        report::expect(report::TOO_LONG, last as u64..last as u64 + 1, 1);
        run::on(all, "too_long", 200_000, &|place| {
            // The last one waits for something that never comes.
            if place == last {
                loop {
                    core::hint::spin_loop();
                }
            }
        });
    }
}
