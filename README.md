# two-at-once

Research notes: several CPUs use the same memory at the same time. What breaks without an agreement, which locks there are, and what goes without one, x86_64.

2026-12-31: the locks and the structures are tried, in [all orders](docs/all-orders.md) and in the kernel. No times are taken yet.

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

GPL-2.0-or-later.
