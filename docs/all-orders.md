# All orders of steps

2026-12-31. A program that runs the library with a memory of its own and decides before every step which CPU goes on. It tries all decisions, one after the other. The same source runs in the kernel, with the real memory.

It has two memories:

- **x86**: each CPU has a queue in which its writes wait. The instructions stand in the order of the source.
- **the rules of the language**: each CPU has a view of its own of what was written, and only the orders that are written down move it on.

"Right" below means: right in all orders, with both memories, unless something else is said.

`make check` runs 148 cases in about 45 s. 20 longer ones do not belong to it.

## Is the program itself right

- 59 small tries with known answers come out as they have to. In [memory-order.md](memory-order.md) is where the answers come from.
- 1,000,000 programs made by chance: the results of the search are those of the axioms, which are worked out in a second way. Not counted are reads that get their value from a later write, see the end.
- 205 programs with 1636 results against RC11: no difference for x86, two for the rules of the language. Both are allowed by RC11 and forbidden by the standard.
- To be fast it leaves out states that it has seen before, and does steps at once that nobody else can see. With and without that the verdicts are the same: 45.9 million states against 10 thousand for the small tries.
- 22 cases have to go wrong, and do.

## How far

| What | All orders of |
|---|---|
| each of the six locks | 2 CPUs with 2 rounds, 3 with 2, 4 with 1. Longer: 3 with 3 |
| the same, 4 CPUs with 2 rounds | all but MCS, which needs more than 2.9 GB |
| one CPU waits, two only ask | 2 rounds, the five locks that can be asked |
| other structures | 2 and 3 CPUs, the ring from many also 4 |
| 6 CPUs with 4 rounds | not all: 20,000 orders for each lock, from a fixed seed |

## Every order is needed

Each order in the library that is stronger than the weakest was made weaker by one step, one at a time: 57 tries at 54 places. By the rules of the language each one goes wrong.

9 of them are sequentially consistent. With x86 only 3 of these 9 go wrong when they get weaker: the fences around the exchanged address. The other 6 are locked instructions on x86 anyway, or reads behind one.

## Mistakes put in

114 mistakes, one at a time, all noticed or without effect:

| | |
|---|---|
| noticed with both memories | 96 |
| noticed only by the rules of the language | 4 |
| nothing changes for the caller | 14 |

The four that x86 does not show, as long as the compiler leaves the order alone:

- Ticket lock that is only asked: `served` is read with the weakest order, and the number is drawn with acquire. The holder before has written `served` and not the number, so nothing hands on what it did.
- Words with a number, writer: the fence stands before the odd number instead of behind it. A reader can see new words without the odd number.
- The same without the fence.
- Words with a number, reader: the fence stands behind the second look at the number instead of before it.

It also found two faults that nobody had put in. The count of a ticket lock could be fewer than none. A CPU that goes inside again could hide that it had been outside, and then the writer uses a copy that somebody still reads. Both only by the rules of the language, both corrected.

## One of those who wait goes away

Three CPUs want the lock, and one of them leaves the loop for good.

| Lock | The other two |
|---|---|
| exchange, read first, growing pauses | get it |
| ticket, MCS, CLH | the one behind waits for ever |

That holds for these three as they are here. Queues that can be left were not built.

## Numbers that run over

| What | Comes out |
|---|---|
| ticket, 64 bits, begins at the last number | right |
| ticket, words of 1 and 2 bits, not more CPUs than numbers | right on x86, wrong by the rules of the language: a CPU can still see its own number from a round before |
| the same, number drawn with acquire and release | right |
| ticket, more CPUs than numbers | two hold the lock at once |
| free list without a count, or with a count of 1 bit | a thing is handed out twice |
| free list with a count of 2 bits | right in the one case tried |
| both rings, over the end of 64 bits | right, if the number of slots is a power of two |

Not tried: the number beside the words, and the number of a CPU that goes inside and outside, over their end.

## Cut off in the middle

- Ring from many: a CPU that is cut off between taking a slot and filling it hides all slots behind it, filled ones too.
- Words with a number: an interrupt that reads on the CPU that writes waits for ever.
- Counter: if the addition is a read and a write, an interrupt that adds in between loses its addition. As one instruction it is right.
- Stock of pages: interrupts have to be off for the whole request. Off only together with the lock behind it goes wrong.

## What it does not say

- It knows no time. How long somebody waits, and whether a CPU is left out while others go on, it cannot say. It does check that an end can be reached from every state.
- It knows no lines of the cache.
- A read that gets its value from a later write. The rules of the language do not forbid it for the weakest order, a program that goes step by step never shows it, and x86 does not do it. 5,220 of the 1,000,000 programs have further results because of that. One place in the library depends on it: two CPUs that each read the sum of the counter and then add can, by the standard, both see the addition of the other.
- x86 is not always stricter than the standard. 15 of the 1,000,000 programs have results on x86 that the standard forbids. In all 15 a CPU writes a word with a weaker order, then reads it and another one sequentially consistently. That is why each case runs with both memories.
- Interrupts count as part of the program of their CPU. The rules of the language promise that to nobody.
- The stock of pages ran with a small allocator made for it. The real one runs in the kernel only.
