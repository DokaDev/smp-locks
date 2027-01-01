# Measurements

`tools/measure.py` at commit bceb47f on 2026-12-31: 10 boots, 399 rows in each. `tools/measure.py shared` with 4 and with 8 real CPUs: 5 boots each, 48 rows. With KVM on an AMD CPU. The kernel runs in a virtual machine with 8 CPUs, and that one runs in another virtual machine. The "real" CPUs below are those of the outer one. During the 10 boots other programs there were nearly idle.

Each cell is the median of the boots, in brackets the smallest and the largest if they differ. Numbers without a unit are ns.

- A row runs for 10 ms, those of the two `shared` runs for 500 ms. All CPUs begin together, and what they have done is counted. The first two tables have a fixed number of tries instead, 1000. "One turn" is the time divided by the turns of all CPUs together: with 8 CPUs each one gets a turn eight times as seldom.
- Waits are measured in a run of their own, because the clock is read twice in each turn. They are counted in classes, 8 for each power of two, and the number is the middle of a class: a difference of one class says nothing. The same holds for the times with interrupts off. 20 ns of each wait are the clock itself.
- The clock moves in steps of about 10 ns. What was measured one by one is not known more exactly than that.
- **Short** is one addition. **Long** is about 1 us of multiplications that touch no memory.
- The order of the locks is drawn anew for each boot.
- The computer underneath took away 0.4 to 1.9 % of the time of all CPUs, and those with nothing to do are counted in that. Of the time of the busy ones it was more, how much was not written down. No boot was left out for that, the limit was 5 % of all CPUs. Since then the tool divides by the time of the busy ones.
- The kernel does not know which of its CPUs share a core or a cache in the real machine, and that can change while it runs. Most of the spread between boots may come from there.
- With one CPU the two counters in parts do the same and differ by 17 %. Differences below about a third between rows with very short work are not taken for real here.
- A first series was thrown away: the long work was a loop that only counted, and with one CPU it took about twice as long with some locks as with others, and for some also changed from boot to boot. Where the loop lies in a line of the cache is a likely reason, not a shown one. With multiplications that wait for each other all six locks take the same 1.02 to 1.03 us with one CPU.

## Nobody else wants the lock

Taken and given back by the same CPU, 100 times between two looks at the clock.

| What | ns |
|---|---|
| nothing | 0.2 |
| two writes | 1.2 (1.1 to 2.5) |
| one exchange | 2 |
| exchange | 2 (2 to 2.1) |
| read, then exchange | 2 (2 to 2.1) |
| growing pauses | 2 |
| ticket | 1.9 (1.9 to 2) |
| MCS | 3.8 (3.7 to 3.8) |
| CLH | 2 (2 to 2.3) |

One locked instruction is all that counts. MCS has two of them.

## Handed over

From giving it back on one CPU until another one that waits for it has it. There and back, halved, because the clocks of two CPUs differ.

| What | ns | 99 of 100 take no more than |
|---|---|---|
| one word written and read | 70.1 (40.1 to 80.1) | 85.2 (50.1 to 95.2) |
| exchange | 72.6 (70.1 to 80.1) | 85.2 (80.1 to 215) |
| read, then exchange | 75.1 (70.1 to 75.1) | 90.1 (80.1 to 100) |
| growing pauses | 75.1 (40.1 to 80.1) | 90.1 (50.1 to 160) |
| ticket | 75.1 (65.1 to 80.1) | 90.1 (80.1 to 95.2) |
| MCS | 95.1 (90.2 to 105) | 113 (105 to 170) |
| CLH | 72.6 (40.1 to 80.1) | 87.6 (50.1 to 100) |

- With two CPUs a lock adds next to nothing to what one word needs to get to the other CPU. MCS takes about 20 ns more. The CPU that gives it back has to read first who is behind it, which would fit.
- 66 of the 70 medians are 65 to 105 ns, the other 4 are 40. Whether two CPUs lay closer together then is not known.

## Many want it

One turn, ns. Short work inside and outside:

