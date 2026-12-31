#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-2.0-or-later
"""Puts single mistakes into copies of kernel/, boots them, and sees who notices.

Runs on the host, as tools/boot.sh does: tests/kernel_mistakes.py [part of a name | n/m | numbers as in 3,10-20]
tests/kernel_mistakes.py list: only looks whether each mistake still fits the code, and prints them.
Only without KVM: a mistake can lead a locked access to any address. As few CPUs as the mistake needs.
Each copy lies below build/kernel/. BUILDS of them (2) are built at the same time, but there is one boot at a time.
BOOT_LOCK can name a file that is locked during each boot, if other things start virtual machines too.
A line of the result: number, file, mistake, number of CPUs, who noticed and what it said.
- "compared": a try, or what the CPUs say about themselves at the start, came out differently from what is expected
- "stood still": a limit in time was over, that of the kernel or that of the whole boot
- "broke": a panic, an exception that nobody expected, or the machine started again
- "counted from outside": only tools/boot.sh, which knows how many CPUs the machine has
- "only a report run": the ordinary run was as always, and one of the runs that end in a report was not
- "only the instructions": all runs were as always, and tools/instructions.py was not
If more than one noticed, the first one counts. Mistakes that change nothing that could be seen have the reason with
them, and so have those for which a try is missing. Fails if another one is not noticed, or if one of these is.
"""
import collections
import concurrent.futures
import contextlib
import fcntl
import os
import queue
import re
import shutil
import signal
import subprocess
import sys
import tempfile
import time

# For one boot, in seconds, the firmware included. Without a mistake it takes about 10.
LIMIT = 60
REPORT_RUNS = ["page-fault", "overflow", "reports", "too-long", "slow-report"]

APIC, CATCH, CPU, EXCEPTIONS = "apic.rs", "catch.rs", "cpu.rs", "exceptions.rs"
MAIN, REPORT, RUN, SEGMENTS, WAKE = "main.rs", "report.rs", "run.rs", "segments.rs", "wake.rs"
PAGES, STANDSTILL, STOCK, TRIES = "tries/pages.rs", "tries/standstill.rs", "tries/stock.rs", "tries/mod.rs"

SAVED = "rax rcx rdx rsi rdi r8 r9 r10 r11".split()

