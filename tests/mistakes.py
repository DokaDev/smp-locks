#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-2.0-or-later
"""Puts single mistakes into copies of src/ and sees who notices.

Runs in the container: ./dev tests/mistakes.py [part of a name | n/m]
n/m is the n-th of m parts, which can run next to each other.
As many at the same time as the container has processors, each in a copy below build/.
Weaker orders are not among them, the explorer tries those by itself.
A line of the result: number, file, mistake, who noticed, and the first case.
- "x86": the explorer with the memory of x86, and with the rules of the language too if not said otherwise
- "only the language": the explorer, but only with the rules of the language
- "only an ordinary test": tests/threads.rs or tests/stock.rs. Not asked if the explorer notices.
Mistakes that change nothing a caller could see have the reason with them.
Fails if another one is not noticed, or if one of these is.
"""
import collections
import concurrent.futures
import json
import os
import queue
import re
import shutil
import signal
import subprocess
import sys
import tempfile

# In seconds of processor time, so it does not matter how much else is running.
LIMIT = 60

# File, the ordinary test and the beginning of the names in it.
ORDINARY = {
    "exchange": ("threads", "exchange"),
    "read_first": ("threads", "read_first"),
    "ticket": ("threads", "ticket"),
    "mcs": ("threads", "mcs"),
    "clh": ("threads", "clh"),
    "stock": ("stock", ""),
}

# File and the cases of the explorer that use it.
CASES = {
    "exchange": ["exchange/", "interrupt/"],
    "read_first": ["read-first/", "growing/"],
    "ticket": ["ticket/", "ticket-runs-over/", "interrupt/"],
    "mcs": ["mcs/", "interrupt/"],
    "clh": ["clh/", "interrupt/"],
    "order": ["order/"],
    "counter": ["counter/"],
    "ring": ["ring/"],
    "many_ring": ["many-ring/"],
    "free_list": ["free-list/"],
    "numbered": ["numbered/"],
    "replaced": ["replaced/"],
    "stock": ["stock/"],
}

