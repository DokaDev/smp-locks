// SPDX-License-Identifier: GPL-2.0-or-later
//! Started by the loader of uefi-elf-loader. Wakes all CPUs and lets them use the same memory.
#![no_std]
#![no_main]

#[macro_use]
mod machine;
mod apic;
mod boot_info;
mod catch;
mod cpu;
mod exceptions;
#[cfg(feature = "instructions")]
mod instructions;
mod measure;
mod memory;
mod report;
mod run;
mod segments;
mod stacks;
mod tries;
mod wake;

use core::arch::naked_asm;
use core::fmt;
use core::sync::atomic::{
    AtomicBool,
    Ordering::{Acquire, Relaxed, Release},
};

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
    if cfg!(any(feature = "measure", feature = "measure-shared")) {
        good &= measure::all(&map, cfg!(feature = "measure-shared"));
    } else if !cfg!(feature = "wake") {
        good &= tries::all(&map);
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

static IS_WRITING: AtomicBool = AtomicBool::new(false);

/// Takes so long to write that another CPU has stopped all others meanwhile. Only a report that is whole
/// counts as expected.
struct Slow;

impl fmt::Display for Slow {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        IS_WRITING.store(true, Release);
        while !report::has_begun() {
            core::hint::spin_loop();
        }
        let begin = cpu::now();
        while cpu::now() - begin < apic::from_us(100_000) {
            core::hint::spin_loop();
        }
        f.write_str("written to the end")?;
        cpu::this().expected.store(true, Relaxed);
        Ok(())
    }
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
        // Not all: the machine underneath can take a CPU away, and the first report stops it before its
        // page fault. With two CPUs that would still be a false alarm.
        report::expect(exceptions::PAGE_FAULT, behind..behind + 1, all.len().min(2));
        run::on(all, "reports", 1_000_000, &fault);
    }
    if cfg!(feature = "slow-report") {
        assert!(last > 0, "this run needs two CPUs");
        report::expect(exceptions::PAGE_FAULT, behind..behind + 1, 2);
        run::on(all, "slow_report", 1_000_000, &|place| {
            if place == last {
                panic!("{Slow}");
            }
            while !IS_WRITING.load(Acquire) {
                core::hint::spin_loop();
            }
            if place == 0 {
                fault(place);
            }
        });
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
