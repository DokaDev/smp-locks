<!-- SPDX-License-Identifier: GPL-2.0-or-later -->
# Papers on locks, and on going without them

Retrieved 2026-12-31. Read means: the sections named here. Numbers are those of the papers, on their machines. Nothing here was tried.

| Paper | Read |
|---|---|
| [Lamport 1974](https://lamport.azurewebsites.net/pubs/bakery.pdf), A New Solution of Dijkstra's Concurrent Programming Problem | only as cited by Mellor-Crummey and Scott |
| [Lamport 1977](https://lamport.azurewebsites.net/pubs/rd-wr.pdf), Concurrent Reading and Writing | yes |
| Treiber 1986, Systems Programming: Coping with Parallelism, IBM RJ 5118 | no, the server did not answer |
| [Anderson 1990](https://homes.cs.washington.edu/~tom/pubs/spinlock.html), The Performance of Spin Lock Alternatives for Shared-Memory Multiprocessors | abstract only, the paper is a scan |
| [Mellor-Crummey and Scott 1991](https://www.cs.rochester.edu/u/scott/papers/1991_TOCS_synch.pdf), Algorithms for Scalable Synchronization on Shared-Memory Multiprocessors | the part on locks |
| [Craig 1993](https://dada.cs.washington.edu/research/tr/1993/02/UW-CSE-93-02-02.pdf), Building FIFO and Priority-Queuing Spin Locks from Atomic Swap | in part |
| [Magnusson, Landin, Hagersten 1994](https://www.it.uu.se/research/group/uart/pub/magnusson_1994_jan/magnusson_1994_jan.pdf), Queue Locks on Cache Coherent Multiprocessors | in part |
| [Michael and Scott 1996](https://www.cs.rochester.edu/u/scott/papers/1996_PODC_queues.pdf), Simple, Fast, and Practical Non-Blocking and Blocking Concurrent Queue Algorithms | yes |
| [Savage and others 1997](https://cseweb.ucsd.edu/~savage/papers/Tocs97.pdf), Eraser: A Dynamic Data Race Detector | in part |
| [McKenney and Slingwine 1998](http://www.rdrop.com/users/paulmck/RCU/rclockpdcsproof.pdf), Read-Copy Update | in part |
| [Bonwick and Adams 2001](https://www.usenix.org/legacy/event/usenix01/full_papers/bonwick/bonwick_html/index.html), Magazines and Vmem | the part on magazines |
| [Scott and Scherer 2001](https://www.cs.rochester.edu/u/scott/papers/2001_PPoPP_Timeout.pdf), Scalable Queue-Based Spin Locks with Timeout | in part |
| [Baldwin 2002](https://www.usenix.org/legacy/publications/library/proceedings/bsdcon02/full_papers/baldwin/baldwin_html/index.html), Locking in the Multithreaded FreeBSD Kernel | the parts on spin locks and on the checks |
| [Uhlig and others 2004](https://www.usenix.org/legacy/event/vm04/tech/full_papers/uhlig/uhlig_html/index.html), Towards Scalable Multiprocessor Virtual Machines | the part on locks |
| [Fraser 2004](https://www.cl.cam.ac.uk/techreports/UCAM-CL-TR-579.pdf), Practical lock-freedom | § 2.3.5 and § 5.2.3 |
| Michael 2004, [Hazard Pointers](https://doi.org/10.1109/TPDS.2004.8) | no, no copy could be fetched. Taken from Hart and others, and Fraser |
| [Hart, McKenney, Brown 2006](https://www.read.seas.harvard.edu/~kohler/class/aosref/hart06making.pdf), Making Lockless Synchronization Fast | yes |
| [Boyd-Wickizer and others 2012](https://pdos.csail.mit.edu/papers/linux:lock.pdf), Non-scalable locks are dangerous | yes, without the model in § 3 |
| Boehm 2012, Can Seqlocks Get Along with Programming Language Memory Models? | no, the server did not answer. His later [P1478](https://www.open-std.org/jtc1/sc22/wg21/docs/papers/2022/p1478r8.html) was read |
| [David, Guerraoui, Trigonakis 2013](https://sigops.org/s/conferences/sosp/2013/papers/p33-david.pdf), Everything You Always Wanted to Know About Synchronization | in part |

## Which lock

| Lock | First described | Who is next | Memory |
|---|---|---|---|
| one word, exchange | older than these papers | anybody | one word for each lock |
| the same, reading first, with growing pauses | compared by Anderson 1990 | anybody | one word |
| numbers drawn in turn (ticket) | Mellor-Crummey and Scott 1991 § 2.2. They name Reed and Kanodia, and Lamport's bakery, as origin | in the order of arrival | two counters |
| array, each waits at its own place | Anderson 1990; Graunke and Thakkar 1990 | in the order of arrival | locks × CPUs |
| queue, waits at its own record (MCS) | Mellor-Crummey and Scott 1991 | in the order of arrival, if there is a compare and exchange | locks + one record for each lock that is held or waited for |
| queue, waits at the record of the one before (CLH) | Craig 1993; Magnusson, Landin, Hagersten 1994, there as "LH" | in the order of arrival | the same. The record changes its owner |

**What was measured**

- 1991, up to 80 CPUs without coherent caches: each CPU more makes the simple lock 7.4 µs slower, a ticket lock without pauses 7.0 µs. With growing pauses the simple lock takes 0.025 µs more for each CPU, a ticket lock with pauses in proportion to the number of those ahead 0.021 µs, MCS 0.00025 µs, all three without the points below 10 CPUs (§ 4.3). A growing pause as for the simple lock is wrong for tickets: if the first in line sleeps too long, all behind it wait too (§ 2.2).
- 1991, one CPU alone: MCS takes 31 % more than the simple lock on the machine with coherent caches (§ 4.3, table I).
- 2012, 48 CPUs, Linux with ticket locks: when a lock is given on, all who wait read the same line again, one after the other. So handing over takes longer the more wait. **The throughput does not level off, it falls**: opening and closing one file is fastest with 2 CPUs, and with 48 it reaches 3 % of what one CPU does, although the lock is held for only 92 cycles. Two others were fastest with 9 and 14 CPUs (§ 2.3). With MCS this fall did not come: the first program lost from 2 to 4 CPUs and then stayed about the same. With many CPUs the four programs were at least 3.5 times as fast (§ 5.2). Which queue lock it is made little difference (§ 4.2).
- 2012, cycles for one CPU alone, taking and giving back: ticket 21 + 2, MCS 26 + 27, CLH 29 + 4. From another CPU: ticket 30, MCS 53, CLH 517, because of how its records were managed (figure 11).
- 2013, four machines, nine locks: no lock is best everywhere. A ticket lock is best in most cases if few want it, and close behind within one socket if many do. From one socket to another, each access to a line of the cache takes 2 to 7.5 times as long (§ 1). CLH and MCS lose least when very many want one lock (§ 6.1.2).

Conclusion: for 8 CPUs these papers do not settle ticket against queue. David and others recommend the ticket lock unless it is sure that a lock will be wanted very much (§ 1). In the first program of 2012 it fell from the third CPU on. So it depends on how often the lock is wanted. For a virtual machine the next section speaks against both.

**Giving up waiting.** With one word that is simple. In a queue the others stand behind the one that leaves. Craig § 5.3 marks its record as given up, and the holder skips it later. Until then the record cannot be used again. Scott and Scherer 2001 take it out: 50 to 100 % slower for one CPU alone (abstract). A ticket cannot be given back. (Conclusion.) Linux has a queue lock that gives up after 0.25 s, of which only the header was read: [existing-kernels.md](existing-kernels.md#linux).

## The holder loses its CPU

- Mellor-Crummey and Scott 1991: order of arrival "is likely to waste CPU resources if spinning processes may be preempted" (§ 4.3). For that case they recommend the simple lock with growing pauses (§ 5). Conclusion: with an order it is not only the holder that can stop everybody, but also each one in the line.
- Michael and Scott 1996 measured it with 2 and 3 processes for each CPU and time slices of 10 ms: everything with a lock became much slower, and their queue without a lock was ahead of all others from the third CPU on (§ 4).
- Uhlig and others 2004 for virtual machines. Linux 2.4.20, four CPUs: a lock is held for 2 to 3 µs on average, 473 µs at most. A lock is held for 0.04 % of the time when computing and 39 % with a busy web server. That is how probable it is that the machine underneath takes the CPU away at a bad moment. It then stays away for tens of milliseconds (§ 2).
- Remedies there (§ 3, § 5.2): the guest says that it holds a lock and is given a little more time; or it gives its time away after waiting 20 µs; or the machine underneath only takes the CPU away while it runs a program or sleeps. Up to 28 % more throughput for a busy web server, against a machine underneath that takes no notice of locks (§ 1).

## Without a lock

**ABA.** A CPU reads A, another one makes B of it and then A again, and the compare and exchange succeeds although everything has changed. Michael and Scott 1996 (§ 1): a counter beside the pointer, changed together with it. That makes it "extremely unlikely", not impossible. With an index instead of a pointer both fit into one word. The stack without a lock is Treiber's, 1986, as they cite it. Its counter only helps if the memory of an element stays readable after it was taken out. (Conclusion.)

**A number before and after.** Lamport 1977: the writer increments v1, writes, and sets v2 to it. The reader reads v2, the data, v1, and starts over if they differ. The order is opposite on both sides. The proof needs that, and that each number is read digit by digit in the opposite direction to its writing (theorems 1 and 2). Conclusion: with a number that is read and written in one piece the second part falls away. A flag "I am writing" is not enough. A reader can starve. One number that is odd meanwhile came to Linux with version 2.5.60 in 2003, for the time of day: [LWN](https://lwn.net/Articles/22818/). It is only for data without pointers, because the reader would follow a wrong one. What the rules of the language want in addition: [memory-order.md](memory-order.md#a-number-before-and-after).

**When may memory be used again?**

| | Reader | Writer | If a reader stops |
|---|---|---|---|
| Waiting until each CPU has been at a point where it holds nothing (McKenney and Slingwine 1998, in use since 1993, in the form with counters since 1994) | nothing at all | puts the old one aside until then | everything put aside stays there |
| Epochs (Fraser 2004 § 5.2.3, built on Kung and Lehman 1980) | says when it begins and ends, a full fence for each | three lists, one of them is free when all have seen the present epoch | the same |
| Hazard pointers (Michael 2002, 2004) | writes down each pointer before it follows it, one full fence for each | looks through all that is written down | only what it has written down stays |

- Measured by Hart and others 2006, 2 and 8 CPUs: the fences are what costs, 76 to 78 ns each there. The first kind was the fastest in most cases, hazard pointers slow for long lists. But with more threads than CPUs, many changes, and threads that spin when they get no memory, the first two ran out of it. If the threads gave the CPU away instead, they did well (§ 5.3.2). None is best everywhere.
- A kernel that does not take the CPU away from itself knows such points for free: a CPU that changes the task, is idle or runs a program holds nothing (McKenney and Slingwine § 3.4). That is not so for an interrupt handler that cut off a reader. (Conclusion.)
- The first kind is for things that are read often and changed seldom, and where the old value is still good for a moment (§ 8).

## Something for each CPU

Bonwick and Adams 2001, for the allocator of Solaris:

- Each CPU has two small stacks of free objects ("magazines") and exchanges a whole one with a common store. **Two, because with one a CPU that takes two and gives two in turn at the boundary goes to the store in half of its requests, however large the stack is.** With two of M objects it goes there at most every M times (§ 3.1).
- M starts small and grows if the lock of the store is wanted too often (§ 3.4).
- Each CPU's part has a lock and does not switch off interrupts. Reasons: somebody else has to get at it at times; switching off interrupts delays the change of threads; and on most CPUs of the time a lock that nobody wants was cheaper (§ 3.5).
- Each part has lines of its own in the cache. Without that it did not scale (§ 3.6).
- The store remembers how few it had in a while. That many are not needed and go back when memory is short (§ 3.7).
- 16 CPUs: 16 times the throughput of one, 340 times that of the version with one lock. One CPU alone: 356 ns instead of 743 ns (§ 3.8).

## Checks

- **Order of locks.** Baldwin 2002, "Witness": FreeBSD's "witness" came from BSD/OS. It records which lock is taken while which other one is held, by the name of the lock and not for each one, and reports when the opposite order appears. It is enough that both orders have happened at some time, they do not have to meet. Two locks of the same name at once are an error unless allowed. Linux's lockdep does the same with classes and remembers chains that were already checked: [lockdep-design](https://github.com/torvalds/linux/blob/a79543c10b2022bbe6bc557a4c2f945f3b959e9e/Documentation/locking/lockdep-design.rst). It also records whether a lock was ever taken in an interrupt and ever held with interrupts on. A lock with both is an error, although nothing has happened yet.
- **Which lock belongs to which data.** Eraser 1997: for each word the set of locks that were held at every access. If it becomes empty, one is missing. Programs ran 10 to 30 times slower. Raising the interrupt level counts there as taking one lock for each level up to the new one (§ 3.4).
- **Spin locks and interrupts.** FreeBSD switches interrupts off for as long as a spin lock is held, because the handler could want the same lock on the same CPU (Baldwin 2002, "Mutexes").