# (file, name, text as it is, text with the mistake). The text has to be there exactly once.
# A fifth entry says why the change has no effect.
MISTAKES = [
    ("exchange", "lock: looks only once",
     "while self.word.swap(HELD, Acquire) != FREE {", "if self.word.swap(HELD, Acquire) != FREE {"),
    ("exchange", "lock: a read and a write",
     "while self.word.swap(HELD, Acquire) != FREE {\n            M::pause();\n        }",
     "while self.word.load(Acquire) != FREE {\n            M::pause();\n        }\n        self.word.store(HELD, Release);"),
    ("exchange", "unlock: does nothing", "self.word.store(FREE, Release);", ""),
    ("exchange", "try_lock: the opposite answer", "self.word.swap(HELD, Acquire) == FREE", "self.word.swap(HELD, Acquire) != FREE"),
    ("exchange", "try_lock: a read and a write", "self.word.swap(HELD, Acquire) == FREE",
     "{\n            let free = self.word.load(Acquire) == FREE;\n            self.word.store(HELD, Release);\n            free\n        }"),

    ("read_first", "lock: has it after any exchange", "if self.word.swap(HELD, Acquire) == FREE {", "if self.word.swap(HELD, Acquire) <= HELD {"),
    ("read_first", "lock: a write in place of the exchange", "if self.word.swap(HELD, Acquire) == FREE {\n                return;",
     "if self.word.load(Acquire) == FREE {\n                self.word.store(HELD, Relaxed);\n                return;"),
    ("read_first", "lock: waits until somebody has it", "while self.word.load(Relaxed) != FREE {", "while self.word.load(Relaxed) == FREE {"),
    ("read_first", "lock: pauses do not grow", "pauses = (2 * pauses).min(LONGEST);", "",
     "only more exchanges"),
    ("read_first", "lock: pauses grow without end", "(2 * pauses).min(LONGEST)", "2 * pauses",
     "only slower"),
    ("read_first", "unlock: does nothing", "self.word.store(FREE, Release);", ""),
    ("read_first", "try_lock: only reads", "self.word.load(Relaxed) == FREE && self.word.swap(HELD, Acquire) == FREE", "self.word.load(Acquire) == FREE"),
    ("read_first", "try_lock: does not read first", "self.word.load(Relaxed) == FREE && self.word", "self.word",
     "only one exchange more"),

    ("ticket", "lock: draws with a read and a write", "let number = self.next.fetch_add(1, Relaxed);",
     "let number = self.next.load(Relaxed);\n        self.next.store(number.wrapping_add(1), Relaxed);"),
    ("ticket", "lock: a later number will do too", "!= number {", "< number {"),
    ("ticket", "lock: an earlier number will do too", "!= number {", "> number {"),
    ("ticket", "lock: no pause", "while self.served.load(Acquire) != number {\n            M::pause();\n        }", "while self.served.load(Acquire) != number {}",
     "only slower"),
    ("ticket", "unlock: does nothing", "self.served.store(number.wrapping_add(1), Release);", "let _ = number;"),
    ("ticket", "unlock: one number too far", "number.wrapping_add(1), Release", "number.wrapping_add(2), Release"),
    ("ticket", "unlock: serves the last number drawn", "let number = self.served.load(Relaxed);", "let number = self.next.load(Relaxed);"),
    ("ticket", "unlock: the numbers cannot run over", "number.wrapping_add(1), Release", "number + 1, Release"),
    ("ticket", "unlock: an addition in one step", "self.served.store(number.wrapping_add(1), Release);", "let _ = number;\n        self.served.fetch_add(1, Release);",
     "nobody else writes this word. Costs a locked instruction"),
    ("ticket", "try_lock: draws a number and does not wait", "let number = self.served.load(Acquire);", "let number = self.next.load(Acquire);"),
    ("ticket", "try_lock: acquires with the wrong word",
     "let number = self.served.load(Acquire);\n        let next = number.wrapping_add(1);\n        self.next\n            .compare_exchange(number, next, Relaxed, Relaxed)",
     "let number = self.served.load(Relaxed);\n        let next = number.wrapping_add(1);\n        self.next\n            .compare_exchange(number, next, Acquire, Relaxed)"),
    ("ticket", "count: the two reads swapped",
     "let served = self.served.load(Acquire);\n        self.next.load(Relaxed).wrapping_sub(served)",
     "let next = self.next.load(Acquire);\n        next.wrapping_sub(self.served.load(Relaxed))"),

    ("mcs", "lock: keeps the one behind from the last time", "unsafe fn lock(&self, place: &Place<M>) {\n        place.next.store(NOBODY, Relaxed);", "unsafe fn lock(&self, place: &Place<M>) {"),
    ("mcs", "lock: does not wait", "while place.waits.load(Acquire) != 0 {", "while false {"),
    ("mcs", "lock: says that it waits when the one before knows it already",
     "place.waits.store(1, Relaxed);\n        // SAFETY: whoever brought it cannot leave the queue before `next` is written.\n        let before = unsafe { Place::<M>::at(before) };\n        before.next.store(place.address(), Release);",
     "// SAFETY: as in the original.\n        let before = unsafe { Place::<M>::at(before) };\n        before.next.store(place.address(), Release);\n        place.waits.store(1, Relaxed);"),
    ("mcs", "lock: says that it waits before it knows whether it has to",
     "place.next.store(NOBODY, Relaxed);\n        let before = self.last.swap(place.address(), AcqRel);\n        if before == NOBODY {\n            return;\n        }\n        place.waits.store(1, Relaxed);",
     "place.next.store(NOBODY, Relaxed);\n        place.waits.store(1, Relaxed);\n        let before = self.last.swap(place.address(), AcqRel);\n        if before == NOBODY {\n            return;\n        }",
     "nobody looks at the word before the place is behind another one"),
    ("mcs", "unlock: empties the queue without looking",
     "if self\n                .last\n                .compare_exchange(own, NOBODY, Release, Relaxed)\n                .is_ok()\n            {",
     "let _ = own;\n            self.last.store(NOBODY, Release);\n            {"),
    ("mcs", "unlock: leaves although somebody has come", "// Somebody has come and is about to write `next`.\n", "return;\n            #[allow(unreachable_code)]\n"),
    ("mcs", "unlock: does not wake the next one", "next.waits.store(0, Release);", "let _ = next;"),
    ("mcs", "unlock: looks for the next one only in the queue",
     "let mut next = place.next.load(Acquire);\n        if next == NOBODY {", "let mut next;\n        {",
     "the exchange fails if somebody is there. Costs a locked instruction each time"),
    ("mcs", "try_lock: keeps the one behind from the last time", "unsafe fn try_lock(&self, place: &Place<M>) -> bool {\n        place.next.store(NOBODY, Relaxed);", "unsafe fn try_lock(&self, place: &Place<M>) -> bool {"),

    ("clh", "lock: does not wait", "while word.load(Acquire) != FREE {", "while false && word.load(Acquire) != FREE {"),
    ("clh", "lock: says that it holds when it is in the queue already",
     "unsafe { at::<M>(own) }.store(HELD, Relaxed);\n        let mut before = self.last.swap(own, AcqRel);",
     "let mut before = self.last.swap(own, AcqRel);\n        // SAFETY: as in the original.\n        unsafe { at::<M>(own) }.store(HELD, Relaxed);"),
    ("clh", "lock: the first one waits for itself", "before = address::<M>(&self.first);", "before = own;"),
    ("clh", "unlock: does nothing", "at::<M>(own).store(FREE, Release);", "let _ = own;"),
    ("clh", "unlock: keeps its own word for the next time", "place.own.write(place.before.read());", ""),
    ("clh", "unlock: frees the word of the one before", "at::<M>(own).store(FREE, Release);", "let _ = own;\n            at::<M>(place.before.read()).store(FREE, Release);"),
    ("clh", "unlock: frees first and changes the words then",
     "place.own.write(place.before.read());\n            at::<M>(own).store(FREE, Release);",
     "at::<M>(own).store(FREE, Release);\n            place.own.write(place.before.read());",
     "nobody else uses the two addresses"),

    ("order", "interrupts that are on do not count", "if interrupts_on {", "if false && interrupts_on {"),
    ("order", "interrupts always count", "if interrupts_on {", "if true || interrupts_on {"),
    ("order", "takes: only the last one counts as held", "store(held | 1 << kind, Relaxed)", "store(1 << kind, Relaxed)"),
    ("order", "takes: does not count as held", "store(held | 1 << kind, Relaxed)", "store(held, Relaxed)"),
    ("order", "takes: counts as held after an error too",
     "for before in bits(held) {\n            self.follows(before, kind)?;",
     "self.held[cpu].store(held | 1 << kind, Relaxed);\n        for before in bits(held) {\n            self.follows(before, kind)?;"),
    ("order", "gave_back: nothing is held any more", "store(held & !(1 << kind), Relaxed)", "store(0 * (held | kind), Relaxed)"),
    ("order", "gave_back: does nothing", "store(held & !(1 << kind), Relaxed)", "store(held | 0 * kind, Relaxed)"),
    ("order", "interrupt: does not count as one", "self.held[cpu].store(1 << INTERRUPT, Relaxed);", "self.held[cpu].store(0, Relaxed);"),
    ("order", "interrupt: what was cut off still counts", "self.held[cpu].store(1 << INTERRUPT, Relaxed);", "self.held[cpu].store(held | 1 << INTERRUPT, Relaxed);",
     "all that is held with interrupts on comes before the interrupt anyway"),
    ("order", "interrupt: what was held is forgotten", "self.held[cpu].store(cut_off.0, Relaxed);", "self.held[cpu].store(0 * cut_off.0, Relaxed);"),
    ("order", "the opposite order counts as known", "self.after[first].load(Relaxed) >> second & 1", "self.after[second].load(Relaxed) >> first & 1"),
    ("order", "a new step is not kept", "word.compare_exchange(known, known | 1 << second, SeqCst, Relaxed)", "word.compare_exchange(known, known, SeqCst, Relaxed)"),
    ("order", "a new step with a read and a write",
     "while let Err(newer) = word.compare_exchange(known, known | 1 << second, SeqCst, Relaxed) {\n            known = newer;\n        }",
     "known |= 1 << second;\n        word.store(known, SeqCst);"),
    ("order", "looks only one step far", "open |= new;", ""),
    ("order", "looks first and keeps the step then",
     "while let Err(newer) = word.compare_exchange(known, known | 1 << second, SeqCst, Relaxed) {\n            known = newer;\n        }\n        let mut reached: usize = 1 << second;\n        let mut open = reached;\n        while open != 0 {\n            let kind = open.trailing_zeros() as usize;\n            open &= open - 1;\n            let new = self.after[kind].load(SeqCst) & !reached;\n            reached |= new;\n            open |= new;\n        }",
     "let mut reached: usize = 1 << second;\n        let mut open = reached;\n        while open != 0 {\n            let kind = open.trailing_zeros() as usize;\n            open &= open - 1;\n            let new = self.after[kind].load(SeqCst) & !reached;\n            reached |= new;\n            open |= new;\n        }\n        while let Err(newer) = word.compare_exchange(known, known | 1 << second, SeqCst, Relaxed) {\n            known = newer;\n        }"),

    ("counter", "add: another part", "let part = &self.parts[cpu];", "let part = &self.parts[cpu / 2];"),
    ("counter", "add_at_once: a read and a write", "self.parts[cpu].fetch_add(value, Relaxed);", "self.add(cpu, value);"),
    ("counter", "sum: one part is missing", "self.parts.iter()", "self.parts[1..].iter()"),

    ("ring", "put: one too many", ") == SLOTS {", ") > SLOTS {"),
    ("ring", "put: one too few", ") == SLOTS {", ") + 1 >= SLOTS {"),
    ("ring", "put: the number before the value",
     "unsafe { self.slots[put % SLOTS].write(value) };\n        self.put.store(put.wrapping_add(1), Release);",
     "self.put.store(put.wrapping_add(1), Release);\n        // SAFETY: as in the original.\n        unsafe { self.slots[put % SLOTS].write(value) };"),
    ("ring", "put: the numbers cannot run over", "put.wrapping_add(1), Release", "put + 1, Release"),
    ("ring", "put: full if the numbers have run over", "put.wrapping_sub(self.taken.load(Acquire)) == SLOTS", "put >= self.taken.load(Acquire).saturating_add(SLOTS)"),
    ("ring", "take: empty if the numbers have run over", "self.put.load(Acquire) == taken", "self.put.load(Acquire) <= taken"),
    ("ring", "take: the number before the value",
     "let value = unsafe { self.slots[taken % SLOTS].read() };\n        self.taken.store(taken.wrapping_add(1), Release);",
     "self.taken.store(taken.wrapping_add(1), Release);\n        // SAFETY: as in the original.\n        let value = unsafe { self.slots[taken % SLOTS].read() };"),
    ("ring", "take: always the first slot", "self.slots[taken % SLOTS]", "self.slots[0 * taken]"),

    ("many_ring", "put: does not look whose turn it is", "if turn == free {", "if turn <= usize::MAX {"),
    ("many_ring", "put: takes the place with a write", "match self.put.compare_exchange(place, next, Relaxed, Relaxed) {",
     "self.put.store(next, Relaxed);\n                match Ok::<usize, usize>(place) {"),
    ("many_ring", "put: full if somebody was faster", "if newer == place {", "if newer <= usize::MAX {"),
    ("many_ring", "put: the turn before the value",
     "unsafe { slot.value.write(value) };\n                        slot.turn.store(free + 1, Release);",
     "slot.turn.store(free + 1, Release);\n                        // SAFETY: as in the original.\n                        unsafe { slot.value.write(value) };"),
    ("many_ring", "put: begins again at the same place", "Err(newer) => place = newer,", "Err(_) => {}",
     "it finds the slot full and reads the number again"),
    ("many_ring", "take: does not look whether it is filled", "!= free + 1 {", "> free + 1 {"),
    ("many_ring", "take: the slot is free for the same round again", "free.wrapping_add(SLOTS), Release", "free, Release"),
    ("many_ring", "take: the turn before the value",
     "let value = unsafe { slot.value.read() };\n        slot.turn.store(free.wrapping_add(SLOTS), Release);",
     "slot.turn.store(free.wrapping_add(SLOTS), Release);\n        // SAFETY: as in the original.\n        let value = unsafe { slot.value.read() };"),
    ("many_ring", "take: the numbers cannot run over", "free.wrapping_add(SLOTS), Release", "free + SLOTS, Release"),

    ("free_list", "put: what comes after is written only once",
     "loop {\n            self.after[thing].store(Self::thing(first), Relaxed);",
     "self.after[thing].store(Self::thing(first), Relaxed);\n        loop {"),
    ("free_list", "put: a write in place of the exchange", "match self.first.compare_exchange(first, next, Release, Relaxed) {",
     "self.first.store(next, Release);\n            match Ok::<usize, usize>(first) {"),
    ("free_list", "put: does not count", "let next = Self::next(first, thing);", "let next = first & !(usize::MAX >> COUNTED) | thing;",
     "before a thing comes back it was taken, and that counts"),
    ("free_list", "take: does not count", "let next = Self::next(first, self.after[thing].load(Relaxed));",
     "let next = first & !(usize::MAX >> COUNTED) | self.after[thing].load(Relaxed);",
     "before a thing comes back it was given back, and that counts"),
    ("free_list", "nobody counts", "(first >> Self::SHIFT).wrapping_add(1)", "first >> Self::SHIFT"),
    ("free_list", "take: a write in place of the exchange", "match self.first.compare_exchange(first, next, Relaxed, Acquire) {",
     "self.first.store(next, Relaxed);\n            match Ok::<usize, usize>(first) {"),
    ("free_list", "take: the last one stays", "if thing == NOTHING {", "if thing == NOTHING || self.after[thing].load(Relaxed) == NOTHING {"),

    ("numbered", "write: no odd number", "self.number.store(number.wrapping_add(1), Relaxed);", ""),
    ("numbered", "write: the old number again", "number.wrapping_add(2), Release", "number, Release"),
    ("numbered", "write: the number stays odd", "number.wrapping_add(2), Release", "number.wrapping_add(1), Release"),
    ("numbered", "write: the fence before the odd number",
     "self.number.store(number.wrapping_add(1), Relaxed);\n        // Who sees one of the new words sees the odd number.\n        M::fence(Release);",
     "M::fence(Release);\n        self.number.store(number.wrapping_add(1), Relaxed);"),
    ("numbered", "write: no fence", "M::fence(Release);", ""),
    ("numbered", "try_read: an odd number will do", "if number % 2 != 0 {", "if false {"),
    ("numbered", "try_read: does not look again", "(self.number.load(Relaxed) == number).then_some(values)", "Some(values)"),
    ("numbered", "try_read: the fence after the second look",
     "M::fence(Acquire);\n        (self.number.load(Relaxed) == number).then_some(values)",
     "let same = self.number.load(Relaxed) == number;\n        M::fence(Acquire);\n        same.then_some(values)"),
    ("numbered", "read: what it gets while somebody writes", "if let Some(values) = self.try_read() {\n                return values;",
     "if let Some(values) = self.try_read() {\n                return values;\n            } else {\n                return core::array::from_fn(|index| self.words[index].load(Relaxed));"),

    ("replaced", "inside: the fence before the word",
     "self.say(cpu, 1);\n        // Either the writer sees that this CPU is inside, or this CPU sees the new address.\n        M::fence(SeqCst);",
     "M::fence(SeqCst);\n        self.say(cpu, 1);"),
    ("replaced", "inside: says nothing when it enters",
     "self.say(cpu, 1);\n        // Either the writer sees that this CPU is inside, or this CPU sees the new address.",
     "self.say(cpu, 0);\n        // Either the writer sees that this CPU is inside, or this CPU sees the new address."),
    ("replaced", "inside: does not say that it leaves", "pub fn leave(&self, cpu: usize) {\n        self.say(cpu, 1);", "pub fn leave(&self, cpu: usize) {\n        self.say(cpu, 0);"),
    ("replaced", "inside: outside after holding nothing", "self.say(cpu, 2);", "self.say(cpu, 1);"),
    ("replaced", "inside: the writer waits for nobody", "while before % 2 != 0 &&", "while false && before % 2 != 0 &&"),
    ("replaced", "inside: the writer waits for those outside", "while before % 2 != 0 &&", "while before % 2 == 0 &&"),
    ("replaced", "inside: the writer waits until each one is outside", "times.load(Acquire) == before {", "times.load(Acquire) % 2 != 0 {",
     "it only waits longer, as long as a reader goes in again each time or stays inside"),
    ("replaced", "inside: the writer leaves out the last CPU", "for times in &self.times {", "for times in &self.times[..CPUS - 1] {"),
    ("replaced", "inside: the address is exchanged after waiting",
     "let old = current.swap(new, SeqCst);\n        for times in &self.times {\n            let before = times.load(SeqCst);\n            while before % 2 != 0 && times.load(Acquire) == before {\n                M::pause();\n            }\n        }\n        old",
     "for times in &self.times {\n            let before = times.load(SeqCst);\n            while before % 2 != 0 && times.load(Acquire) == before {\n                M::pause();\n            }\n        }\n        current.swap(new, SeqCst)"),
    ("replaced", "marks: does not look again after the mark", "if now == address {", "if now == address || now != 0 {"),
    ("replaced", "marks: does not take the mark away", "self.used[cpu].store(0, Release);", "let _ = cpu;"),
    ("replaced", "marks: the writer waits for nobody", "while address == old {", "while false && address == old {"),
    ("replaced", "marks: the writer leaves out the last CPU", "for used in &self.used {", "for used in &self.used[..CPUS - 1] {"),

    ("stock", "take: the page stays in the stock", "self.count.store(left, Relaxed);", ""),
    ("stock", "take: the lowest page", "self.pages[left].read()", "self.pages[0 * left].read()"),
    ("stock", "take: does not ask the common allocator", "if count == 0 {", "if count == 0 && self.count() > 0 {"),
    ("stock", "give: the pages given away stay here too", "count -= MOVED;", "count -= 1;"),
    ("stock", "give: the rest does not move down",
     "unsafe { self.pages[index - MOVED].write(self.pages[index].read()) };", "unsafe { self.pages[index].read() };"),
    ("stock", "give: the page is lost if the stock is full", "count -= MOVED;", "count -= MOVED;\n            self.count.store(count, Relaxed);\n            return;"),
    ("stock", "give: those given back last go away",
     "self.pages[..MOVED]\n                    .iter()\n                    .map(|page| unsafe { page.read() }),\n            );\n            for index in MOVED..ROOM {",
     "self.pages[ROOM - MOVED..]\n                    .iter()\n                    .map(|page| unsafe { page.read() }),\n            );\n            for index in ROOM..ROOM {",
     "only which pages stay near this CPU"),
    ("stock", "empty: the pages stay here too", "self.count.store(0, Relaxed);", ""),
    ("stock", "empty: one page is lost", "self.pages[..count]\n", "self.pages[..count.saturating_sub(1)]\n"),
]


