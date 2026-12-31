# Mistakes put into the kernel

2026-12-31, commit 65e764c. The mistakes in the locks and structures themselves are in [all-orders.md](all-orders.md). These are in the rest: waking the CPUs, interrupts, exceptions, runs on several CPUs, reports, and how the kernel uses the locks. 92 of them, one at a time in a copy of the kernel. `make kernel-mistakes` does it again and takes 45 minutes.

Without KVM, because a mistake can lead a locked access to any address. Each time as few CPUs as the mistake needs. First the ordinary run, then the five runs that end in a report, then a look at the instructions, until one of them is not as expected.

| Noticed by | Mistakes |
|---|---|
| a try that compares, or what the CPUs say about themselves | 29 |
| a limit in time, because something stood still | 24 |
| an exception that nobody expected, or the machine started again | 9 |
| only a run that ends in a report | 10 |
| only the look at the instructions | 2 |
| only the count from outside: the machine has more CPUs than the kernel found | 1 |
| nobody, because it has no effect here | 14 |
| nobody, and not tried | 3 |

- In a first round, at commit 23bbb87, 14 were noticed by nobody. The tries compared the locks, but not what they stand on: that an interrupt gives back all registers, that each CPU has tables of its own, that ticks and limits end, that a caught exception leaves nothing behind, that a report comes out whole. Five tries and a run that ends in a report were added for that, and one try was changed. 12 of the 14 are noticed now, the other two are 66 and 79.
- A register that an interrupt does not give back can stay unseen for a whole boot: r11 did, with more than 100 tries. The others were noticed by whatever went wrong first. Now a try says which one it was.
- 26 mistakes that depend on the moment were put in two more times. All were noticed each time. Only number 2 can be missed by a boot, not by the look at the instructions.
- **A machine without KVM hides what is about real CPUs.** The caches stay off (1), no waiting while the others start (12, 13), and a message that overtakes the writes before it (29): no run noticed any of these. The first one is seen in the instructions, the other three nowhere.

The numbers are those of `tests/kernel_mistakes.py`. "The start, or the end": the kernel said at its end that something was not as expected, and no single try did. "And 2 more": more notices in the same boot.

## Waking

| | Mistake | CPUs | Noticed by | What it said, or why nobody noticed |
|---|---|---|---|---|
| 1 | first code: the caches stay off | 2 | only the instructions | the first code in the low page |
| 2 | first code: counts without lock | 3 | only a report run | `page-fault`. By chance: each boot can miss it, the instructions do not |
| 3 | first code: does not count | 2 | compared | the start, or the end |
| 4 | first code: draws its number without lock | 3 | only the instructions | the first code in the image |
| 5 | first code: CR0 is not that of the first CPU | 2 | compared | state of a CPU |
| 6 | first code: CR4 is not that of the first CPU | 2 | compared | state of a CPU |
| 7 | first code: pages that are not executable are not turned on | 2 | broke | the machine started again, last line before: the clocks were measured |
| 8 | first code: the stack of the CPU before | 2 | broke | `EXCEPTION cpu=0 vector=13 name=GP error=0x0` |
| 9 | first code: does not look whether there are too many | 9 | broke | the machine started again, last line before: the clocks were measured |
| 10 | low pages: the lowest 2 MiB are missing | 2 | broke | the machine started again, last line before: the clocks were measured |
| 11 | first CPU: no INIT | 2 | counted from outside | the machine has more CPUs |
| 12 | first CPU: does not wait after INIT | 2 | **nobody** | no effect: the time is for real CPUs |
| 13 | first CPU: only one start message | 2 | **nobody** | no effect: the second one is for a CPU that has missed the first |
| 14 | first CPU: does not wait until nobody comes any more | 2 | compared | the start, or the end |
| 15 | CPU that was woken: its data before its segments | 2 | compared | the start, or the end |
| 16 | CPU that was woken: the table of the exceptions is not loaded | 2 | broke | the machine started again, last line before: the clocks were measured |
| 17 | CPU that was woken: its interrupt controller is not started | 2 | broke | `EXCEPTION cpu=1 vector=13 name=GP error=0x0` |
| 18 | CPU that was woken: does not try its timer | 2 | compared | the start, or the end |
| 19 | CPU that was woken: does not wait for those before it | 3 | **nobody** | no effect: nobody uses the numbers before the first CPU has seen that nothing changes any more |

## Interrupt controller