# (file, CPUs, name, text as it is, text with the mistake, ...). The text has to be there exactly once.
# More pairs of texts can follow. A last single text says why nobody notices it: because it has no effect, or if it
# begins with NOT_TRIED, because the moment in which it has one does not come in any try.
NOT_TRIED = "not tried: "
MISTAKES = [
    # Waking.
    (WAKE, 2, "first code: the caches stay off", "    and eax, 0x9fffffff\n", ""),
    (WAKE, 3, "first code: counts without lock", "    lock inc dword ptr", "    inc dword ptr"),
    (WAKE, 2, "first code: does not count", "    lock inc dword ptr [{start} + {arrived}]\n", "    /* {arrived} */\n"),
    (WAKE, 3, "first code: draws its number without lock", "    lock xadd ", "    xadd "),
    (WAKE, 2, "first code: CR0 is not that of the first CPU", "    mov eax, [ebx + {start} + {cr0}]\n", "    mov eax, 0x80000001 /* {cr0} */\n"),
    (WAKE, 2, "first code: CR4 is not that of the first CPU", "    mov eax, [ebx + {start} + {cr4}]\n", "    mov eax, 0x20 /* {cr4} */\n"),
    (WAKE, 2, "first code: pages that are not executable are not turned on", "    or eax, 0x900\n", "    or eax, 0x100\n"),
    (WAKE, 2, "first code: the stack of the CPU before", "    lea eax, [rdi + 1]\n", "    mov eax, edi\n"),
    (WAKE, 9, "first code: does not look whether there are too many", "    jae 2f\n", ""),
    (WAKE, 2, "low pages: the lowest 2 MiB are missing", "    middle[0].store(PRESENT | WRITABLE | LARGE, Relaxed);\n", ""),
    (WAKE, 2, "all: no INIT", "    apic::init_all_others();\n", ""),
    (WAKE, 2, "all: does not wait after INIT", "    wait_us(10_000);\n", "",
     "the time is for real CPUs"),
    (WAKE, 2, "all: only one start message", "    wait_us(200);\n    apic::start_all_others(low / PAGE);\n", "",
     "the second one is for a CPU that has missed the first"),
    (WAKE, 2, "all: does not wait until nobody comes any more", "{ 500_000 } else", "{ 0 } else"),
    (WAKE, 2, "other: its data before its segments",
     "    segments::start(number as usize);\n    cpu::start(number as usize);\n    exceptions::load();\n    apic",
     "    cpu::start(number as usize);\n    segments::start(number as usize);\n    exceptions::load();\n    apic"),
    (WAKE, 2, "other: the table of the exceptions is not loaded", "    exceptions::load();\n", ""),
    (WAKE, 2, "other: its interrupt controller is not started", "    apic::start_own();\n", ""),
    (WAKE, 2, "other: does not try its timer", "    apic::start_own();\n    try_timer();\n", "    apic::start_own();\n"),
    (WAKE, 3, "other: does not wait for those before it",
     "    while THERE\n        .compare_exchange_weak(number, number + 1, AcqRel, Relaxed)\n        .is_err()\n    {\n        core::hint::spin_loop();\n    }\n",
     "    THERE.fetch_add(1, AcqRel);\n",
     "nobody uses the numbers before the first CPU has seen that nothing changes any more"),

    # The interrupt controller and its timer.
    (APIC, 2, "no end of interrupt", "unsafe { write(END_OF_INTERRUPT, 0) };", "",),
    (APIC, 2, "call: no end of interrupt", 'extern "C" fn call(_: u64) {\n    end_of_interrupt();\n', 'extern "C" fn call(_: u64) {\n'),
    (APIC, 2, "start_own: controller not turned on", "SOFTWARE_ENABLE | SPURIOUS", "SPURIOUS"),
    (APIC, 2, "old controller not touched", "    unsafe { move_old_controller() };\n", "    let _ = move_old_controller;\n",
     "the firmware has masked all 16 lines, read at the start and at the end of a boot. Two of them were asking"),
    (APIC, 2, "set_timer: a count of 0 for a time that is over", "(scale(steps, timer, clock) + 1)", "scale(steps, timer, clock)"),
    (APIC, 2, "timer: does not note that it came", "    own.timer_came.store(now, Relaxed);\n", "    let _ = now;\n"),
    (APIC, 2, "timer: not set again", "    set_timer(run::tick(own).map_or(deadline, |next| next.min(deadline)));\n", "    let _ = run::tick(own);\n"),
    (APIC, 2, "timer: the next one can come after the end of the time", "next.min(deadline)", "next",
     "each one looks at the end of the time, so that is noticed one tick later at most"),
    (APIC, 2, "timer: does not look at the end of the time", "    if now >= deadline {", "    if false && now >= deadline {"),
    (APIC, 2, "send: does not wait for the writes before it", '"mfence", "lfence"', '"nop"',
     "the message goes through locked instructions of the emulator. On a real CPU the write can be later than the message"),
    (APIC, 3, "call_one: calls all others", "u64::from(id) << 32 | CALL", "ALL_OTHERS | u64::from(id & 0) | CALL",
     "whoever is not meant looks and goes back to its halt"),

    # What each CPU has for itself.
    (CPU, 2, "halt: sti and hlt apart", 'asm!("sti", "hlt"', 'asm!("sti", "nop", "hlt"'),
    (CPU, 2, "halt: looks with interrupts on", "        interrupts_off();\n        if ready() {", "        if ready() {"),
    (CPU, 2, "halt: interrupts stay off", 'asm!("sti", "hlt"', 'asm!("hlt"'),
    (CPU, 2, "data of two CPUs in one page", "#[repr(C, align(4096))]", "#[repr(C)]", "only slower"),

    # Runs.
    (RUN, 2, "on: how many are ready is not set back", "    READY.store(0, Relaxed);\n", ""),
    (RUN, 2, "on: how many are back is not set back", "    BACK.store(0, Relaxed);\n", ""),
    (RUN, 2, "on: calls first and says for what afterwards",
     "        CPUS[*cpu].called.store(place + 1, Release);\n        apic::call_one(CPUS[*cpu].id.load(Relaxed));\n",
     "        apic::call_one(CPUS[*cpu].id.load(Relaxed));\n        CPUS[*cpu].called.store(place + 1, Release);\n",
     NOT_TRIED + "the message would have to arrive and the other CPU to look and halt again before the next instruction"),
    (RUN, 2, "on: the first CPU has no limit in time", "    set_deadline(own, limit_us);\n", ""),
    (RUN, 2, "on: does not wait until all are back", "    while BACK.load(Acquire) != cpus.len() {", "    while false && BACK.load(Acquire) != cpus.len() {"),
    (RUN, 2, "perform: does not wait until all are ready", "    while READY.load(Acquire) != run.count {", "    while false && READY.load(Acquire) != run.count {"),
    (RUN, 2, "perform: is back before it has begun",
     "    unsafe { (*run.task)(place) };\n    BACK.fetch_add(1, AcqRel);\n", "    BACK.fetch_add(1, AcqRel);\n    unsafe { (*run.task)(place) };\n"),
    (RUN, 2, "perform: says with a read and a write that it is back", "    BACK.fetch_add(1, AcqRel);\n", "    BACK.store(BACK.load(Acquire) + 1, Release);\n"),
    (RUN, 2, "wait_for_calls: stays called", "own.called.swap(0, Relaxed) - 1", "own.called.load(Relaxed) - 1"),
    (RUN, 2, "wait_for_calls: no limit in time", "        set_deadline(own, run.limit_us);\n", ""),
    (RUN, 2, "wait_for_calls: the limit in time stays", "        cpu::interrupts_off();\n        clear_deadline(own);\n", "        cpu::interrupts_off();\n"),
    (RUN, 2, "with_ticks: the ticks go on", "    own.tick.store(0, Release);\n", ""),
    (RUN, 2, "with_ticks: interrupts on while it ends", "    during();\n    cpu::interrupts_off();\n", "    during();\n",
     "an interrupt between the two steps sets the timer to the same time"),
    (RUN, 3, "meet: opens the next round before it is empty",
     "            self.arrived.store(0, Relaxed);\n            self.time.store(cpu::now(), Relaxed);\n            self.round.store(round + 1, Release);\n",
     "            self.time.store(cpu::now(), Relaxed);\n            self.round.store(round + 1, Release);\n            self.arrived.store(0, Relaxed);\n"),
    (RUN, 3, "meet: the time is written after the round",
     "            self.time.store(cpu::now(), Relaxed);\n            self.round.store(round + 1, Release);\n",
     "            self.round.store(round + 1, Release);\n            self.time.store(cpu::now(), Relaxed);\n"),
    (RUN, 3, "meet: each takes the time by itself", "        self.time.load(Relaxed)\n", "        cpu::now()\n"),
    (RUN, 3, "meet: arrives with a read and a write", "self.arrived.fetch_add(1, AcqRel) + 1 == self.count",
     "{\n            let before = self.arrived.load(Acquire);\n            self.arrived.store(before + 1, Release);\n            before + 1 == self.count\n        }"),

    # Exceptions and interrupts.
    *((EXCEPTIONS, 2, f"interrupt: {r} not kept", f'"push {r}",', '"push 0",', f'"pop {r}",', '"lea rsp, [rsp + 8]",') for r in SAVED),
    (EXCEPTIONS, 2, "interrupt: no cld", '                "cld",\n', "", "nobody ever sets the flag"),
    (EXCEPTIONS, 2, "gates: interrupts stay on in the handler", "0x8e << 40", "0x8f << 40"),
    (EXCEPTIONS, 2, "double fault on the stack that ran over", "=> segments::DOUBLE_FAULT_STACK,", "=> 0,"),
    (EXCEPTIONS, 3, "NMI on the stack of what it cuts off", "segments::NMI_STACK);", "0);",
     "every CPU that gets one has a good stack at that moment"),
    (EXCEPTIONS, 3, "entry: does not count the report", "    inc dword ptr gs:[{reports}]\n", "    nop dword ptr gs:[{reports}]\n"),
    (EXCEPTIONS, 3, "entry: an NMI before the count stops the CPU", ".contains(&rip)\n}", ".contains(&rip) && false\n}",
     NOT_TRIED + "the NMI would have to come in the first four instructions of an exception, before it has counted"),

    # Segments and stacks.
    (SEGMENTS, 2, "the segments of the first CPU for all", "let own = &OWN[cpu];", "let own = &OWN[cpu * 0];"),
    (SEGMENTS, 3, "the stacks for exceptions of the first CPU for all", "Stack { cpu, kind }.top()", "Stack { cpu: 0, kind }.top()"),
    (SEGMENTS, 2, "no stack for the double fault", "        (DOUBLE_FAULT_STACK, Kind::DoubleFault),\n        (NMI", "        (NMI_STACK, Kind::DoubleFault),\n        (NMI"),
    (MAIN, 2, "the guard pages stay", "    stacks::take_out_guards();\n", ""),
    (MAIN, 2, "the guard pages are taken out when all CPUs run", "    stacks::take_out_guards();\n", "",
     "    let woken = wake::all(&map);\n", "    let woken = wake::all(&map);\n    stacks::take_out_guards();\n",
     "no CPU has used one of these pages before, so none remembers where it was"),

    # The way back from an exception.
    (CATCH, 2, "the exception still counts as a report", "        own.reports.fetch_sub(1, Relaxed);\n", ""),
    (CATCH, 2, "interrupts stay off after an exception", "    if interrupts_on {", "    if false && interrupts_on {"),
    (CATCH, 2, "r14 and r15 swapped", "        pop r15\n        pop r14\n", "        pop r14\n        pop r15\n"),
    (CATCH, 2, "the way back stays", "        mov qword ptr [rdx], 0\n", ""),

    # Reports.
    (REPORT, 3, "the others are not stopped", "            .for_each(|cpu| apic::stop_one(cpu.id.load(Relaxed)));\n", "            .for_each(|cpu| _ = apic::stop_one as fn(_) as usize + cpu.number());\n"),
    (APIC, 9, "the NMI goes to all others at once", "u64::from(id) << 32 | NMI", "ALL_OTHERS | u64::from(id & 0) | NMI"),
    (REPORT, 3, "does not wait until the others have stopped", "from_us(500_000)", "from_us(0)"),
    (REPORT, 3, "two can be the one that reports",
     "    if REPORTER\n        .compare_exchange(NOBODY, number, AcqRel, Acquire)\n        .is_err()\n    {",
     "    let taken = REPORTER.load(Acquire) != NOBODY;\n    REPORTER.store(number, Release);\n    if taken {",
     NOT_TRIED + "both would have to look before one of them has written, a few instructions after each other"),
    (REPORT, 3, "an NMI stops a CPU in the middle of its report", "    if own.reports.load(Relaxed) > 0 || is_before_count(rip) {", "    if is_before_count(rip) {"),
    (REPORT, 3, "says that its report is whole before it is written",
     "    let _ = write(text);\n    own.stopped.store(true, Release);\n", "    own.stopped.store(true, Release);\n    let _ = write(text);\n"),
    (REPORT, 3, "leaves out the reports of the others", "        if other.reports.load(Relaxed) > 0 {", "        if false && other.reports.load(Relaxed) > 0 {"),
    (REPORT, 2, "too_long: names the wrong number of CPUs that are back", "is_expected(TOO_LONG, run::back() as u64)", "is_expected(TOO_LONG, run::ready() as u64)"),

    # How the kernel uses the library.
    (STANDSTILL, 2, "lock with interrupts on while waiting",
     "pub fn take_while_waiting<L: Lock<Real>>(lock: &L, place: &L::Place) -> u64 {\n    cpu::interrupts_off();\n",
     "pub fn take_while_waiting<L: Lock<Real>>(lock: &L, place: &L::Place) -> u64 {\n"),
    (STANDSTILL, 2, "interrupts on before the lock is given back",
     "                    // SAFETY: `take` has taken it with this place.\n", "                    cpu::interrupts_on();\n"),
    (STANDSTILL, 2, "the code and its interrupt use the same place", "let [own, of_interrupt] = &places[place];", "let [own, _] = &places[place];\n            let of_interrupt = own;",
     "interrupts are off as long as the code uses it"),
    (PAGES, 2, "allocator: no lock", "        unsafe { self.lock.0.lock(&self.places[place].0) };\n", "        let _ = place;\n",
     "        unsafe { self.lock.0.unlock(&self.places[place].0) };\n", "        let _ = place;\n"),
    (PAGES, 2, "allocator: the lock is given back before the request",
     "    let result = unsafe { (*shared.0.get()).as_mut() }.map(request);\n    access.unlock(place);\n",
     "    access.unlock(place);\n    let result = unsafe { (*shared.0.get()).as_mut() }.map(request);\n"),
    (PAGES, 2, "allocator: all CPUs use one place", "self.lock.0.lock(&self.places[place].0)", "self.lock.0.lock(&self.places[place * 0].0)",
     "self.lock.0.unlock(&self.places[place].0)", "self.lock.0.unlock(&self.places[place * 0].0)"),
    (STOCK, 2, "stock: interrupts on while the code takes a page",
     "                    cpu::interrupts_off();\n                    *entry = take();\n", "                    *entry = take();\n"),
    (STOCK, 2, "stock: interrupts on while the code gives a page back",
     "                    cpu::interrupts_off();\n                    give(page);\n", "                    give(page);\n"),
    (TRIES, 2, "words of different CPUs are not kept apart", "#[repr(align(128))]\npub struct Apart", "#[repr(align(8))]\npub struct Apart",
     "only slower"),
]

