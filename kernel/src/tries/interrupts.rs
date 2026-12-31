// SPDX-License-Identifier: GPL-2.0-or-later
//! What all other tries rely on: an interrupt keeps what it cuts off, it ends when it has to, and each CPU
//! has tables of its own.

use core::arch::naked_asm;
use core::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};

use super::{LIMIT_US, Tries, first};
use crate::catch::{Caught, catch};
use crate::cpu::{self, TIMER_CAME};
use crate::stacks::{Kind, Stack};
use crate::{apic, run, segments, wake};

const TICK_US: u64 = 50;

pub fn all(tries: &mut Tries) {
    tables(tries);
    ticks_end(tries);
    registers(tries);
    limit_ends(tries);
    caught(tries);
}

fn tables(tries: &mut Tries) {
    let count = wake::there();
    let not_its_own = AtomicU64::new(0);
    run::on(first(count), "tables", LIMIT_US, &|_| {
        not_its_own.fetch_add(u64::from(!segments::are_own()), Relaxed);
    });
    let not_its_own = not_its_own.into_inner();
    print!("TABLES cpus={count} not_its_own={not_its_own}");
    tries.ends(not_its_own == 0);
}

/// All but the stack pointer, in the order of `hold`.
const NAMES: [&str; 15] = [
    "rax", "rcx", "rdx", "rsi", "r8", "r9", "r10", "r11", "rbx", "rbp", "r12", "r13", "r14", "r15",
    "rdi",
];

/// Loads the registers, waits with interrupts on until the timer has come, and writes back what is in the
/// registers then. Interrupts are off before and after it, so that nothing else is cut off.
///
/// # Safety
/// `values` leads to 15 words, and the timer of this CPU comes again and again.
#[unsafe(naked)]
unsafe extern "C" fn hold(values: *mut u64) {
    naked_asm!(
        "push rbx",
        "push rbp",
        "push r12",
        "push r13",
        "push r14",
        "push r15",
        "push rdi",
        "mov rax, [rdi]",
        "mov rcx, [rdi + 8]",
        "mov rdx, [rdi + 16]",
        "mov rsi, [rdi + 24]",
        "mov r8, [rdi + 32]",
        "mov r9, [rdi + 40]",
        "mov r10, [rdi + 48]",
        "mov r11, [rdi + 56]",
        "mov rbx, [rdi + 64]",
        "mov rbp, [rdi + 72]",
        "mov r12, [rdi + 80]",
        "mov r13, [rdi + 88]",
        "mov r14, [rdi + 96]",
        "mov r15, [rdi + 104]",
        "mov rdi, [rdi + 112]",
        "mov qword ptr gs:[{came}], 0",
        "sti",
        "2:",
        "cmp qword ptr gs:[{came}], 0",
        "je 2b",
        "cli",
        "push rdi",
        "mov rdi, [rsp + 8]",
        "mov [rdi], rax",
        "mov [rdi + 8], rcx",
        "mov [rdi + 16], rdx",
        "mov [rdi + 24], rsi",
        "mov [rdi + 32], r8",
        "mov [rdi + 40], r9",
        "mov [rdi + 48], r10",
        "mov [rdi + 56], r11",
        "mov [rdi + 64], rbx",
        "mov [rdi + 72], rbp",
        "mov [rdi + 80], r12",
        "mov [rdi + 88], r13",
        "mov [rdi + 96], r14",
        "mov [rdi + 104], r15",
        "pop qword ptr [rdi + 112]",
        "add rsp, 8",
        "pop r15",
        "pop r14",
        "pop r13",
        "pop r12",
        "pop rbp",
        "pop rbx",
        "ret",
        came = const TIMER_CAME,
    )
}