| | Mistake | CPUs | Noticed by | What it said, or why nobody noticed |
|---|---|---|---|---|
| 20 | end of an interrupt is not said to the controller | 2 | stood still | limit of the boot, last line before: `CPUS 2 arrived=2 numbered=2` |
| 21 | the same, only for the call of another CPU | 2 | stood still | `run=take_part waits_for=back` |
| 22 | the controller is not turned on | 2 | stood still | limit of the boot, last line before: the clocks were measured |
| 23 | the old controller is not touched | 2 | **nobody** | no effect: the firmware has masked all 16 lines, read at the start and at the end of a boot. Two of them were asking |
| 24 | timer: a count of 0 for a time that is over | 2 | stood still | `run=registers waits_for=back`. In three boots of three, but not at the same place |
| 25 | timer: does not note that it came | 2 | stood still | limit of the boot, last line before: the clocks were measured |
| 26 | timer: not set again | 2 | stood still | limit of the boot, last line before: `TABLES cpus=2` |
| 27 | timer: the next one can come after the end of the time | 2 | **nobody** | no effect: each one looks at the end of the time, so that is noticed one tick later at most |
| 28 | timer: does not look at the end of the time | 2 | only a report run | `too-long` |
| 29 | message: does not wait for the writes before it | 2 | **nobody** | no effect: the message goes through locked instructions of the emulator. On a real CPU the write can be later than the message |
| 30 | call of one CPU: calls all others | 3 | **nobody** | no effect: whoever is not meant looks and goes back to its halt |
| 77 | stopping the others: the NMI goes to all at once, also to those that are too many | 9 | only a report run | `page-fault` |

## Data of a CPU

| | Mistake | CPUs | Noticed by | What it said, or why nobody noticed |
|---|---|---|---|---|
| 31 | halt: sti and hlt apart | 2 | stood still | `run=halt waits_for=nothing`, and 1 more |
| 32 | halt: looks with interrupts on | 2 | stood still | `run=halt waits_for=nothing`, and 1 more |
| 33 | halt: interrupts stay off | 2 | stood still | limit of the boot, last line before: the clocks were measured |
| 34 | data of two CPUs in one page | 2 | **nobody** | no effect: only slower |

## Runs on several CPUs

| | Mistake | CPUs | Noticed by | What it said, or why nobody noticed |
|---|---|---|---|---|
| 35 | call for a run: how many are ready is not set back | 2 | stood still | `run=take_part waits_for=start`, and 1 more |
| 36 | call for a run: how many are back is not set back | 2 | stood still | `run=take_part waits_for=back` |
| 37 | call for a run: calls first and says for what afterwards | 2 | **nobody** | not tried: the message would have to arrive and the other CPU to look and halt again before the next instruction |
| 38 | call for a run: the first CPU has no limit in time | 2 | stood still | limit of the boot, last line before: `TABLES cpus=2` |
| 39 | call for a run: does not wait until all are back | 2 | compared | `TAKE_PART runs=5 wrong=1`, and 1 more, broke too |
| 40 | called CPU: does not wait until all are ready | 2 | compared | `TAKE_PART runs=4 wrong=1` |
| 41 | called CPU: is back before it has begun | 2 | broke | `EXCEPTION cpu=0 vector=14 name=PF error=0x0`. In three boots of three, but not at the same place |
| 42 | called CPU: says with a read and a write that it is back | 2 | stood still | `run=two_words waits_for=back`. In three boots of three, each time in another run |
| 43 | CPU that waits for calls: stays called | 2 | stood still | `run=take_part waits_for=back`, and 1 more |
| 44 | CPU that waits for calls: no limit in time | 2 | stood still | `run=ticks_end waits_for=back` |
| 45 | CPU that waits for calls: the limit in time stays | 2 | stood still | `run=short waits_for=nothing` |
| 46 | ticks: the ticks go on | 2 | broke | `EXCEPTION cpu=0 vector=14 name=PF error=0x0`, and 1 more |
| 47 | ticks: interrupts on while it ends | 2 | **nobody** | no effect: an interrupt between the two steps sets the timer to the same time |
| 48 | meeting: opens the next round before it is empty | 3 | stood still | `run=beginnings waits_for=meeting`, and 1 more |
| 49 | meeting: the time is written after the round | 3 | compared | `BEGIN`, and 1 more |
| 50 | meeting: each takes the time by itself | 3 | compared | `BEGIN`, and 1 more |
| 51 | meeting: arrives with a read and a write | 3 | stood still | `run=beginnings waits_for=meeting`, and 1 more |

## Exceptions