# For the lock, in seconds.
WAITED = []


def parts(mistake):
    """File, CPUs, name, pairs of texts, reason or None."""
    file, cpus, name, *texts = mistake
    reason = texts.pop() if len(texts) % 2 else None
    return file, cpus, name, list(zip(texts[::2], texts[1::2])), reason


def put_in(sources, mistake):
    """The text of the file with the mistake."""
    file, _, name, pairs, _ = parts(mistake)
    text = sources[file]
    for right, wrong in pairs:
        found = text.count(right)
        if found != 1:
            raise ValueError(f"{file}: {name}: the text is there {found} times: {right!r}")
        text = text.replace(right, wrong)
    return text


def copy(source, folder):
    left_out = shutil.ignore_patterns(".git", ".omc", "build", "target", "*.tar", ".zig-cache", "zig-out")
    shutil.copytree(source, folder, ignore=left_out, symlinks=True)


def write(folder, sources):
    """All files, also the unchanged ones: the last mistake may have been in another one."""
    for file, text in sources.items():
        path = os.path.join(folder, "kernel/src", file)
        with open(path) as f:
            same = f.read() == text
        # What has not changed is not built again.
        if not same:
            with open(path, "w") as f:
                f.write(text)


def start(folder, cpus, run, **environment):
    """tools/boot.sh of a copy."""
    command = [os.path.join(folder, "tools/boot.sh"), "tcg", str(cpus), run]
    return subprocess.run(command, env=os.environ | environment, stdin=subprocess.DEVNULL, capture_output=True,
                          text=True, errors="replace")


