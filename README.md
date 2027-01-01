# smp-locks

Research notes: several CPUs use the same memory at the same time. What breaks without an agreement, which locks there are, and what goes without one, x86_64.

2026-12-31: tried in [all orders](docs/all-orders.md) and in the kernel, [measured](docs/measurements.md), and [mistakes](docs/mistakes.md) put in to see what notices them.

## Questions

- Two CPUs change the same number, or the same few words, and know nothing of each other. What comes out, and how often is it wrong?
- In which order does one CPU see what another one has written? What does the CPU promise, what does the compiler promise, and which of the two is noticed first if a promise is taken for granted that nobody made?
- Which lock: one word that everybody tries to set, numbers drawn in turn, or a queue in which each one waits at a place of its own? What does each take if nobody else wants it, and what if 8 CPUs do?
- Who gets it next? Can one CPU be left out for good?
- The CPU that holds the lock is taken away for a while, by an interrupt or by the machine underneath. Who has to wait then, and how long?
- An interrupt wants a lock that the code it has cut off already holds. Two CPUs take two locks in different orders. How does a kernel notice before it stands still, and what does noticing take?
- When does it go without a lock: a counter, a ring from one CPU to another, a list of free things, a few words that are read often and written seldom?
- One CPU takes something out of a list while another one is still reading it. When may its memory be used again?
- Things that every CPU has for itself: how much is saved, and what gets lost or stays behind?
- Two CPUs use different words that happen to lie next to each other. How much does that cost?

Not looked at: which task runs on which CPU, telling other CPUs that a page is no longer mapped, sleeping instead of waiting, more than one memory node, other architectures.

## Known before the start