| | Mistake | CPUs | Noticed by | What it said, or why nobody noticed |
|---|---|---|---|---|
| 52 | interrupt: rax not kept | 2 | compared | `REGISTERS lost=1 rax`, and 18 more, broke too |
| 53 | interrupt: rcx not kept | 2 | compared | `REGISTERS lost=1 rcx`, and 2 more, stood still too |
| 54 | interrupt: rdx not kept | 2 | compared | `REGISTERS lost=1 rdx`, and 16 more, broke too |
| 55 | interrupt: rsi not kept | 2 | compared | `REGISTERS lost=1 rsi`, and 1 more, broke too |
| 56 | interrupt: rdi not kept | 2 | compared | `REGISTERS lost=1 rdi`, and 1 more, broke too |
| 57 | interrupt: r8 not kept | 2 | compared | `REGISTERS lost=1 r8`, and 1 more, broke too |
| 58 | interrupt: r9 not kept | 2 | compared | `REGISTERS lost=1 r9`, and 1 more, broke too |
| 59 | interrupt: r10 not kept | 2 | compared | `REGISTERS lost=1 r10`, and 1 more, broke too |
| 60 | interrupt: r11 not kept | 2 | compared | `REGISTERS lost=1 r11` |
| 61 | interrupt: no cld | 2 | **nobody** | no effect: nobody ever sets the flag |
| 62 | gates: interrupts stay on in the handler | 2 | compared | `TICKS late=0 interrupts_on=6` |
| 63 | double fault on the stack that ran over | 2 | only a report run | `overflow` |
| 64 | NMI on the stack of what it cuts off | 3 | **nobody** | no effect: every CPU that gets one has a good stack at that moment |
| 65 | entry: does not count the report | 3 | compared | `CAUGHT` |
| 66 | entry: an NMI before the count stops the CPU | 3 | **nobody** | not tried: the NMI would have to come in the first four instructions of an exception, before it has counted |

## Segments

| | Mistake | CPUs | Noticed by | What it said, or why nobody noticed |
|---|---|---|---|---|
| 67 | the segments of the first CPU for all | 2 | compared | `TABLES`, and 1 more |
| 68 | the stacks for exceptions of the first CPU for all | 3 | compared | `TABLES` |
| 69 | no stack for the double fault | 2 | compared | `TABLES` |

## Start

| | Mistake | CPUs | Noticed by | What it said, or why nobody noticed |
|---|---|---|---|---|
| 70 | the guard pages stay | 2 | compared | `CAUGHT` |
| 71 | the guard pages are taken out when all CPUs run | 2 | **nobody** | no effect: no CPU has used one of these pages before, so none remembers where it was |

## Catching an exception

| | Mistake | CPUs | Noticed by | What it said, or why nobody noticed |
|---|---|---|---|---|
| 72 | the exception still counts as a report | 2 | compared | `CAUGHT` |
| 73 | interrupts stay off after an exception | 2 | compared | `CAUGHT` |
| 74 | r14 and r15 swapped | 2 | broke | `EXCEPTION cpu=1 vector=13 name=GP error=0x0` |
| 75 | the way back stays | 2 | stood still | `run=pages waits_for=nothing` |

## Reports

| | Mistake | CPUs | Noticed by | What it said, or why nobody noticed |
|---|---|---|---|---|
| 76 | the others are not stopped | 3 | only a report run | `page-fault` |
| 78 | does not wait until the others have stopped | 3 | only a report run | `slow-report` |
| 79 | two can be the one that reports | 3 | **nobody** | not tried: both would have to look before one of them has written, a few instructions after each other |
| 80 | an NMI stops a CPU in the middle of its report | 3 | only a report run | `slow-report` |
| 81 | says that its report is whole before it is written | 3 | only a report run | `slow-report` |
| 82 | leaves out the reports of the others | 3 | only a report run | `reports` |
| 83 | report after a limit in time: names the wrong number of CPUs that are back | 2 | only a report run | `too-long` |

## Locks and interrupts

| | Mistake | CPUs | Noticed by | What it said, or why nobody noticed |
|---|---|---|---|---|
| 84 | lock with interrupts on while waiting | 2 | stood still | limit of the boot, last line before: `INTERRUPT lock=exchange interrupts=on cpus=2` |
| 85 | interrupts on before the lock is given back | 2 | stood still | limit of the boot, last line before: `INTERRUPT lock=ticket interrupts=off_while_waiting cpus=2` |
| 86 | the code and its interrupt use the same place | 2 | **nobody** | no effect: interrupts are off as long as the code uses it |

## Page allocator

| | Mistake | CPUs | Noticed by | What it said, or why nobody noticed |
|---|---|---|---|---|
| 87 | allocator: no lock | 2 | compared | `PAGES lock=exchange`, and 6 more, broke too |
| 88 | allocator: the lock is given back before the request | 2 | compared | `PAGES lock=exchange`, and 6 more, broke too |
| 89 | allocator: all CPUs use one place | 2 | stood still | `run=pages waits_for=nothing`, and 1 more |

## Stock of pages

| | Mistake | CPUs | Noticed by | What it said, or why nobody noticed |
|---|---|---|---|---|
| 90 | stock: interrupts on while the code takes a page | 2 | stood still | limit of the boot, last line before: `STOCK stacks=one cpus=1` |
| 91 | stock: interrupts on while the code gives a page back | 2 | stood still | limit of the boot, last line before: `STOCK stacks=one cpus=1` |

## Tries

| | Mistake | CPUs | Noticed by | What it said, or why nobody noticed |
|---|---|---|---|---|
| 92 | words of different CPUs are not kept apart | 2 | **nobody** | no effect: only slower |