def build(folder, run):
    done = start(folder, 2, run, BUILD="only")
    if done.returncode != 0:
        errors = re.findall(r"^error.*(?:\n.*){8}", done.stderr, re.M)
        raise RuntimeError("does not build: " + ("\n".join(errors) or done.stderr)[-1500:])


def instructions(folder):
    """What tools/instructions.py says against the kernel."""
    done = subprocess.run([os.path.join(folder, "tools/instructions.py")], stdin=subprocess.DEVNULL,
                          capture_output=True, text=True)
    wrong = re.findall(r"^(\S+) .*NOT_EXPECTED", done.stdout, re.M)
    if done.returncode != 0 and not wrong:
        raise RuntimeError("instructions.py: " + done.stderr[-1000:])
    return [("only the instructions", place) for place in wrong]


def boot(folder, cpus, run):
    """Who noticed something and what it said, in the order of time."""
    lock = os.environ.get("BOOT_LOCK")
    with open(lock, "a") if lock else contextlib.nullcontext() as file:
        if file:
            before = time.monotonic()
            fcntl.flock(file, fcntl.LOCK_EX)
            WAITED.append(time.monotonic() - before)
        done = start(folder, cpus, run, BUILD="no", BOOT_LIMIT=str(LIMIT))
    _, started, said = done.stdout.partition("KERNEL_START")
    if not started:
        raise RuntimeError("does not start: " + (done.stdout + done.stderr)[-1000:])
    if run:
        return [("only a report run", run)] if done.returncode != 0 else []
    noticed = []
    for line in said.splitlines():
        words = line.split(" cpus=")[0]
        if "same_state=false" in line:
            noticed.append(("compared", "state of a CPU"))
        elif line.endswith("NOT_EXPECTED"):
            noticed.append(("compared", words))
        elif line.startswith("TOO_LONG"):
            noticed.append(("stood still", re.sub(r"TOO_LONG cpu=\d+ | there=.*(?= waits_for)| at=.*", "", line)))
        elif line.startswith(("PANIC", "EXCEPTION cpu", "REPORT_FAILED", "NMI")):
            noticed.append(("broke", re.sub(r" cr2=.*", "", line)[:100]))
    if done.returncode == 0:
        return noticed
    status = re.search(r"QEMU ended with status (\d+)", done.stderr)
    if not status:
        return noticed + [("counted from outside", "the machine has more CPUs")]
    last = next((line for line in reversed(said.splitlines()) if line.strip()), "")[:60]
    if status[1] == "0":
        noticed.append(("broke", f"started again after: {last}"))
    elif status[1] in ("124", "137"):
        noticed.append(("stood still", f"limit of the boot after: {last}"))
    elif not noticed:
        noticed.append(("compared", "the start, or the end"))
    return noticed