- From [hardware-discovery](https://github.com/DokaDev/hardware-discovery): one message to all other CPUs starts exactly those that are there, no table is needed. The last one has reported 10.3 to 11.4 ms later. Counts have to be cleared before that message.
- From [context-switching](https://github.com/DokaDev/context-switching): even on one CPU an addition in memory is wrong if a task is cut off in the middle of it, at 3 of 9 places. Four tasks that wait in a loop for one lock: cut off at once, only the first one ever had it.
- From [page-allocators](https://github.com/DokaDev/page-allocators): the buddy system hands out 1 to 512 pages in about 50 ns, on one CPU. It has no lock.
- From [uefi-elf-loader](https://github.com/DokaDev/uefi-elf-loader/blob/main/docs/boot-info.md): only one CPU runs when the kernel starts. The memory below 1 MiB, where the others have to begin, is in the memory map.

What is to be tried and how: [plan.md](docs/plan.md).

## From reading

- x86 lets a CPU read another word before its own write has reached the memory, and nothing else of that kind. The rules of the language allow much more, in one rare case less, and the compiler may use it: [memory-order.md](docs/memory-order.md).
- Of ten kernels six let anybody have the lock next, three keep the order of arrival, one lies between. Of the nine that were looked at for it five have a stock of free pages for each CPU: [existing-kernels.md](docs/existing-kernels.md).
- A lock with an order suffers if a CPU that waits for it can be taken away. The paper that describes MCS says so itself, in 1991, and recommends growing pauses for that case: [papers.md](docs/papers.md).

## From trying

The same source of the locks and structures runs in the kernel and in an ordinary program that goes through all orders of steps: [all-orders.md](docs/all-orders.md). With 2 to 4 CPUs, depending on the case, and a few rounds the locks and structures are right in all of them. 114 mistakes were put into the library, one at a time: 100 were noticed, the other 14 change nothing for the caller. 4 of the 100 cannot be seen on x86 as long as the compiler leaves the order alone.

In the kernel at commit 23bbb87, with KVM: 13 boots, 4 each with 2, 4 and 8 CPUs and one with 3. A boot with 8 also makes the tries for fewer.

| Without an agreement | What came out |
|---|---|
| each CPU reads a number, adds 1, writes it back | 39 to 51 % of the additions lost with 2 CPUs, 80 to 82 % with 8 |
| the same as one instruction, without `lock` | 32 to 49 % and 71 to 82 % |
| each of two CPUs writes a word and then reads that of the other | both read the old one in 30 to 42 % of the rounds. With a fence or an exchange never |
| two locks, taken in different orders | they stood still in 198 to 200 of 200 rounds. Whoever got no lock for 0.1 ms gave up |
| an interrupt takes the lock that the code below it holds | it waits for itself, with one CPU in 95 to 97 % of the ticks |
| a free list that compares only the address | wrong in 19 or 20 of 20 rounds, a thing is handed out twice or is lost |
| four words are exchanged, and the old ones used again at once | 0.2 to 43 % of the reads got a mixture |
| the page allocator without a lock, in 7 other boots without KVM | wrong in each of 4000 rounds. The allocator itself noticed 88 % or more of them |

With an agreement each of these was right in every boot, with 1, 2, 3, 4 and 8 CPUs.

- One CPU is stopped for 0.3 ms while it **waits**. With ticket, MCS and CLH the others had to wait for it in 94 to 100 % of the cases, with the three locks without an order in 1 to 20 %. If it is stopped while it **holds** the lock, everybody waits with any lock.
- Two locks in different orders are noticed before anybody stands still, if each lock is a step in a graph and a circle is looked for: 200 of 200 rounds, and never without a circle. It also notices if the two orders come one after the other and nobody would have stood still.
- With 8 CPUs a stock of pages for each CPU with one stack still goes to the lock 16,016 times in 527,974 requests, with two stacks 24 times. A CPU that takes and gives two in turn at the edge goes there in half of its requests with one stack, never with two.
- What lies in a stock is missing for the others: with 8 CPUs one of them got 912 of 1024 pages with one stack and 800 with two, until the other stocks were emptied.
- Tries in which CPUs have to meet need clocks that agree. Here they differ by some hundred steps, once by 23,200. With one clock moved by that much on purpose, the tries for the order of writes and reads all ended as expected, although nearly no round had met: both read the old word once in 51,200 rounds. Now the clocks are compared before and after each 1024 rounds, and rounds in which one moved do not count. Before that the 30 to 42 % above were 0.4 to 17 %.
- 92 mistakes put into the kernel's own part, one at a time: 75 were noticed, 14 have no effect here, 3 were not tried ([mistakes.md](docs/mistakes.md)). In a first round 14 were noticed by nobody, among them a register that the interrupt did not give back and a report that was cut off. The tries had compared the locks, not what they stand on.
- With 9 CPUs, without KVM, all reports of a fault were lost at first. The message that stops the others also went to a CPU that had no exception table yet.

## Measurements

KVM on an AMD CPU, 8 CPUs of a virtual machine that runs in another one. Medians of ten boots, for the last two columns of five others. All numbers, their spread and how they were taken: [measurements.md](docs/measurements.md).

| Lock | Nobody else wants it | 8 CPUs, short work, one turn | Smallest share, long work inside | The same on 4 real CPUs, short work | Smallest share there |
|---|---|---|---|---|---|
| exchange | 2 ns | 71 ns | 0 % | 88 ns | 51 % |
| read, then exchange | 2 ns | 111 ns | 0 % | 69 ns | 39 % |
| growing pauses | 2 ns | 36 ns | 0 % | 32 ns | 7 % |
| ticket | 1.9 ns | 184 ns | 99 % | 12 µs | 16 % |
| MCS | 3.8 ns | 61 ns | 99 % | 7.8 µs | 12 % |
| CLH | 2 ns | 58 ns | 99 % | 4.4 µs | 5 % |

- 100 % is an equal share. Long work is 1 µs behind the lock, short work one addition.
- No lock is good at everything. Three give everyone the same as long as each CPU has a real one. The same three take 13 to 130 times as long when there are fewer real CPUs, and are not even fair then.
- Interrupts off only while the lock is held, not while waiting for it: with 8 CPUs 99 of 100 times are below 0.85 µs instead of 33 to 70 µs. That costs no turns beyond the spread of the boots.

| 8 CPUs together, one of them | With one lock or one word | Without that |
|---|---|---|
| addition to a counter | 14 ns | a part for each CPU: 0.27 ns |
| the same, but the parts of all CPUs in one line of the cache | | 6.1 ns |
| read of four words that are written every 10 µs | 57 to 104 ns | 1.8 to 1.9 ns, three ways |
| page taken and given back, one at a time | 206 to 491 ns | a stock for each CPU: 6.6 to 7.1 ns |
| the same, 24 at a time | 183 to 461 ns | one stack 55 ns, two 0.64 ns |

Conclusion for a kernel that may run in a virtual machine:

- Growing pauses, with little work behind the lock. With 4 real CPUs for 8 the three with an order take more than 100 times as long as it does if the work is short, and 7 to 38 times if it is long.
- It does not protect a CPU from being left out. With 8 real CPUs and short work nobody was, with 4 real ones the smallest share was 0 to 36 % in half a second.
- Where all CPUs want the same thing often, a part for each of them. With 8 real CPUs that made a counter 51 times faster and one page at a time 31 times, against 5 times between the slowest and the fastest lock. For 24 pages at a time one stack is not enough, it made them 3 times faster. With fewer real CPUs it was not measured.

## Open

- What it is like without a virtual machine: the times, how long to wait while the other CPUs start, and whether a message can overtake the writes before it. How close two CPUs lie together in the real one was not known, and probably changed.
- A lock that keeps the order and lets go of those who are not running. Queues that can be left were not built.
- Sleeping instead of waiting, and when to change from one to the other.
- Why the clock of one CPU was about 6 µs behind that of the first one at the end of one boot of 20. Likely the first one was ahead for a moment: with KVM a clock can be set too far ahead when its CPU goes on after a halt or after printing, and the next such time can take that back ([clocks.md of smp-scheduling](https://github.com/DokaDev/smp-scheduling/blob/main/docs/clocks.md)). In the comparisons right before and after it, with other CPUs, the first one was not ahead. The case itself was not tried again.
- By the standard, worked out by hand and not run, two CPUs that each read the sum of the counter and then add can both see the addition of the other. x86 does not do it. How to write it so that the standard forbids it too, at the same price, was not looked for.
- More than 8 CPUs were only started, not measured.
- Growing pauses with interrupts on while waiting, and a part for each CPU with fewer real CPUs, were not measured.

## To repeat

Needs podman and make, and the submodules: `git submodule update --init`. `make check` runs the tests and builds every run of the kernel, `make boot` starts them in QEMU, `tools/boot.sh tcg 4` does it without KVM. `make -j3 mistakes` puts the mistakes into the library, `make kernel-mistakes` those into the kernel. `tools/measure.py` takes the times.

GPL-2.0-or-later.
