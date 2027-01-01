#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-2.0-or-later
"""Boots the runs that take times, and joins them.

    tools/measure.py [boots] [CPUs]            the run `measure`, 10 boots with 8 CPUs if not said otherwise
    tools/measure.py shared [boots] [real CPUs]  the run `measure-shared`, 3 boots with 8 CPUs on 4 real ones

Runs on the host, with KVM. Writes build/measure/<run>-<boot>.log and joins them with tools/join.py.
Before and after each boot it reads how much time the machine underneath this computer has taken away (steal, in
percent of the time in which the CPUs had something to do) and how much else was running (load), and writes both
into the log, with the commit that was built. A boot with more than MOST_STEAL percent is not used: it is kept as
<run>-<boot>-left-out-<n>.log and made again, at most REPEATS times.
PAUSE seconds between boots, 30 if not set. BOOT_LOCK can name a file that is locked during each boot, if
other things start virtual machines too.
"""
import contextlib
import fcntl
import os
import pathlib
import subprocess
import sys
import time

MOST_STEAL = 5.0
REPEATS = 3
LIMIT = "60"

ROOT = pathlib.Path(__file__).resolve().parent.parent
LOGS = ROOT / "build/measure"


def times():
    """The time in which the CPUs of this computer had something to do, and how much of it was stolen."""
    fields = [int(field) for field in open("/proc/stat").readline().split()[1:9]]
    nothing_to_do = fields[3] + fields[4]
    return sum(fields) - nothing_to_do, fields[7]


def commit():
    """What is built, with -dirty if it is not exactly that."""
    git = ["git", "-C", ROOT]
    name = subprocess.run([*git, "rev-parse", "--short", "HEAD"], capture_output=True, text=True, check=True)
    changed = subprocess.run([*git, "status", "--porcelain"], capture_output=True, text=True, check=True)
    return name.stdout.strip() + ("-dirty" if changed.stdout.strip() else "")


def boot(run, cpus, environment):
    """Returns the log, whether the kernel was content, and how much time was stolen, in percent."""
    lock = os.environ.get("BOOT_LOCK")
    with open(lock, "a") if lock else contextlib.nullcontext() as file:
        if file:
            fcntl.flock(file, fcntl.LOCK_EX)
        load, (busy_before, stolen_before) = os.getloadavg()[0], times()
        result = subprocess.run([ROOT / "tools/boot.sh", "kvm", str(cpus), run], env=environment, text=True,
                                errors="replace", stdout=subprocess.PIPE, stderr=subprocess.STDOUT)
        busy_after, stolen_after = times()
    steal = 100 * (stolen_after - stolen_before) / max(busy_after - busy_before, 1)
    server = f"SERVER steal={steal:.2f} load_before={load:.2f} load_after={os.getloadavg()[0]:.2f}"
    return f"{result.stdout}\n{server}\n", result.returncode == 0, steal


def main(run, boots, cpus, real_cpus):
    environment = dict(os.environ, BUILD="no", BOOT_LIMIT=LIMIT)
    if real_cpus:
        environment["BOOT_REAL_CPUS"] = str(real_cpus)
    subprocess.run([ROOT / "tools/boot.sh", "kvm", str(cpus), run], env=dict(environment, BUILD="only"), check=True)
    built = commit()
    LOGS.mkdir(parents=True, exist_ok=True)
    name = f"{run}-{real_cpus}" if real_cpus else run
    for old in LOGS.glob(f"{name}-[0-9]*.log"):
        old.unlink()
    logs, first = [], True
    for number in range(1, boots + 1):
        for repeat in range(REPEATS + 1):
            if not first:
                time.sleep(float(os.environ.get("PAUSE", 30)))
            first = False
            begin = time.monotonic()
            text, good, steal = boot(run, cpus, environment)
            used = steal <= MOST_STEAL
            log = LOGS / (f"{name}-{number:02}.log" if used else f"{name}-{number:02}-left-out-{repeat + 1}.log")
            log.write_text(f"{text}COMMIT {built}\nLEFT_OUT {repeat if used else repeat + 1}\n")
            print(f"boot {number}: {time.monotonic() - begin:.0f} s, steal {steal:.2f} %"
                  f"{'' if used else ', not used'}{'' if good else ', NOT GOOD'}", flush=True)
            if used:
                logs.append(log)
                break
        else:
            sys.exit(f"boot {number}: more than {MOST_STEAL} % stolen {REPEATS + 1} times")
    print(flush=True)
    sys.exit(subprocess.run([ROOT / "tools/join.py", *logs]).returncode)


arguments = sys.argv[1:]
if arguments and not (arguments[0] == "shared" or arguments[0].isdigit()):
    sys.exit(__doc__)
if arguments[:1] == ["shared"]:
    boots, real = (*map(int, arguments[1:]), *(3, 4)[len(arguments) - 1:])
    main("measure-shared", boots, 8, real)
else:
    boots, cpus = (*map(int, arguments), *(10, 8)[len(arguments):])
    main("measure", boots, cpus, None)