| Lock | 1 CPU | 2 | 4 | 8 |
|---|---|---|---|---|
| exchange | 2.7 (2.7 to 2.8) | 14.1 (12.9 to 15.9) | 38.9 (34.9 to 41.3) | 71.3 (66.3 to 78.6) |
| read, then exchange | 2.6 (2.5 to 2.6) | 21.5 (19.4 to 23.6) | 61.9 (57.2 to 72.2) | 111 (104 to 124) |
| growing pauses | 2.2 (2.1 to 2.6) | 15 (7.7 to 16.4) | 22.4 (20 to 26.1) | 36.2 (31.8 to 40.8) |
| ticket | 2 (1.9 to 2.3) | 53.6 (48 to 64.1) | 93.2 (83.6 to 100) | 184 (137 to 282) |
| MCS | 4.3 (4.1 to 4.3) | 50.4 (42.5 to 54) | 54.5 (50.3 to 60) | 61.2 (54 to 79) |
| CLH | 3.2 (3 to 3.6) | 45.9 (41.3 to 48.5) | 46.1 (39.5 to 49.5) | 57.5 (51.8 to 192) |

How long one waits with 8 CPUs, and how much each gets. 100 % is an equal share:

| Lock | median | 99 of 100 | least share | largest share |
|---|---|---|---|---|
| exchange | 97 (88.6 to 114) | 160 (143 to 177) | 52 (40 to 62) % | 148 (126 to 199) % |
| read, then exchange | 75.9 (61.1 to 114) | 114 (71.7 to 131) | 54 (44 to 73) % | 170 (142 to 232) % |
| growing pauses | 80.1 (61.1 to 88.6) | 114 (71.7 to 321) | 61 (50 to 76) % | 149 (134 to 220) % |
| ticket | 1.15 us (1.15 us to 1.28 us) | 1.69 us (1.42 us to 1.82 us) | 98 (98 to 99) % | 101 (100 to 102) % |
| MCS | 573 (523 to 574) | 641 (574 to 709) | 99 % | 100 % |
| CLH | 574 (523 to 574) | 709 (641 to 709) | 99 % | 100 % |

Long work inside, short outside, 8 CPUs. More than one turn in 1 us is not possible:

| Lock | one turn | 99 of 100 wait no more than | least share | largest share |
|---|---|---|---|---|
| exchange | 1.1 us (1.07 us to 1.24 us) | 63.2 us (160 ns to 216 us) | 0 % | 598 (262 to 798) % |
| read, then exchange | 1.04 us (1.02 us to 1.08 us) | 173 us (20.5 us to 233 us) | 0 (0 to 1) % | 402 (277 to 578) % |
| growing pauses | 1.06 us (1.03 us to 1.16 us) | 216 us (10.3 us to 216 us) | 0 % | 444 (262 to 673) % |
| ticket | 1.28 us (1.17 us to 4.23 us) | 33.5 us (27 us to 164 us) | 99 (94 to 99) % | 100 (100 to 101) % |
| MCS | 1.25 us (1.1 us to 9.7 us) | 33.5 us (24.8 us to 251 us) | 99 (78 to 99) % | 100 (100 to 103) % |
| CLH | 1.33 us (1.11 us to 7.8 us) | 35.1 us (24.8 us to 657 us) | 99 (98 to 99) % | 100 % |

