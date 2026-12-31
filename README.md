# two-at-once

Research notes: several CPUs use the same memory at the same time. What breaks without an agreement, which locks there are, and what goes without one, x86_64.

2026-12-31: tried in [all orders](docs/all-orders.md) and in the kernel, and [measured](docs/measurements.md). Which mistakes in the kernel's own part would be noticed is not finished.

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

- From [who-is-there](https://github.com/DokaDev/who-is-there): one message to all other CPUs starts exactly those that are there, no table is needed. The last one has reported 10.3 to 11.4 ms later. Counts have to be cleared before that message.
- From [whose-turn-is-it](https://github.com/DokaDev/whose-turn-is-it): even on one CPU an addition in memory is wrong if a task is cut off in the middle of it, at 3 of 9 places. Four tasks that wait in a loop for one lock: cut off at once, only the first one ever had it.
- From [which-page-next](https://github.com/DokaDev/which-page-next): the buddy system hands out 1 to 512 pages in about 50 ns, on one CPU. It has no lock.
- From [first-light](https://github.com/DokaDev/first-light/blob/main/docs/boot-info.md): only one CPU runs when the kernel starts. The memory below 1 MiB, where the others have to begin, is in the memory map.

What is to be tried and how: [plan.md](docs/plan.md).

## From reading

- x86 lets a CPU read another word before its own write has reached the memory, and nothing else of that kind. The rules of the language allow much more, and the compiler may use it: [memory-order.md](docs/memory-order.md).
- Of ten kernels six let anybody have the lock next, three keep the order of arrival, one lies between. Five have a stock of free pages for each CPU: [existing-kernels.md](docs/existing-kernels.md).
- A lock with an order suffers if a CPU that waits for it can be taken away. The paper that describes MCS says so itself, in 1991, and recommends growing pauses for that case: [papers.md](docs/papers.md).

## From trying

The same source of the locks and structures runs in the kernel and in an ordinary program that goes through all orders of steps: [all-orders.md](docs/all-orders.md). With 2 to 4 CPUs and a few rounds the locks and structures are right in all of them. 114 mistakes were put into the library, one at a time: 100 were noticed, the other 14 change nothing for the caller. 4 of the 100 cannot be seen on x86 as long as the compiler leaves the order alone.

In the kernel, with KVM. Ranges are over the boots made while it was written:

| Without an agreement | What came out |
|---|---|
| each CPU reads a number, adds 1, writes it back | 39 to 50 % of the additions lost with 2 CPUs, 79 to 83 % with 8 |
| the same as one instruction, without `lock` | 24 to 49 % and 65 to 82 % |
| each of two CPUs writes a word and then reads that of the other | both read the old one in 0.4 to 17 % of the rounds. With a fence or an exchange never |
| two locks, taken in different orders | 2 to 4 CPUs stood still in 187 to 200 of 200 rounds |
| an interrupt takes the lock that the code below it holds | it waits for itself, with one CPU in nearly every tick |
| a free list that compares only the address | wrong in 17 to 20 of 20 rounds, a thing is handed out twice or is lost |
| four words are exchanged, and the old ones used again at once | 0.1 to 31 % of the reads got a mixture |
| the page allocator without a lock, without KVM | wrong in each of 4000 rounds. The allocator itself noticed 88 % or more of them |

With an agreement each of these was right in every boot, with 1 to 8 CPUs.

- One CPU is stopped for 0.3 ms while it **waits**. With ticket, MCS and CLH the others had to wait for it in 94 to 100 % of the cases, with the three locks without an order in 1 to 17 %. If it is stopped while it **holds** the lock, everybody waits with any lock.
- Two locks in different orders are noticed before anybody stands still, if each lock is a step in a graph and a circle is looked for: 200 of 200 rounds, and never without a circle. It also notices if the two orders come one after the other and nobody would have stood still.
- A stock of pages for each CPU with one stack still goes to the lock 16,016 times in 527,974 requests, with two stacks 24 times. A CPU that takes and gives two in turn at the edge goes there in half of its requests with one stack, never with two.
- What lies in a stock is missing for the others: of 1024 pages one CPU got 912 with one stack and 800 with two, until the other stocks were emptied.
- With more than 8 CPUs all reports of a fault were lost at first. The message that stops the others also went to CPUs that had no exception table yet.

## Measurements

KVM on an AMD CPU, 8 CPUs of a virtual machine that runs in another one. Ten boots, all numbers and how they were taken: [measurements.md](docs/measurements.md).

| Lock | Nobody else wants it | 8 CPUs, short work, one turn | Smallest share, long work inside | The same 8 CPUs on 4 real ones, short work |
|---|---|---|---|---|
| exchange | 2 ns | 71 ns | 0 % | 88 ns |
| read, then exchange | 2 ns | 111 ns | 0 % | 69 ns |
| growing pauses | 2 ns | 36 ns | 0 % | 32 ns |
| ticket | 1.9 ns | 184 ns | 99 % | 12 µs |
| MCS | 3.8 ns | 61 ns | 99 % | 7.8 µs |
| CLH | 2 ns | 58 ns | 99 % | 4.4 µs |

- 100 % is an equal share. Long work is 1 µs behind the lock, short work one addition.
- No lock is good at everything. The three that give everyone the same are the three that stand still when a CPU is taken away.
- Interrupts off only while the lock is held, not while waiting for it: 99 of 100 times are below 0.8 µs instead of 33 to 70 µs, and there are not fewer turns.

| 8 CPUs together, one of them | With one lock or one word | With something for each CPU |
|---|---|---|
| addition to a counter | 14 ns | 0.27 ns |
| the same, but the words of all CPUs in one line of the cache | | 6.1 ns |
| read of four words that are written every 10 µs | 57 to 104 ns | 1.8 to 1.9 ns, without a lock |
| page taken and given back, one at a time | 206 to 491 ns | 6.6 to 7.1 ns |
| the same, 24 at a time | 183 to 461 ns | 55 ns with one stack, 0.64 ns with two |

Conclusion for a kernel that may run in a virtual machine: growing pauses, with little work behind the lock, because with much of it a CPU can be left out. And where all CPUs want the same thing often, a part for each of them. That saves far more than any choice of the lock.

## Open

- What it is like without a virtual machine. How close two CPUs lie together in the real one was not known, and probably changed.
- A lock that keeps the order and lets go of those who are not running. Queues that can be left were not built.
- Sleeping instead of waiting, and when to change from one to the other.
- Why the clock of one CPU was about 6 µs behind that of another one at the end of one boot of 20.
- By the standard two CPUs that each read the sum of the counter and then add can both see the addition of the other. x86 does not do it. How to write it so that the standard forbids it too, at the same price, was not looked for.
- More than 8 CPUs were only started, not measured.

## To repeat

Needs podman and make, and the submodules: `git submodule update --init`. `make check` runs the tests and builds every run of the kernel, `make boot` starts them in QEMU, `tools/boot.sh tcg 4` does it without KVM. `make -j3 mistakes` puts the mistakes into the library. `tools/measure.py` takes the times.

GPL-2.0-or-later.