/// Known values in all registers while an interrupt comes that uses all it may use.
fn registers(tries: &mut Tries) {
    const ROUNDS: usize = 20;
    const VALUES: [u64; NAMES.len()] = {
        let mut values = [0; NAMES.len()];
        let mut number = 0;
        while number < values.len() {
            values[number] = 0x0101_0101_0101_0101 * (number as u64 + 1);
            number += 1;
        }
        values
    };

    let count = wake::there();
    // A bit for each register.
    let lost = AtomicU64::new(0);
    run::on(first(count), "registers", LIMIT_US, &|_| {
        run::with_ticks(TICK_US, &cpu::use_registers, || {
            cpu::interrupts_off();
            for _ in 0..ROUNDS {
                let mut values = VALUES;
                // SAFETY: 15 words, and the ticks go on until this is over.
                unsafe { hold(values.as_mut_ptr()) };
                for (number, (now, before)) in values.iter().zip(VALUES).enumerate() {
                    lost.fetch_or(u64::from(*now != before) << number, Relaxed);
                }
            }
        });
    });
    let lost = lost.into_inner();
    print!("REGISTERS lost={}", lost.count_ones());
    for (number, name) in NAMES.iter().enumerate() {
        if lost >> number & 1 != 0 {
            print!(" {name}");
        }
    }
    print!(" cpus={count} rounds={ROUNDS}");
    tries.ends(lost == 0);
}

/// The ticks end while one is on its way. It still comes, but may not call anything any more. And
/// interrupts are off in each tick before.
fn ticks_end(tries: &mut Tries) {
    const TICKS: u64 = 3;

    let count = wake::there();
    let [late, interrupts_on] = [const { AtomicU64::new(0) }; 2];
    run::on(first(count), "ticks_end", LIMIT_US, &|_| {
        let ticks = AtomicU64::new(0);
        let ended = AtomicBool::new(false);
        let tick = || {
            ticks.fetch_add(1, Relaxed);
            late.fetch_add(u64::from(ended.load(Relaxed)), Relaxed);
            interrupts_on.fetch_add(u64::from(cpu::are_interrupts_on()), Relaxed);
        };
        run::with_ticks(TICK_US, &tick, || {
            while ticks.load(Relaxed) < TICKS {
                core::hint::spin_loop();
            }
            cpu::interrupts_off();
            ended.store(true, Relaxed);
            wait(2 * TICK_US);
        });
        wait(4 * TICK_US);
    });
    let [late, interrupts_on] = [late, interrupts_on].map(AtomicU64::into_inner);
    print!("TICKS late={late} interrupts_on={interrupts_on} cpus={count}");
    tries.ends(late == 0 && interrupts_on == 0);
}

/// The limit in time of a run ends with the run. If it did not, the CPUs would report later that they have
/// taken too long, while they halt.
fn limit_ends(tries: &mut Tries) {
    // Long enough that no CPU is taken away for so long.
    const SHORT_US: u64 = 200_000;

    let count = wake::there();
    run::on(first(count), "short", SHORT_US, &|_| {});
    cpu::interrupts_on();
    wait(SHORT_US + SHORT_US / 2);
    cpu::interrupts_off();
    print!("LIMIT us={SHORT_US} cpus={count}");
    tries.ends(true);
}

/// A page fault that is caught turns interrupts on again, and does not count as the beginning of a report any
/// more: the next one would not be reported.
fn caught(tries: &mut Tries) {
    let count = wake::there();
    let [not_caught, interrupts_off, still_count] = [const { AtomicU64::new(0) }; 3];
    run::on(first(count), "caught", LIMIT_US, &|_| {
        let own = cpu::this();
        let stack = Stack {
            cpu: own.number(),
            kind: Kind::Main,
        };
        let end = catch(|| {
            // SAFETY: not sound, and meant to be: the page is not mapped.
            unsafe { (stack.guard().start as *const u8).read_volatile() }
        });
        not_caught.fetch_add(u64::from(!matches!(end, Err(Caught::Exception))), Relaxed);
        interrupts_off.fetch_add(u64::from(!cpu::are_interrupts_on()), Relaxed);
        still_count.fetch_add(u64::from(own.reports.load(Relaxed)), Relaxed);
    });
    let [not_caught, interrupts_off, still_count] =
        [not_caught, interrupts_off, still_count].map(AtomicU64::into_inner);
    print!(
        "CAUGHT cpus={count} not_caught={not_caught} interrupts_off={interrupts_off} \
         still_count_as_reports={still_count}"
    );
    tries.ends(not_caught == 0 && interrupts_off == 0 && still_count == 0);
}

fn wait(us: u64) {
    let begin = cpu::now();
    while cpu::now() - begin < apic::from_us(us) {
        core::hint::spin_loop();
    }
}