- With long work inside, half of the waits for the three locks without an order are 20 to 122 ns, although the lock is held for 1 us each time. So mostly the CPU that has just given the lock back takes it again. In every one of the 10 boots there was a CPU that got at most 1 % of an equal share, and another one got 2.6 to 8 times as much as that share.
- With short work growing pauses are the fastest with 4 and 8 CPUs, 22 and 36 ns. With 8 come then CLH, MCS and exchange, 58 to 71 ns, whose ranges overlap, then read then exchange, and ticket last. No CPU is left out in this short work: the smallest share in any boot is 40 %.
- Ticket gets slower with each CPU, 184 ns with 8. The [papers](papers.md#which-lock) give as the reason that all who wait read the same word. In read then exchange they do so too, and it is faster. MCS and CLH stay at 46 to 61 from 2 CPUs on.
- The three with an order give everyone the same, as long as each CPU has a real one. With short work outside the smallest share is 98 or 99 % in 58 of 60 rows, and 78 in the worst. With 8 CPUs and long work inside single boots took up to 9.7 us for one turn. It would fit a CPU in the queue that was taken away for a moment.
- With long work outside only, all six are the same: 258 to 263 ns with 4 CPUs, about 1 us divided by 4. With 8 it is 134 to 146, 7 to 17 % more than 1 us divided by 8.
- With long work on both sides and 8 CPUs one turn takes 1.15 to 1.36 us. The smallest shares are 59 to 76 % without an order, in single boots down to 21, and 91 to 99 % with one.

## Fewer real CPUs

8 CPUs of the kernel on 4 real ones, and the same on 8. Then the machine underneath can take away a CPU that holds the lock, or one whose turn it is.

| Lock | inside | outside | one turn, on 4 | one turn, on 8 | 99 of 100 wait, on 4 | 99 of 100 wait, on 8 | least share, on 4 | least share, on 8 |
|---|---|---|---|---|---|---|---|---|
| exchange | short | short | 88 (68.6 to 109) | 66.4 (63.1 to 67.4) | 80.1 (71.7 to 88.6) | 143 (143 to 177) | 51 (22 to 60) % | 52 (36 to 72) % |
| read, then exchange | short | short | 69.3 (65.1 to 113) | 112 (108 to 115) | 160 (114 to 287) | 97 (88.6 to 114) | 39 (0 to 64) % | 70 (62 to 81) % |
| growing pauses | short | short | 32.3 (26.6 to 35.2) | 35.4 (34.6 to 36.2) | 114 (97 to 194) | 114 (97 to 177) | 7 (0 to 36) % | 78 (70 to 85) % |
| ticket | short | short | 12.2 us (11.1 us to 15.6 us) | 171 (146 to 183) | 1 ms (864 us to 1.5 ms) | 1.55 us (1.55 us to 1.69 us) | 16 (13 to 18) % | 99 (98 to 99) % |
| MCS | short | short | 7.8 us (4.11 us to 46.2 us) | 60.3 (57.8 to 68.5) | 795 us (725 us to 1 ms) | 641 (641 to 709) | 12 (6 to 74) % | 99 % |
| CLH | short | short | 4.38 us (3.44 us to 7.41 us) | 57.3 (53.6 to 70.7) | 656 us (587 us to 1.1 ms) | 709 (641 to 709) | 5 (4 to 9) % | 99 % |
| exchange | short | long | 270 (266 to 273) | 130 (130 to 134) | 97 (88.6 to 97) | 114 (114 to 122) | 85 (65 to 98) % | 98 (97 to 99) % |
| read, then exchange | short | long | 256 (255 to 262) | 132 (128 to 135) | 114 (88.6 to 122) | 122 (114 to 131) | 65 (53 to 90) % | 97 (95 to 99) % |
| growing pauses | short | long | 262 (259 to 265) | 132 (128 to 133) | 114 (97 to 122) | 143 (114 to 177) | 64 (49 to 93) % | 98 (97 to 99) % |
| ticket | short | long | 3.99 us (830 ns to 6.33 us) | 131 (130 to 134) | 794 us (587 us to 864 us) | 177 (177 to 194) | 52 (7 to 95) % | 98 (98 to 99) % |
| MCS | short | long | 2.69 us (852 ns to 11.7 us) | 132 (130 to 137) | 933 us (726 us to 1.2 ms) | 194 (177 to 194) | 2 (0 to 19) % | 99 (97 to 99) % |
| CLH | short | long | 1.71 us (668 ns to 4.39 us) | 136 (132 to 138) | 656 us (656 us to 795 us) | 160 (143 to 160) | 27 (1 to 57) % | 97 (96 to 99) % |
| exchange | long | short | 1.89 us (1.62 us to 3.09 us) | 1.09 us (1.09 us to 1.13 us) | 29.2 us (354 ns to 82.1 us) | 177 ns (177 ns to 5.13 us) | 22 (0 to 36) % | 0 (0 to 7) % |
| read, then exchange | long | short | 2.21 us (1.77 us to 2.34 us) | 1.04 us (1.02 us to 1.06 us) | 117 us (58.3 us to 501 us) | 181 us (147 us to 233 us) | 44 (7 to 74) % | 10 (0 to 18) % |
| growing pauses | long | short | 2.17 us (1.12 us to 2.31 us) | 1.06 us (1.04 us to 1.06 us) | 466 us (73.4 us to 501 us) | 199 us (164 us to 233 us) | 36 (0 to 70) % | 1 (0 to 12) % |
| ticket | long | short | 46.9 us (28.8 us to 70.6 us) | 1.18 us (1.15 us to 1.19 us) | 1.3 ms (795 us to 2.1 ms) | 29.2 us (24.8 us to 33.5 us) | 75 (64 to 95) % | 99 % |
| MCS | long | short | 44.4 us (35.2 us to 58.9 us) | 1.21 us (1.1 us to 1.29 us) | 795 us (726 us to 1.3 ms) | 33.5 us (22.7 us to 36.7 us) | 74 (59 to 88) % | 99 % |
| CLH | long | short | 38.2 us (33.8 us to 47 us) | 1.28 us (1.1 us to 1.62 us) | 1 ms (795 us to 1.2 ms) | 24.8 us (18.4 us to 58.3 us) | 74 (30 to 82) % | 99 % |
| exchange | long | long | 1.78 us (1.52 us to 2.97 us) | 1.18 us (1.15 us to 1.19 us) | 13.5 us (12.4 us to 14.6 us) | 41 us (36.7 us to 41 us) | 45 (0 to 64) % | 75 (73 to 85) % |
| read, then exchange | long | long | 1.23 us (1.14 us to 2 us) | 1.17 us (1.15 us to 1.19 us) | 16.7 us (15.7 us to 18.4 us) | 49.7 us (41 us to 54 us) | 55 (20 to 63) % | 75 (59 to 83) % |
| growing pauses | long | long | 1.25 us (1.21 us to 1.8 us) | 1.15 us (1.12 us to 1.17 us) | 18.4 us (15.7 us to 20.5 us) | 62.6 us (58.3 us to 66.9 us) | 49 (34 to 73) % | 62 (57 to 79) % |
| ticket | long | long | 39.6 us (16.2 us to 43.8 us) | 1.28 us (1.21 us to 1.64 us) | 933 us (795 us to 1.3 ms) | 36.7 us (27 us to 36.7 us) | 59 (19 to 74) % | 99 (98 to 99) % |
| MCS | long | long | 38.9 us (31.3 us to 51.6 us) | 1.25 us (1.08 us to 1.37 us) | 1 ms (864 us to 1.2 ms) | 22.7 us (18.4 us to 36.7 us) | 69 (30 to 75) % | 99 (97 to 99) % |
| CLH | long | long | 47.8 us (35.6 us to 65 us) | 1.14 us (1.09 us to 1.19 us) | 864 us (864 us to 1.9 ms) | 16.7 us (13.5 us to 33.5 us) | 71 (50 to 94) % | 99 % |

- The three without an order take twice as long with short work inside and long work outside, as half of the CPUs explains: as long as 4 CPUs above. With long work inside and short outside they take about twice as long too, and that it does not explain, because only one CPU works at a time there. A holder that is not running would fit, it was not seen. With short work on both sides they take 0.6 to 1.3 times as long, with long work 1.05 to 1.5 times.
- The three with an order take 13 to 130 times as long, and one of 100 waits is longer than 0.6 to 2 ms. It fits what the [papers](papers.md#the-holder-loses-its-cpu) describe: the lock goes to a CPU that is not running, and all others wait until it is. Seen from inside it was not.
- An order does not give everyone the same any more. With short work the smallest share is 0 to 36 % with growing pauses, 0 to 64 with read then exchange, 13 to 18 with ticket, 4 to 9 with CLH. With long work inside and short outside the locks without an order leave a CPU out less than on 8 real CPUs.
- The numbers of ticket, MCS and CLH on 4 real CPUs are good for the order of magnitude only.

## Interrupts off

The timer comes every 100 us and wants the same lock, so interrupts have to be off while the code holds it. How long they are off at a time, with about 0.35 us of work inside:

| Off while | Lock | 1 CPU | 2 | 4 | 8 | 8 CPUs, 99 of 100 |
|---|---|---|---|---|---|---|
| waiting | exchange | 354 (354 to 388) | 776 (354 to 844) | 582 (354 to 844) | 371 (354 to 422) | 70.2 us (58.3 us to 90.7 us) |
| waiting | read, then exchange | 354 (354 to 388) | 388 (354 to 843) | 422 (422 to 843) | 523 (489 to 911) | 33.5 us (29.2 us to 36.7 us) |
| waiting | growing pauses | 354 (354 to 388) | 388 (354 to 709) | 422 (388 to 776) | 489 (455 to 489) | 54 us (49.7 us to 58.3 us) |
| waiting | ticket | 354 (354 to 388) | 776 (776 to 843) | 1.69 us (1.28 us to 1.82 us) | 3.91 us (3.37 us to 4.18 us) | 36.7 us (27 us to 49.7 us) |
| waiting | MCS | 354 (354 to 388) | 810 (776 to 844) | 1.69 us (1.55 us to 1.69 us) | 3.37 us (3.1 us to 3.64 us) | 36.7 us (27 us to 66.9 us) |
| waiting | CLH | 354 (354 to 388) | 776 (354 to 776) | 1.69 us (1.28 us to 1.69 us) | 3.37 us (3.37 us to 3.64 us) | 36.7 us (29.1 us to 49.7 us) |
| holding | exchange | 354 (354 to 388) | 371 (354 to 422) | 422 (388 to 456) | 388 (354 to 422) | 708 (641 to 709) |
| holding | read, then exchange | 354 (354 to 388) | 354 (354 to 388) | 388 (388 to 422) | 455 (422 to 456) | 709 (641 to 776) |
| holding | ticket | 354 (354 to 388) | 354 (354 to 388) | 422 (388 to 456) | 456 (422 to 456) | 675 (641 to 776) |
| holding | MCS | 354 (354 to 388) | 388 (354 to 422) | 456 (455 to 456) | 574 (523 to 574) | 776 (709 to 844) |

- Off only while holding: with 8 CPUs 99 of 100 times are below 0.85 us instead of 33 to 70. The turns in a second are not in the table. They are at most 4 % fewer, which is inside the spread, and with 8 CPUs a third more with ticket and MCS.
- It needs a lock that can be asked without waiting, and CLH cannot. Growing pauses can, but were not measured that way. They are the code of read then exchange with longer pauses. Ticket and MCS lose their order by it: whoever asks at the right moment gets the lock.

## Counter

One addition, all CPUs together:

| How | 1 CPU | 2 | 4 | 8 |
|---|---|---|---|---|
| one word, locked addition | 1.5 (1.5 to 1.8) | 12.9 (6.8 to 15.7) | 14.4 (14 to 15) | 13.9 (13.3 to 14.7) |
| a part for each CPU, next to each other | 1.2 (1.1 to 1.8) | 5.4 (2.7 to 6.2) | 6.1 (5.6 to 7.9) | 6.1 (5.5 to 7.4) |
| a part for each CPU, 128 bytes apart | 1.4 (1.4 to 1.8) | 0.84 (0.7 to 1.1) | 0.43 (0.36 to 0.55) | 0.27 (0.24 to 0.31) |
| behind a lock, read, then exchange | 2 (1.9 to 2.2) | 21.4 (14.6 to 23.9) | 64.9 (55.8 to 67.3) | 112 (105 to 120) |
| behind a lock, MCS | 3.8 (3.7 to 4.7) | 51.5 (45.6 to 69.5) | 53.1 (50.6 to 62.5) | 64.8 (56.4 to 90.9) |

## Words next to each other

Each CPU adds to a word of its own. Only the distance is different:

| Bytes apart | Addition | 1 CPU | 2 | 4 | 8 |
|---|---|---|---|---|---|
| 8 | read, add, write | 2.4 (2.4 to 2.6) | 4.3 (2.8 to 5) | 5.2 (4.8 to 5.7) | 4.7 (4.1 to 5.7) |
| 8 | locked | 2.5 (2.4 to 2.6) | 9.9 (6.8 to 10.6) | 10.7 (10.2 to 12.2) | 10.9 (10.6 to 11.3) |
| 64 | read, add, write | 2.5 (2.3 to 2.5) | 1.2 (1.1 to 1.5) | 0.57 (0.56 to 0.65) | 0.33 (0.29 to 0.35) |
| 64 | locked | 2.5 (2.4 to 2.7) | 1.2 (1.1 to 1.6) | 0.56 (0.53 to 0.67) | 0.31 (0.27 to 0.34) |
| 128 | read, add, write | 2.5 (2.4 to 2.8) | 1.1 (1.1 to 1.5) | 0.58 (0.54 to 0.64) | 0.31 (0.28 to 0.36) |
| 128 | locked | 2.5 (2.4 to 2.8) | 1.1 (1.1 to 1.6) | 0.56 (0.53 to 0.66) | 0.31 (0.29 to 0.36) |

In one line 8 CPUs together are slower than one alone. 64 bytes are enough here, 128 change nothing. Alone in its line a locked addition is as fast as the other one in this loop.

## Read often, written seldom

Four words that belong together. One CPU writes them every 10 us, the others read. One read, all readers together:

| How | 1 CPU, no writer | 2 | 4 | 8 |
|---|---|---|---|---|
| a number before and after | 8.9 (8.7 to 12) | 9.4 (8.8 to 11.6) | 3.2 (3 to 4) | 1.8 (1.6 to 2.1) |
| exchanged copy, each says when it is inside | 9.4 (9.2 to 16.7) | 9.7 (9.2 to 12.2) | 3.5 (3.2 to 4.6) | 1.9 (1.7 to 2.3) |
| the same, words of all CPUs in one line | 9.3 (8.9 to 16.1) | 9.5 (9.1 to 12.3) | 18 (17.2 to 20.1) | 18.8 (17.3 to 20.2) |
| exchanged copy, each marks what it uses | 9.7 (9.4 to 10.4) | 10.3 (9.5 to 12.8) | 4.4 (3.4 to 5) | 1.9 (1.8 to 2.2) |
| the same, words of all CPUs in one line | 9.8 (9.3 to 11.5) | 11.3 (9.6 to 12.8) | 13.8 (12.1 to 16) | 14.1 (12.8 to 15.4) |
| behind a lock, read, then exchange | 9.8 (9.3 to 12.3) | 10.4 (9.5 to 12.5) | 27.3 (23.4 to 41.8) | 104 (85.6 to 122) |
| behind a lock, MCS | 10.6 (10.2 to 13.7) | 11.7 (10.7 to 15.2) | 56.2 (43.5 to 61.5) | 56.7 (51.2 to 92.8) |

With 2 CPUs there is one reader, and all are about the same. The three without a lock get faster with more readers. With the words of all CPUs in one line both kinds of exchanged copies lose that, and are seven to ten times slower with 8 CPUs.

## Rings

64 slots, one CPU takes out, all others put in. One thing that came out:

| How | 2 CPUs | 4 | 8 |
|---|---|---|---|
| from one to one | 10.6 (9.3 to 14.6) |  |  |
| the same, both numbers in one line | 10.6 (9.6 to 11.5) |  |  |
| from many | 7.2 (3.9 to 7.6) | 57.7 (16.3 to 67.8) | 109 (97 to 114) |
| the same, both numbers in one line | 43.9 (37.4 to 48.8) | 81.9 (69.7 to 94.2) | 120 (114 to 141) |
| behind a lock, read, then exchange | 67.4 (57.4 to 75.4) | 226 (184 to 381) | 1.08 us (437 ns to 1.32 us) |
| behind a lock, MCS | 104 (94.5 to 120) | 242 (215 to 262) | 587 ns (476 ns to 1.26 us) |

For the ring from one to one it makes no difference where the two numbers lie. A likely reason: each side reads the number of the other one every time. The ring from many is faster than it with 2 CPUs. Its reader does not read the number of the writers, which may be why.

## Page allocator

The buddy system of [page-allocators](https://github.com/DokaDev/page-allocators). Each CPU takes one page and gives it back, or takes 24 and then gives all back. A stock with one stack has room for 16 pages and moves up to 16 at once. The one with two has room for 32 and also moves 16, which behaves like two stacks of 16 that are exchanged. Behind both is the exchange lock. One page taken and given back:

| How | Pages | 1 CPU | 2 | 4 | 8 |
|---|---|---|---|---|---|
| lock, exchange | 1 | 197 (191 to 293) | 188 (150 to 211) | 162 (137 to 312) | 268 (236 to 346) |
| lock, read, then exchange | 1 | 198 (190 to 230) | 194 (149 to 213) | 182 (154 to 262) | 219 (203 to 278) |
| lock, growing pauses | 1 | 202 (193 to 256) | 193 (157 to 221) | 181 (157 to 206) | 206 (166 to 234) |
| lock, ticket | 1 | 189 (184 to 215) | 306 (161 to 376) | 335 (310 to 409) | 491 ns (441 ns to 2.9 us) |
| lock, MCS | 1 | 197 (192 to 204) | 307 (172 to 400) | 255 (206 to 324) | 277 (234 to 381) |
| lock, CLH | 1 | 195 (189 to 206) | 304 (156 to 379) | 257 (219 to 296) | 262 ns (241 ns to 1.14 us) |
| stock for each CPU, one stack | 1 | 42.1 (41.5 to 52) | 23.4 (21 to 29) | 12.4 (10.6 to 15) | 6.6 (6.1 to 8.6) |
| stock for each CPU, two stacks | 1 | 44.5 (42 to 60.7) | 23.2 (21 to 33.5) | 12.3 (10.8 to 16.9) | 7.1 (6.3 to 7.7) |
| lock, exchange | 24 | 51.2 (50.4 to 56) | 78.1 (68.1 to 105) | 120 (112 to 150) | 220 (198 to 237) |
| lock, read, then exchange | 24 | 51.3 (50.8 to 65) | 95.8 (76.2 to 127) | 135 (114 to 164) | 204 (157 to 251) |
| lock, growing pauses | 24 | 53.1 (51.7 to 74.3) | 98.3 (80.6 to 117) | 122 (110 to 160) | 183 (150 to 214) |
| lock, ticket | 24 | 52.2 (50.7 to 74.4) | 221 (194 to 251) | 298 (276 to 521) | 461 (428 to 600) |
| lock, MCS | 24 | 56.6 (55.4 to 79.9) | 207 (94.1 to 267) | 249 (205 to 289) | 352 (238 to 475) |
| lock, CLH | 24 | 55.7 (54.2 to 64.1) | 199 (179 to 243) | 244 (224 to 302) | 301 (264 to 587) |
| stock for each CPU, one stack | 24 | 33.4 (32.4 to 43.2) | 38.3 (36.2 to 48.3) | 48.9 (42.6 to 57) | 54.8 (52 to 62.9) |
| stock for each CPU, two stacks | 24 | 3.7 (3.6 to 4.6) | 1.9 (1.9 to 2.2) | 1.1 (0.95 to 1.4) | 0.64 (0.54 to 0.74) |

- With a stock in front the lock is hardly needed any more: with one page 8 CPUs get 1 page in 7 ns, against 206 to 219 with the best two locks.
- 24 pages do not fit into one stack, so the lock is needed each time. They fit into two: 0.64 ns against 55.
- Behind the lock is the work of the allocator, so which lock it is matters less here. Ticket still takes more than twice as long as the best with 8 CPUs.

## Not explained

- In one of the 20 boots the clock of one CPU was 23,200 steps, about 6 us, behind that of the first one at the end, and only some hundred at the start. In the other 19 the largest difference was 187 to 2,281 steps.
- With 8 CPUs and long work inside the locks with an order took more than 1.5 times as long as in the fastest boot, in up to 4 of the 10 boots. That a CPU was taken away is the likely reason, not one that was seen.