def fit(kernel):
    """The files that get mistakes. Ends the script if a mistake does not fit."""
    sources, wrong = {}, []
    for file in dict.fromkeys(m[0] for m in MISTAKES):
        with open(os.path.join(kernel, "src", file)) as f:
            sources[file] = f.read()
    for mistake in MISTAKES:
        try:
            put_in(sources, mistake)
        except ValueError as error:
            wrong.append(str(error))
    if wrong:
        sys.exit("\n".join(wrong))
    return sources


def choose(wanted):
    chosen = list(enumerate(MISTAKES, 1))
    if part := re.fullmatch(r"(\d+)/(\d+)", wanted):
        return chosen[int(part[1]) - 1::int(part[2])]
    if re.fullmatch(r"\d+(-\d+)?(,\d+(-\d+)?)*", wanted):
        ranges = [[int(n) for n in part.split("-")] for part in wanted.split(",")]
        return [(n, m) for n, m in chosen if any(r[0] <= n <= r[-1] for r in ranges)]
    return [(n, m) for n, m in chosen if wanted in f"{m[0]}: {m[2]}"]


def main():
    wanted = sys.argv[1] if len(sys.argv) > 1 else ""
    root = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
    if wanted == "list":
        fit(os.path.join(root, "kernel"))
        for number, (file, cpus, name, *_) in enumerate(MISTAKES, 1):
            print(f"{number:3} {file}: {name} ({cpus} CPUs)")
        return
    chosen = choose(wanted)
    if not chosen:
        sys.exit("no mistake with this number or text")
    # Otherwise the copies would stay.
    signal.signal(signal.SIGTERM, lambda *_: sys.exit("stopped"))
    began = time.monotonic()
    count, by = collections.Counter(), collections.Counter()
    os.makedirs(os.path.join(root, "build/kernel"), exist_ok=True)
    workers = int(os.environ.get("BUILDS", "2"))
    # The repository may change while this runs, so all copies are made from a first one.
    with (tempfile.TemporaryDirectory(prefix="mistakes-", dir=os.path.join(root, "build/kernel")) as below,
          concurrent.futures.ThreadPoolExecutor(workers) as pool):
        first = os.path.join(below, "first")
        copy(root, first)
        sources = fit(os.path.join(first, "kernel"))
        free = queue.SimpleQueue()
        for number in range(workers):
            folder = os.path.join(below, str(number))
            copy(first, folder)
            free.put(folder)
        one_boot = queue.SimpleQueue()
        one_boot.put(None)

        def runs(changed, cpus):
            """The ordinary run, those that end in a report, the instructions, until one of them has noticed something."""
            folder = free.get()
            try:
                write(folder, sources | changed)
                for name in ["", *REPORT_RUNS]:
                    build(folder, name)
                    turn = one_boot.get()
                    try:
                        if noticed := boot(folder, cpus, name):
                            return noticed
                    finally:
                        one_boot.put(turn)
                return instructions(folder)
            finally:
                free.put(folder)

        for cpus in sorted({mistake[1] for _, mistake in chosen}):
            if noticed := runs({}, cpus):
                sys.exit(f"without a mistake, {cpus} CPUs: {noticed}")

        results = {number: pool.submit(runs, {m[0]: put_in(sources, m)}, m[1]) for number, m in chosen}
        for number, mistake in chosen:
            file, cpus, name, _, reason = parts(mistake)
            try:
                noticed = results[number].result()
            except RuntimeError as error:
                count["NOT DECIDED"] += 1
                print(f"{number:3} {file}: {name}: {cpus} CPUs: NOT DECIDED: {error}", flush=True)
                continue
            except BaseException:
                # The boot that is on comes to its end, the others are left out.
                pool.shutdown(cancel_futures=True)
                raise
            if noticed:
                who, said = noticed[0]
                says = f"{who}: {said}" + (f", and {len(noticed) - 1} more" if len(noticed) > 1 else "")
                others = dict.fromkeys(kind for kind, _ in noticed if kind != who)
                says += "".join(f", {kind} too" for kind in others)
                if reason:
                    count["NOTICED, AND SHOULD NOT BE"] += 1
                    says = f"NOTICED, {says}, but should not be: {reason}"
                else:
                    count["noticed"] += 1
                    by[who] += 1
            elif reason:
                known = "not tried" if reason.startswith(NOT_TRIED) else "without effect"
                count[known] += 1
                says = reason if known == "not tried" else "without effect: " + reason
            else:
                count["NOT NOTICED"] += 1
                says = "NOT NOTICED"
            print(f"{number:3} {file}: {name}: {cpus} CPUs: {says}", flush=True)
    print(f"{len(chosen)} put in, {(time.monotonic() - began) / 60:.0f} minutes, {sum(WAITED) / 60:.0f} of them "
          "waiting for the lock: " + ", ".join(f"{n} {what}" for what, n in count.items()))
    print("noticed by: " + ", ".join(f"{who} {n}" for who, n in by.most_common()))
    sys.exit(count["noticed"] + count["without effect"] + count["not tried"] != len(chosen))


if __name__ == "__main__":
    main()