def workers():
    """As many as the container may use processors: its limit is a share of time, not a number of processors."""
    allowed = len(os.sched_getaffinity(0))
    with open("/sys/fs/cgroup/cpu.max") as f:
        quota, period = f.read().split()
    return allowed if quota == "max" else max(1, min(allowed, int(quota) // int(period)))


def copy(source, folder):
    for part in "src", "tests":
        shutil.copytree(os.path.join(source, part), os.path.join(folder, part))
    for part in "Cargo.toml", "Cargo.lock":
        shutil.copy(os.path.join(source, part), folder)


def build(folder, sources):
    """The programs with the tests, by name."""
    # All files, also the unchanged ones: the last mistake may have been in another one.
    for name, text in sources.items():
        with open(os.path.join(folder, "src", name + ".rs"), "w") as f:
            f.write(text)
    command = ["cargo", "test", "--offline", "--no-run", "--tests", "--message-format=json-render-diagnostics"]
    environment = os.environ | {"CARGO_TARGET_DIR": os.path.join(folder, "target")}
    done = subprocess.run(command, cwd=folder, env=environment, capture_output=True, text=True)
    if done.returncode != 0:
        errors = re.findall(r"^error.*(?:\n.*){8}", done.stderr, re.M)
        raise RuntimeError("does not build: " + "\n".join(errors)[:1500])
    said = [json.loads(line) for line in done.stdout.splitlines()]
    return {line["target"]["name"]: line["executable"] for line in said if line.get("executable")}


def limited(folder, program, *arguments):
    """What it says, and how it ended."""
    command = ["sh", "-c", f'ulimit -c 0; ulimit -St {LIMIT}; exec "$0" "$@"', program, *arguments]
    run = subprocess.run(command, cwd=folder, text=True, errors="replace",
                         stdout=subprocess.PIPE, stderr=subprocess.STDOUT)
    return run.stdout, run.returncode


def test(folder, sources, cases, ordinary):
    """Who notices: name and the tests that did not come out as expected."""
    programs = build(folder, sources)
    said, code = limited(folder, programs["explorer"], *cases)
    failed = {}
    for case, memory in re.findall(r"^(\S.*?), (x86|language)\b.*NOT AS EXPECTED", said, re.M):
        failed.setdefault(memory, []).append(case)
    if code == -signal.SIGXCPU:
        raise RuntimeError("the explorer is not done in time")
    if (code != 0) != bool(failed):
        raise RuntimeError(f"the explorer stopped with {code}: {said[-1500:]}")
    if failed:
        if "x86" not in failed:
            return "only the language", failed["language"]
        return "x86" if "language" in failed else "x86, not the language", failed["x86"]
    for name, beginning in ordinary:
        said, code = limited(folder, programs[name], beginning)
        if code != 0:
            return "only an ordinary test", [name + "/" + failed for failed in re.findall(r"^    (\w+)$", said, re.M)] or [name + " does not end"]
    return None


def main():
    wanted = sys.argv[1] if len(sys.argv) > 1 else ""
    chosen = list(enumerate(MISTAKES, 1))
    if part := re.fullmatch(r"(\d+)/(\d+)", wanted):
        chosen = chosen[int(part[1]) - 1::int(part[2])]
    else:
        chosen = [(n, m) for n, m in chosen if wanted in m[0] + ": " + m[1]]
    if not chosen:
        sys.exit("no mistake with this text")
    root = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
    count = collections.Counter()
    by = collections.Counter()
    os.makedirs(os.path.join(root, "build"), exist_ok=True)
    # The repository may change while this runs, so all copies are made from a first one.
    with (tempfile.TemporaryDirectory(prefix="mistakes-", dir=os.path.join(root, "build")) as below,
          concurrent.futures.ThreadPoolExecutor(workers()) as pool):
        first = os.path.join(below, "first")
        os.mkdir(first)
        copy(root, first)
        sources = {}
        for name in CASES:
            with open(os.path.join(first, "src", name + ".rs")) as f:
                sources[name] = f.read()
        wrong = [f"{number} {file}: {name}: the text is there {sources[file].count(right)} times"
                 for number, (file, name, right, *_) in enumerate(MISTAKES, 1) if sources[file].count(right) != 1]
        if wrong:
            sys.exit("\n".join(wrong))
        files = {mistake[0] for _, mistake in chosen}
        failed = test(first, sources, sorted({case for file in files for case in CASES[file]}),
                      sorted({ORDINARY[file] for file in files if file in ORDINARY}))
        if failed:
            sys.exit(f"without a mistake: {failed}")

        free = queue.SimpleQueue()
        for number in range(workers()):
            folder = os.path.join(below, str(number))
            shutil.copytree(first, folder)
            free.put(folder)

        def put_in(mistake):
            file, name, right, wrong, *_ = mistake
            folder = free.get()
            try:
                return test(folder, sources | {file: sources[file].replace(right, wrong)}, CASES[file],
                            [ORDINARY[file]] if file in ORDINARY else [])
            except RuntimeError as error:
                return str(error)
            finally:
                free.put(folder)

        results = pool.map(put_in, [mistake for _, mistake in chosen])
        for (number, (file, name, _, _, *reason)), failed in zip(chosen, results):
            if isinstance(failed, str):
                count["NOT DECIDED"] += 1
                says = "NOT DECIDED: " + failed
            elif failed:
                who, cases = failed
                says = f"{who}: {cases[0]}" + (f" and {len(cases) - 1} more" if len(cases) > 1 else "")
                if reason:
                    count["NOTICED ALTHOUGH WITHOUT EFFECT"] += 1
                    says = f"NOTICED, {says}, but should be without effect: {reason[0]}"
                else:
                    count["noticed"] += 1
                    by[who] += 1
            elif reason:
                count["without effect"] += 1
                says = "without effect: " + reason[0]
            else:
                count["NOT NOTICED"] += 1
                says = "NOT NOTICED"
            print(f"{number:3} {file}: {name}: {says}", flush=True)
    print(f"{len(chosen)} put in: " + ", ".join(f"{n} {what}" for what, n in count.items()))
    print("noticed by: " + ", ".join(f"{who} {n}" for who, n in by.items()))
    sys.exit(count["noticed"] + count["without effect"] != len(chosen))


main()
