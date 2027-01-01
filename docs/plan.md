# Plan

## Parts

- **Library**: the locks and the shared structures. It touches memory only through a small set of operations that it is given: read, write, exchange, compare and exchange, add, each with the order it asks for. It allocates nothing.
- **Explorer**: an ordinary program that runs the same library with a memory of its own. It decides before every step which CPU goes on, and tries all decisions one after the other.
- **Kernel**: the loader and the machine of [uefi-elf-loader](https://github.com/DokaDev/uefi-elf-loader) as a submodule. It wakes the other CPUs, gives each one its own data, stack and timer, and runs the library with the real memory.
- The buddy system of [page-allocators](https://github.com/DokaDev/page-allocators), as a submodule, is the thing that all CPUs want.

## What goes wrong without an agreement

| Try | Expected |
|---|---|
| all CPUs add to one number: read, add, write | additions are lost |
| the same with one instruction that is not locked | lost too |
| the same with a locked instruction, and with each lock | none lost |
| two words that belong together, written by one CPU and read by another | the reader sees one old and one new |
| a page allocator without a lock | a page is handed out twice |

How often, with 2, 4 and 8 CPUs. A run in which nothing went wrong proves nothing, so every try that is meant to go wrong has to go wrong at least once.

## Order

Small tries with two to four CPUs and one or two words, each with all results that can come out. x86_64 is said to have only one cause for a surprise: a CPU reads another word before its own write is seen by the others. Of the tries below only the first one can show it.

| Try | Can a surprise come out |
|---|---|
| each writes one word, then reads that of the other | yes, both can read the old one |
| the same with a fence, or with a locked instruction in between | no |
| one writes data and then a flag, the other reads the flag and then the data | no |
| each reads one word, then writes that of the other | no |
| two write one word each, two others read both in different orders | no |

Counted in the machine, and compared with what the explorer says is possible. If the machine shows something the explorer does not know, the explorer is wrong.

The compiler may change the order too. The same tries with weaker orders written down: the CPU does not show the mistake, the explorer has to.

## Locks

| Lock | Who waits where | Who is next |
|---|---|---|
| exchange | all at one word, writing | anybody |
| read, then exchange | all at one word, reading | anybody |
| the same with growing pauses | the same, less often | anybody, rather whoever had it last |
| numbers in turn (ticket) | all at one word, reading | the order in which they came |
| queue (MCS) | each at a word of its own | the order in which they came |
| queue (CLH) | each at the word of the one before | the order in which they came |

For each: the smallest orders that are still right, the room it needs, what it can say about its holder.

Around them:

- interrupts off while waiting, or only while holding
- an interrupt that wants the lock its own CPU holds
- two locks in different orders, by two CPUs and by three in a circle
- a check that notices both before the CPUs stand still: who holds what, and which order was seen before
- a CPU that ends while it holds a lock
- a CPU that is cut off while it holds the lock, and one that is cut off while it waits: where the order is that of arrival, all behind it wait too ([papers](papers.md#the-holder-loses-its-cpu))

## Without a lock

| Structure | Question |
|---|---|
| counter: one word, or one for each CPU | what a reader of the sum gets |
| ring from one CPU to one other | which orders are needed |
| ring from many to one | what if a writer is cut off in the middle |
| list of free things | the same thing comes back while another CPU still compares its address |
| a few words with a number that goes up before and after a write | how often a reader has to start again, and can it starve |
| a pointer to a copy that is exchanged | when the old copy may be used again: after every CPU has said that it holds nothing, or by a mark for each reader |

## Things of their own

- The page allocator with one lock, and with a small stock for each CPU in front of it: one stack, and two that are exchanged ([why two](papers.md#something-for-each-cpu)). How many pages lie in the stocks when another CPU gets none?
- Words of different CPUs in one line of the cache, in two lines next to each other, further apart.

## Explorer

- All orders of steps for 2 and 3 CPUs, a few operations each. Beyond that random ones from fixed seeds, and it says so.
- Two kinds of memory: that of x86_64, where writes wait in a queue of their CPU, and the weaker one that the rules of the language allow.
- Not covered: a read that gets a value which is written only later. The rules of the language do not forbid it for the weakest order, and a program that goes step by step cannot show it.
- What it looks for: two at once behind a lock, a lost write, a thing handed out twice, memory used after it was given back, no CPU can go on.
- It has to find what is known to be wrong: each try from above that is expected to go wrong. Every order in the library is made weaker by one step, one at a time: either the explorer finds what breaks, or the weaker one is enough and is taken.

## Checks

- Every run with KVM and without it, with 1, 2, 3, 4 and 8 CPUs.
- Mistakes are put in on purpose, one at a time, to see whether the explorer, the kernel or none of them notices.
- Every run has a limit in time. A CPU that waits longer than it may says for what and for whom.
- What the other tries rely on has tries too: each CPU has tables and stacks of its own, an interrupt gives back all registers, ticks and limits in time end when they should, a caught exception leaves nothing behind, and a report comes out whole although another CPU stops all the others meanwhile.

A locked access that lies across two lines of the cache, or goes to memory that is not write-back, stops the bus of the whole computer, other machines on it included. It is not tried with KVM, and neither is a broken structure from which a locked access takes its address, nor the page allocator without a lock, which writes to wherever a broken link leads.

## Measurements

KVM, with nothing else running, several boots.

| What | How |
|---|---|
| one lock, nobody else wants it | taken and given back by the same CPU, against two plain writes |
| handed over | from giving it back on one CPU until the next one has it |
| 1, 2, 4 and 8 CPUs want one lock | how often it changes hands in a second, with short and long work inside and outside |
| fairness | the share of each CPU, the longest wait |
| fewer real CPUs than the machine has | the same, all locks: the machine underneath then takes away holders and those who wait |
| page allocator | one lock, stock for each CPU |
| counter, ring, few words read often | against the same with a lock |
| neighbours in one line | the same work in one line, two lines, further apart |
