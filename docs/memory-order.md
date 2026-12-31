<!-- SPDX-License-Identifier: GPL-2.0-or-later -->
# Memory order: what x86_64 and the rules of the language promise

Read in manuals, papers and source. What is linked further down and not in this table was retrieved 2026-12-31. Nothing here was tried on a machine.

| Short | Source | Retrieved |
|---|---|---|
| Intel 2 | [Software Developer's Manual, volume 2](https://cdrdv2.intel.com/v1/dl/getContent/671110), 325383, revision 093, September 2026 | 2026-12-26 |
| Intel 3A | [the same, volume 3A](https://cdrdv2.intel.com/v1/dl/getContent/671190), 253668, revision 093, September 2026 | 2026-12-26 |
| Intel opt | [Optimization Reference Manual, volume 1](https://cdrdv2.intel.com/v1/dl/getContent/671488), 248966, revision 051, October 2026 | 2026-12-26 |
| Fog | [Agner Fog, Instruction tables](https://www.agner.org/optimize/instruction_tables.pdf), measured by the author, 2025-09-20 | 2026-12-26 |
| TSO | [Sewell, Sarkar, Owens, Zappa Nardelli, Myreen: x86-TSO](https://www.cl.cam.ac.uk/~pes20/weakmemory/cacm.pdf), CACM 2010 | 2026-12-31 |
| Standard | the rules of the language are those of a published standard for atomic operations. Its sections, in the working draft of 2020: [intro.races], [atomics.order], [atomics.fences] | 2026-12-31 |
| RC11 | [Lahav, Vafeiadis, Kang, Hur, Dreyer](https://plv.mpi-sws.org/scfix/paper.pdf), PLDI 2017 | 2026-12-31 |
| Linux, KVM | [Linux](https://github.com/torvalds/linux/tree/a79543c10b2022bbe6bc557a4c2f945f3b959e9e), commit of 2026-12-24 | 2026-12-31 |

`§` is a section number, a name in capitals after Intel 2 is the page of that instruction. "Conclusion:" marks what is not a statement of a source. "Enumerated:" marks a result of trying every execution of a small program against the written rules with a program made for these notes.

**Not looked up: the manuals of AMD.** Their site refuses programs. Everything about the CPU below is Intel's text or the TSO paper, which was tested on CPUs of both and compared with AMD's manual of 2009 (TSO §2.4, §3.3).

## What is written whole

Intel 3A §11.1.1, for ordinary cached memory:

| Access | Whole |
|---|---|
| 1 byte; 2, 4, 8 bytes, aligned to their size | yes |
| 2, 4, 8 bytes, not aligned, within one line of the cache | yes, since the P6 family |
| the same across two lines | not promised |
| 16 bytes, aligned, with the vector moves for aligned data, on a CPU with AVX | yes |
| other accesses of more than 8 bytes | may be several |

- An instruction that reads and writes, such as `ADD` to memory, is whole only with `LOCK`. `XCHG` with memory is locked without the prefix (§11.1.2.1, §11.1.2.2).
- One word is to be accessed with one address and one size by everybody (§11.1.2.2).
- A `CMPXCHG` that fails writes the old value back: there is no locked read without a locked write (Intel 2 CMPXCHG). Conclusion: a CPU that fails takes the line away from the others just the same.

## Order

Intel 3A §11.2.2, write-back memory:

- Reads stay in order with reads, writes with writes, and a write with an earlier read.
- **A read may overtake an earlier write to another word.** That is the only case.
- A read sees the CPU's own earlier write before anybody else does (§11.2.3.5).
- Nothing overtakes a locked instruction, in either direction (§11.2.3.9). All CPUs see locked instructions in one order (§11.2.3.8).
- Two writes are seen in the same order by all CPUs other than the ones that wrote them (§11.2.3.7).
- Order is passed on: who sees a write that depends on another one sees that one too (§11.2.3.6).
- A write becomes visible at some time. How soon is not promised. TSO §3.1 assumes "at some time" and says that it is in no manual.

The same as a machine (TSO §3.1): one memory, one queue of writes for each CPU, first in, first out. A read looks for the newest write to its word in its own queue, then in memory. `MFENCE` waits until the queue is empty. A locked instruction holds back all other CPUs and leaves an empty queue. The text of the manual is weaker than this machine in places: it does not exclude two results that contradict one order for each word (n5, n4b). The authors never saw them (TSO §2.3).

| | Effect on the order of ordinary reads and writes |
|---|---|
| locked instruction | full, also as a fence. Linux uses `lock addl` on its stack: [barrier.h L90](https://github.com/torvalds/linux/blob/a79543c10b2022bbe6bc557a4c2f945f3b959e9e/arch/x86/include/asm/barrier.h#L90) |
| `MFENCE` | full |
| `LFENCE` | none that could be seen (TSO §3.1). It waits until all earlier instructions have ended, not until earlier writes are visible (Intel 2 LFENCE) |
| `SFENCE` | none that could be seen (TSO §3.1). It is for non-temporal writes |

Not covered by this order, Intel 3A §11.2.2, §11.2.3.1, §11.2.4:

- Non-temporal writes (`MOVNTI` and others). They need `SFENCE` before the write that announces them. (Conclusion from Intel 2 SFENCE.)
- Writes inside one `REP MOVS` or `REP STOS` can be seen in any order. They stay behind earlier writes and ahead of later ones. Whoever interrupts the instruction can write in the middle of it (§11.2.4.2, example 11-14).
- Other memory types than write-back, reads of the page tables by the CPU, accessed and dirty bits.
- Fetching instructions: see below.

### Locked access and the bus

Intel 3A §11.1.2: a locked access takes the whole bus instead of one line in two cases: it lies **across two lines**, or its memory is **not of the type write-back**, even if it is aligned. Linux says of it that it takes thousands of cycles more and slows down the other cores: [buslock.rst](https://github.com/torvalds/linux/blob/a79543c10b2022bbe6bc557a4c2f945f3b959e9e/Documentation/arch/x86/buslock.rst).

Locked without being asked (§11.1.2.1): `XCHG` with memory, the busy bit in the descriptor of a task state segment, the accessed bit of a segment descriptor if it is not set yet, accessed and dirty bits in page tables. Conclusion: a GDT is aligned to 8 bytes at least.

## Waiting in a loop

`PAUSE`, Intel 2 PAUSE: a hint that the loop waits. Without it, leaving the loop costs much, because the CPU has read ahead and has to throw that away. It also saves power, and leaves more of a core to its other thread (Intel opt §2.7.4). It changes nothing in the order of memory.

Cycles for one `PAUSE`:

| CPU | Cycles | Source |
|---|---|---|
| Intel, Nehalem to Broadwell | 9 to 11 | Fog |
| Intel, from Skylake on | up to 140; Ice Lake 138, Cannon Lake about 160 | Intel opt §2.7.4; Fog |
| AMD, Bulldozer, Piledriver | 40 to 43 | Fog |
| AMD, Steamroller, Excavator, Zen 1 | 3 to 4 | Fog |
| AMD, Zen 2, Zen 3, Zen 4 | about 65, the same in the table of each | Fog |
| AMD, Zen 5 | 65 | Fog |

- Conclusion: a number of `PAUSE`s is no measure of time. The same loop waits 15 times longer or shorter on another CPU. Intel opt example 2-9 counts with the time stamp counter instead.
- Intel opt §2.7.4, §11.4.3: read until the lock looks free, then try the exchange; let the pauses grow when many want the same lock.

In a virtual machine, KVM on AMD:

- After 3000 `PAUSE`s with at most 128 cycles between two of them the CPU leaves the virtual machine: [svm.c L87-L133](https://github.com/torvalds/linux/blob/a79543c10b2022bbe6bc557a4c2f945f3b959e9e/arch/x86/kvm/svm/svm.c#L87-L133), [x86.h L52-L58](https://github.com/torvalds/linux/blob/a79543c10b2022bbe6bc557a4c2f945f3b959e9e/arch/x86/kvm/x86.h#L52-L58). Each time the limit doubles, up to 65535.
- KVM then looks for a CPU of the same machine that could run but does not, and gives it the time: [kvm_main.c L4155-L4228](https://github.com/torvalds/linux/blob/a79543c10b2022bbe6bc557a4c2f945f3b959e9e/virt/kvm/kvm_main.c#L4155-L4228). It hopes to hit the holder of the lock, but does not know who that is.
- Conclusion: a loop without `PAUSE` gets no such help, and its CPU runs until its time is over.

## What serializes

Intel 3A §11.3. Serializing means: everything before has ended, writes are visible, and the next instruction is fetched anew.

| Serializes | Does not |
|---|---|
| `CPUID`, `IRET`, `SERIALIZE`, `RSM` | `MFENCE`, `LFENCE`, `SFENCE` |
| `MOV` to CR0, CR3, CR4 and debug registers, `INVLPG`, `LGDT`, `LIDT`, `LTR`, `WBINVD` | `MOV` to CR8 |
| `WRMSR`, with exceptions | `WRMSR` to the registers of the x2APIC (802h to 83Fh), to the TSC deadline and some others |
| | `SYSCALL`, `SYSRET`, locked instructions. (Not in the list. Conclusion.) |

Where a kernel needs it:

- **Interrupt to another CPU through the x2APIC.** The write to the command register may take effect before earlier writes to memory are visible. The other CPU then looks and finds nothing. Intel asks for `MFENCE; LFENCE` or a serializing instruction before it (§13.12.3). Linux does that ([processor.h L777-L793](https://github.com/torvalds/linux/blob/a79543c10b2022bbe6bc557a4c2f945f3b959e9e/arch/x86/include/asm/processor.h#L777-L793)), but not on AMD: "AMD CPUs don't need fencing" ([amd.c L1174-L1175](https://github.com/torvalds/linux/blob/a79543c10b2022bbe6bc557a4c2f945f3b959e9e/arch/x86/kernel/cpu/amd.c#L1174-L1175)). AMD's own statement was not looked up.
- **Waking the others** is the same case: the code and data for them are written, then the message is sent. (Conclusion.)
- **Code that another CPU changed.** The one that executes it has to serialize after the change and before the first use (§11.1.3). Linux writes a breakpoint over the first byte, then the rest, then the first byte, and has every CPU serialize after each of the three steps: [alternative.c L2788-L2810](https://github.com/torvalds/linux/blob/a79543c10b2022bbe6bc557a4c2f945f3b959e9e/arch/x86/kernel/alternative.c#L2788-L2810).
- **Reading the time.** `RDTSC` is not serializing. `LFENCE` before it waits for earlier instructions, `MFENCE; LFENCE` also for earlier writes, `LFENCE` right behind it makes later instructions wait until the counter has been read, accesses to memory included (Intel 2 RDTSC).

## The rules of the language

The documentation of the language says that its atomic operations follow the rules of this standard, without the order "consume". It has no formal model of its own.

| Order | Meaning | Standard |
|---|---|---|
| relaxed | the access is whole, and each word has one order of its writes that nobody sees backwards. Nothing about other words | [atomics.order] p1, [intro.races] p4, p15 to p18 |
| release (write), acquire (read) | if the read sees the write, everything before the write has happened before everything after the read | [atomics.order] p2, [intro.races] p9, p10 |
| both | for operations that read and write | [atomics.order] p1 |
| sequentially consistent | in addition, one order of all such operations | [atomics.order] p4 |
| fence | release before a relaxed write, acquire after a relaxed read: together like the orders above, but for all words. Without an atomic access on both sides a fence does nothing | [atomics.fences] p2 to p4 |

- An exchange or addition with any order reads the last value before its own write ([atomics.order] p10). Counting needs no more than relaxed.
- The chain of a release goes on through exchanges and additions of other CPUs that follow directly, also relaxed ones. It ends at the first plain atomic write, even one of the same CPU ([intro.races] p5).
- A compare and exchange that fails is only a read, and has the order given for that case.

**Data race**: two accesses to the same memory, one of them a write, at least one of them not atomic, and none happened before the other. The whole program has no meaning then, not only the value ([intro.races] p21). In addition, the language does not allow atomic accesses of different size to overlap without an order between them.

- A volatile access counts as not atomic. It is made, and in the order of other volatile accesses, but it races like any other.
- An interrupt handler counts as something that runs beside the code it interrupts. A fence for the compiler alone is enough between them, because it is the same CPU, but the words have to be atomic there too.

What a compiler may do with plain accesses, because nobody else can be looking ([Alglave and others, 2019](https://lwn.net/Articles/793253/)): split one, join several, leave a repeated read out of a loop, read twice, use the variable to keep something else before it writes it, change the order, leave a write out if another one follows. A loop that waits for a plain variable can become endless.

Conclusion for x86_64: the CPU gives acquire and release to every ordinary read and write, so a wrong "relaxed" is only seen if the compiler makes use of it. Sequentially consistent writes and fences are the only ones that need another instruction.

## Small tries

Each CPU does its line from left to right, all words begin with 0. "Yes": the surprise can come out.

| Name | CPUs | Surprise |
|---|---|---|
| SB | x=1, read y ‖ y=1, read x | both read 0 |
| MP | x=1, y=1 ‖ read y, read x | 1, then 0 |
| LB | read x, y=1 ‖ read y, x=1 | both read 1 |
| S | x=2, y=1 ‖ read y, x=1 | reads 1, and x ends as 2 |
| R | x=1, y=1 ‖ y=2, read x | reads 0, and y ends as 2 |
| 2+2W | x=1, y=2 ‖ y=1, x=2 | both end as 1 |
| WRC | x=1 ‖ read x, y=1 ‖ read y, read x | 1; 1, then 0 |
| RWC | x=1 ‖ read x, read y ‖ y=1, read x | 1, then 0; 0 |
| IRIW | x=1 ‖ y=1 ‖ read x, read y ‖ read y, read x | both 1, then 0 |
| n6 | x=1, read x, read y ‖ y=2, x=2 | 1, then 0, and x ends as 1 |
| SB+rfi | x=1, read x, read y ‖ y=1, read y, read x | both 1, then 0 |
| coherence | one word, up to four CPUs | somebody sees its writes in another order than somebody else |

| Name | x86_64 | with a full fence between | Language, all relaxed | Weakest orders that forbid it |
|---|---|---|---|---|
| SB | **yes** | no | yes | SC on both sides |
| MP | no | no | yes | release on y, acquire on y |
| LB | no | no | yes in the standard, no in RC11 | acquire on one side, release on the other |
| S | no | no | yes | as MP |
| R | **yes** | no | yes | SC on both sides |
| 2+2W | no | no | yes | SC on both sides |
| WRC | no | no | yes | release and acquire on y. x can stay relaxed |
| RWC | **yes** | no | yes | SC for both that read |
| IRIW | no | no | yes | SC for both that read. Release and acquire are not enough |
| n6 | **yes** | | yes | |
| SB+rfi | **yes** | | yes | |
| coherence | no | no | no | |

"SC on one side" is a sequentially consistent fence between the two accesses. For SB, R and 2+2W two sequentially consistent accesses instead of the fence do as well. For RWC and IRIW that depends on which rules are taken, see the gaps. Instead of release and acquire on y, fences can stand between the two accesses.

Where it is said:

- x86_64: SB Intel 3A §11.2.3.4; MP §11.2.3.2; LB §11.2.3.3; SB+rfi §11.2.3.5; WRC §11.2.3.6; IRIW §11.2.3.7; coherence and n6 TSO §2.2, §2.3, §3.2. SB with `MFENCE`: TSO §3.2, amd5. With locked writes it takes both of them, one is not enough: TSO §3.2, example 8-9. RWC was tested there without the result being printed (TSO §3.3). S, R, 2+2W, RWC: enumerated with the machine of TSO §3.1.
- Language: SB, 2+2W, IRIW, RWC and LB are discussed in RC11 §1 to §2.3, SB+rfi in §4. The lists of the weakest orders are enumerated.
- Names of the tries: [Maranget, Sarkar, Sewell, A Tutorial Introduction to the ARM and POWER Relaxed Memory Models](https://www.cl.cam.ac.uk/~pes20/ppc-supplemental/test7.pdf). R is there in §6.2, together with 2+2W.

Enumerated: 14835 programs from this table with different orders. Every result that x86_64 can give for the compiled program is allowed by RC11. The standard forbids 18 of 103020: the first gap below.

For a program that runs such tries step by step:

- S and 2+2W only come out if a relaxed write can take a place in the order of its word before writes that were made earlier by others.
- LB does not come out at all: one of the reads would have to see a write that has not been made yet.

## A number before and after

A writer makes a number odd, changes several words, and makes the number even. A reader reads the number, the words, the number again, and starts over if it was odd or has changed. ([Boehm, P1478](https://www.open-std.org/jtc1/sc22/wg21/docs/papers/2022/p1478r8.html).)

- The words have to be read with atomic accesses, although a wrong value is thrown away: the plain read is a data race already (P1478, "Seqlocks").
- Enumerated, for one writer and two words, RC11: the weakest orders are

| Writer | Reader |
|---|---|
| number odd: relaxed | number: acquire |
| fence: release, or the words with release | words: relaxed, or acquire |
| words: relaxed | fence: acquire, if the words are relaxed |
| number even: release | number again: relaxed |

- The release on the second number alone does not hold the words behind the first one. That is the fence behind the odd number.
- Several writers need a lock among themselves.
- Conclusion for x86_64: none of it needs an instruction of its own.

## Gaps in the rules

- **Sequentially consistent reads.** The standard, [atomics.order] p4, forbids SB+rfi if all reads are sequentially consistent and the writes are not. x86_64 does it, with the usual instructions. An error in the text, open since 2023: [issue 3941 of the library working group](https://cplusplus.github.io/LWG/issue3941). RC11, which the text was meant to follow, does not have it (RC11 §4, remark 4). Programs without sequentially consistent accesses, with such fences or without, are not touched. Enumerated, 4216 programs: apart from LB, the standard and RC11 then give the same results.
- **IRIW and RWC with sequentially consistent reads and relaxed writes**: forbidden by the standard, allowed by RC11. With fences between the reads both forbid it.
- **Values out of nowhere.** Two CPUs copy x to y and y to x, relaxed, both 0. The rules do not exclude that both become 42. The standard only says that implementations "should" not do it ([atomics.order] p8). [Boehm, P1217](https://www.open-std.org/jtc1/sc22/wg21/docs/papers/2019/p1217r2.html), says that no wording was found that excludes it and allows today's compilers. RC11 excludes it together with LB, at a cost on other CPUs (§2.3).
- **When a write becomes visible**: "within a reasonable amount of time" ([atomics.order] p11), and only as a recommendation.

## Neighbours

- Data of different CPUs in one line of the cache costs as if it were shared: the line goes back and forth (Intel opt §11.4.5).
- The second-level cache of Intel's Core family fetches the other half of an aligned block of 128 bytes along with a line (Intel opt §3.7.3). Conclusion: two lines next to each other can disturb each other as well. For AMD not looked up.

[intro.races]: https://timsong-cpp.github.io/cppwp/n4861/intro.races
[atomics.order]: https://timsong-cpp.github.io/cppwp/n4861/atomics.order
[atomics.fences]: https://timsong-cpp.github.io/cppwp/n4861/atomics.fences
