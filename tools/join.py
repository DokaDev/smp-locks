#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-2.0-or-later
"""Tables over the measurements of several boots.

    tools/join.py build/measure/measure-[0-9][0-9].log

tools/measure.py makes the logs and calls this.

Each cell is the middle one of the boots, and in brackets the smallest and the largest. Times are in ns. `least` and
`most` are what the slowest and the fastest CPU have done, in percent of an equal share. Exit status 1 if a boot did
not get to its end, if something was wrong in one, or if a row is not in all boots. The tables are printed all the
same, and the reasons below them.
"""
import re
import statistics
import sys

SUFFIXES = ((1e9, " G"), (1e6, " M"), (1e3, " k"))


def fields(text):
    return dict(re.findall(r"(\w+)=(\S+)", text))


def short(number):
    """Three digits, and more only for whole numbers below 1000."""
    for size, suffix in SUFFIXES:
        if number >= size:
            return f"{number / size:.3g}{suffix}" if number / size < 999.5 else f"{number / size:.0f}{suffix}"
    return f"{number:.3g}" if number < 100 else f"{number:.0f}"


def cell(numbers):
    middle, low, high = (short(number) for number in (statistics.median(numbers), min(numbers), max(numbers)))
    return middle if low == high else f"{middle} ({low} to {high})"


def read(log, rows, clocks, orders, server, commits):
    """Adds what is in the log. Returns what is wrong with it."""
    with open(log, errors="replace") as file:
        lines = file.read().splitlines()
    wrong, found, end = [], 0, None
    for line in lines:
        if row := re.fullmatch(r"ROW (.+?) \| (.+)", line):
            found += 1
            boots = rows.setdefault(row[1], {})
            if log in boots:
                wrong.append(f"{log}: twice: {row[1]}")
            boots[log] = {key: float(value) for key, value in fields(row[2]).items()}
        elif line.startswith("CLOCKS "):
            clocks.append(int(fields(line)["largest_difference"]))
        elif line.startswith("MEASURE "):
            orders.append(fields(line)["order"].strip(",").split(","))
        elif line.startswith("SERVER "):
            for key, value in fields(line).items():
                server.setdefault(key, []).append(float(value))
        elif line.startswith("COMMIT "):
            commits.append(line.split()[1])
        elif line.startswith("LEFT_OUT "):
            server.setdefault("left_out", []).append(int(line.split()[1]))
        elif line.startswith("MEASURE_END "):
            end = fields(line)
        elif line.startswith("FAILED"):
            wrong.append(f"{log}: {line}: {lines[lines.index(line) - 1]}")
    if end is None:
        wrong.append(f"{log}: did not get to its end")
    elif end["failed"] != "0" or int(end["rows"]) != found:
        wrong.append(f"{log}: {found} rows found, rows={end['rows']} failed={end['failed']}")
    return wrong


def print_table(titles, lines):
    print(f"| {' | '.join(titles)} |\n|{'---|' * len(titles)}")
    for line in lines:
        print(f"| {' | '.join(line)} |")
    print()


def main(logs):
    if not logs:
        sys.exit(__doc__)
    rows, clocks, orders, server, commits, wrong = {}, [], [], {}, [], []
    for log in logs:
        wrong += read(log, rows, clocks, orders, server, commits)
    print(f"{len(logs)} boots of {', '.join(dict.fromkeys(commits)) or 'a commit that is not known'}\n")
    if len(set(commits)) > 1:
        wrong.append("not all boots are of the same commit")
    if server:
        print(f"Left out because of stolen time: {sum(server.pop('left_out', []))} boots. "
              + ", ".join(f"{key} {cell(values)}" for key, values in server.items()) + "\n")
    if clocks:
        print(f"Largest difference between two clocks, in steps: {cell(clocks)}\n")
    if orders:
        first = [order[0] for order in orders]
        print("How often each lock was the first one:", end=" ")
        print(", ".join(f"{lock} {first.count(lock)}" for lock in sorted(orders[0])), end="\n\n")
    tables = {}
    for name, boots in rows.items():
        kind, _, rest = name.partition(" ")
        names = fields(rest)
        columns = list(next(iter(boots.values())))
        table = tables.setdefault((kind, *names, "|", *columns), [])
        table.append([*names.values(), *(cell([boot[column] for boot in boots.values()]) for column in columns)])
        wrong += [f"{log}: no row {name}" for log in logs if log not in boots]
    for (kind, *titles), table in tables.items():
        names = titles.index("|")
        print(f"{kind}\n")
        # In every boot the locks come in another order.
        table.sort(key=lambda line: [(int(text) if text.isdigit() else 0, text) for text in line[:names]])
        print_table(titles[:names] + titles[names + 1:], table)
    print("\n".join(wrong) or "nothing failed, the same rows in every boot")
    return bool(wrong)


sys.exit(main(sys.argv[1:]))
