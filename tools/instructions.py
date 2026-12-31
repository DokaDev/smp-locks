#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-2.0-or-later
"""Which instructions the operations of the library become in the finished kernel.

Builds the kernel with a function for each operation and each order, and reads its assembly. Exit status 0 if
every operation is the instructions that are listed here. Runs on the host, needs no machine.
"""
import pathlib
import re
import subprocess
import sys

ROOT = pathlib.Path(__file__).resolve().parent.parent
TARGET = "build/kernel/target"
KERNEL = f"{TARGET}/x86_64-unknown-none/release/kernel"

# What touches memory or the order of accesses. Moves between registers and the return are left out.
EXPECTED = {
    "load": ["mov"],
    "store_relaxed": ["mov"],
    "store_release": ["mov"],
    "store_seqcst": ["xchg"],
    "swap": ["xchg"],
    "compare_exchange": ["lock cmpxchg"],
    "fetch_add": ["lock xadd"],
    "fence_acquire": [],
    "fence_release": [],
    "fence_acqrel": [],
    # On the stack, with 0. Any locked instruction is a full fence, and this compiler takes it instead of mfence.
    "fence_seqcst": ["lock or"],
    "pause": ["pause"],
    "plain_read": ["mov"],
    "plain_write": ["mov"],
    # A read and a write in the library. One instruction is not cut in two by an interrupt.
    "counter_add": ["add"],
    "counter_at_once": ["lock add"],
}


def dev(*command):
    done = subprocess.run([ROOT / "dev", *command], stdout=subprocess.PIPE, text=True, check=True)
    return done.stdout


def functions(listing):
    """Name and instructions of each function in the output of objdump."""
    found, current = {}, None
    for line in listing.splitlines():
        if start := re.fullmatch(r"[0-9a-f]+ <(.+)>:", line):
            current = found.setdefault(start[1], [])
        elif current is not None and (step := re.fullmatch(r"\s*[0-9a-f]+:\s+(\S.*?)\s*", line)):
            current.append(step[1])
    return found


def is_relevant(instruction):
    if instruction.startswith(("ret", "nop", "int3", "ud2", "xchg   ax,ax", "cs nop", "data16")):
        return False
    return "[" in instruction or not instruction.startswith("mov")


def name(instruction):
    words = instruction.split()
    return " ".join(words[:2]) if words[0] == "lock" else words[0]


def main():
    dev("sh", "-c", f"cd kernel && cargo build --release --features instructions --target-dir /work/{TARGET}")
    listing = dev("objdump", "-d", "-M", "intel", "--no-show-raw-insn", KERNEL)
    found = {function.removeprefix("op_"): steps for function, steps in functions(listing).items()
             if function.startswith("op_")}
    if not found:
        sys.exit("instructions.py: no operation found in the kernel")
    good = True
    for operation, steps in sorted(found.items()):
        expected = [steps for start, steps in EXPECTED.items() if operation.startswith(start)]
        relevant = [name(step) for step in steps if is_relevant(step)]
        same = expected == [relevant]
        good &= same
        print(f"{operation:28} {', '.join(relevant) or 'none':16} {'ok' if same else 'NOT_EXPECTED ' + str(steps)}")
    missing = [start for start in EXPECTED if not any(operation.startswith(start) for operation in found)]
    if missing:
        sys.exit(f"instructions.py: not found: {', '.join(missing)}")
    sys.exit(not good)


if __name__ == "__main__":
    main()
