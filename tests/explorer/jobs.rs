// SPDX-License-Identifier: GPL-2.0-or-later
//! Everything that can be run by its name.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::{self, Write as _};
use std::sync::Mutex;
use std::sync::atomic::AtomicUsize;
use std::sync::atomic::Ordering::{self, AcqRel, Acquire, Relaxed, Release, SeqCst};
use std::thread;
use std::time::Instant;

use crate::axioms;
use crate::cases::{Extent, Named, Part, narrow, parts};
use crate::flows::{Case, What};
use crate::model::Model;
use crate::queues::Queues;
use crate::search::{Move, Other, Outcome, Search, Settings, Site, place, weaker_than};
use crate::small::{Do, Line, Small};
use crate::table::{Language, ROWS};
use crate::views::Views;

/// What a job has to say.
#[derive(Default)]
pub struct Out {
    text: String,
    /// Also the steps to a failure that has to come.
    steps: bool,
}

impl fmt::Write for Out {
    fn write_str(&mut self, text: &str) -> fmt::Result {
        self.text.push_str(text);
        Ok(())
    }
}

pub struct Job {
    pub name: String,
    pub long: bool,
    /// Writes what has come out, and returns whether it is as expected.
    run: Box<dyn Fn(&mut Out) -> bool + Send + Sync>,
}

/// The two kinds of memory.
const X86: &str = "x86";
const LANGUAGE: &str = "language";

/// Failing orders of steps are looked for once more, the shortest first, but only among so many
/// states: each one that is open takes some kilobytes.
const SHORTEST_WITHIN: usize = 200_000;

fn search(memory: &str, case: &dyn Case, settings: Settings) -> Outcome {
    fn with<M: Model>(case: &dyn Case, settings: Settings) -> Outcome {
        let outcome = Search::<M>::new(case, settings).all();
        if outcome.failure.is_some() && settings.merge && !settings.breadth {
            let settings = Settings {
                breadth: true,
                limit: SHORTEST_WITHIN,
                ..settings
            };
            let shortest = Search::<M>::new(case, settings).all();
            if shortest.failure.is_some() {
                return shortest;
            }
        }
        outcome
    }
    if memory == X86 {
        with::<Queues>(case, settings)
    } else {
        with::<Views>(case, settings)
    }
}

fn chance(memory: &str, case: &dyn Case, runs: usize) -> Outcome {
    const SEED: u64 = 20_261_231;
    if memory == X86 {
        Search::<Queues>::new(case, Settings::default()).some(SEED, runs)
    } else {
        Search::<Views>::new(case, Settings::default()).some(SEED, runs)
    }
}

fn steps(memory: &str, case: &dyn Case, settings: Settings, moves: &[Move]) -> Vec<String> {
    if memory == X86 {
        Search::<Queues>::new(case, settings).replay(moves)
    } else {
        Search::<Views>::new(case, settings).replay(moves)
    }
}

pub fn all() -> Vec<Job> {
    let mut jobs = vec![
        job("small", false, small),
        job("nothing-left-out", false, nothing_left_out),
        job("programs", false, |out| programs(out, 1, 20_000)),
        job("programs-long", true, |out| programs(out, 2, 1_000_000)),
    ];
    for part in parts() {
        for named in part.cases {
            let name = format!("{}/{}", part.name, named.name);
            let long = named.extent == Extent::Long;
            let full = name.clone();
            jobs.push(job(&name, long, move |out| check(out, &full, &named)));
        }
    }
    for named in narrow() {
        let name = format!("ticket-runs-over/{}", named.name);
        let full = name.clone();
        jobs.push(job(&name, false, move |out| runs_over(out, &full, &named)));
    }
    for part in parts().into_iter().filter(|part| !part.source.is_empty()) {
        let name = format!("weaker/{}", part.name);
        jobs.push(job(&name, false, move |out| weaker(out, &part)));
    }
    jobs
}

fn job(name: &str, long: bool, run: impl Fn(&mut Out) -> bool + Send + Sync + 'static) -> Job {
    Job {
        name: name.into(),
        long,
        run: Box::new(run),
    }
}

/// Runs those whose name begins with one of these, or all without names. What takes long runs only by its
/// whole name.
pub fn run(names: &[&str]) -> bool {
    let start = Instant::now();
    let mut jobs = all();
    jobs.retain(|job| {
        let named = |name: &&str| job.name == *name || !job.long && job.name.starts_with(name);
        names.iter().any(named) || names.is_empty() && !job.long
    });
    if jobs.is_empty() {
        println!("nothing has this name, see `list`");
        return false;
    }
    let next = AtomicUsize::new(0);
    // What is done but waits for one before it to be printed.
    let done = Mutex::new((0, BTreeMap::new()));
    let bad = Mutex::new(Vec::new());
    thread::scope(|scope| {
        // Memory is the limit, not the number of CPUs.
        for _ in 0..2 {
            scope.spawn(|| {
                while let Some(job) = jobs.get(next.fetch_add(1, Relaxed)) {
                    let mut out = Out {
                        steps: !names.is_empty(),
                        ..Out::default()
                    };
                    if !(job.run)(&mut out) {
                        bad.lock().unwrap().push(job.name.clone());
                    }
                    let mut done = done.lock().unwrap();
                    let (printed, waiting) = &mut *done;
                    let index = jobs.iter().position(|other| other.name == job.name);
                    waiting.insert(index.expect("a job of the list"), out.text);
                    while let Some(out) = waiting.remove(printed) {
                        print!("{out}");
                        *printed += 1;
                    }
                }
            });
        }
    });
    let bad = bad.into_inner().unwrap();
    println!(
        "{} of {} as expected, {:.1?}",
        jobs.len() - bad.len(),
        jobs.len(),
        start.elapsed()
    );
    for name in &bad {
        println!("NOT AS EXPECTED: {name}");
    }
    bad.is_empty()
}

/// A failure, with the steps that lead to it if it is `expected` only on demand.
fn explain(
    out: &mut Out,
    name: &str,
    memory: &str,
    case: &dyn Case,
    settings: Settings,
    outcome: &Outcome,
    expected: bool,
) {
    let Some(failure) = &outcome.failure else {
        return;
    };
    let moves: Vec<String> = failure.moves.iter().map(Move::to_string).collect();
    if expected && !out.steps {
        let _ = writeln!(out, "    {} moves, then {}", moves.len(), failure.what);
        return;
    }
    let lines = steps(memory, case, settings, &failure.moves);
    let shown = 60;
    for line in lines.iter().take(shown) {
        let _ = writeln!(out, "    {line}");
    }
    if lines.len() > shown {
        let _ = writeln!(out, "    and {} more", lines.len() - shown);
    }
    let _ = writeln!(out, "    replay '{name}' {memory} '{}'", moves.join(","));
}

/// Nothing goes wrong, or what has to.
fn check(out: &mut Out, name: &str, named: &Named) -> bool {
    // One that leaves out both shows nothing.
    let mut good = ![X86, LANGUAGE]
        .iter()
        .all(|memory| named.leaves_out(memory));
    for (memory, wrong) in [X86, LANGUAGE].into_iter().zip(named.wrong) {
        if named.leaves_out(memory) {
            let _ = writeln!(out, "{name}, {memory}: NOT TRIED");
            continue;
        }
        let case = (named.make)();
        let outcome = match named.extent {
            Extent::Chance(runs) => chance(memory, &*case, runs),
            _ => search(memory, &*case, Settings::default()),
        };
        let fine = match (&outcome.failure, wrong) {
            (None, None) => !outcome.given_up,
            (Some(failure), Some(text)) => failure.what.contains(text),
            _ => false,
        };
        good &= fine;
        let extent = match named.extent {
            Extent::Chance(runs) => format!("{runs} orders by chance"),
            _ => format!("all orders, {} states", outcome.states),
        };
        let _ = match (fine, wrong) {
            (true, None) => writeln!(
                out,
                "{name}, {memory}: right, {extent}, {} steps, {} ends, {} results",
                outcome.steps,
                outcome.ends,
                outcome.results.len(),
            ),
            (true, Some(_)) => writeln!(out, "{name}, {memory}: goes wrong as it has to"),
            (false, _) => writeln!(out, "{name}, {memory}: NOT AS EXPECTED, {extent}"),
        };
        if outcome.given_up {
            let _ = writeln!(out, "    given up, not all orders were looked at");
        }
        explain(
            out,
            name,
            memory,
            &*case,
            Settings::default(),
            &outcome,
            fine,
        );
    }
    good
}

/// The numbers of a ticket lock run over. Right on x86. By the rules of the language a CPU can see
/// `served` as it was when its number was served the last time, unless drawing a number hands on what
/// was seen before.
fn runs_over(out: &mut Out, name: &str, named: &Named) -> bool {
    let run = |out: &mut Out, memory, settings, how: &str, expected: bool| {
        let case = (named.make)();
        let outcome = search(memory, &*case, settings);
        let right = outcome.failure.is_none() && !outcome.given_up;
        let _ = writeln!(
            out,
            "{name}, {memory}{how}: {}{}, {} states",
            if right { "right" } else { "goes wrong" },
            if right == expected {
                ""
            } else {
                " NOT AS EXPECTED"
            },
            outcome.states
        );
        if right != expected || how.is_empty() {
            explain(
                out,
                name,
                memory,
                &*case,
                settings,
                &outcome,
                right == expected,
            );
        }
        (right == expected, outcome.sites)
    };
    let (on_x86, _) = run(out, X86, Settings::default(), "", true);
    let (language, sites) = run(out, LANGUAGE, Settings::default(), "", false);
    let draws = sites
        .iter()
        .find(|(_, op)| matches!(op.what, What::Add(..)));
    let site = draws.expect("a number is drawn").0;
    let settings = |order| Settings {
        other: Some(Other { site, order }),
        ..Settings::default()
    };
    let both = run(out, LANGUAGE, settings(AcqRel), ", drawn with AcqRel", true).0;
    let one = run(
        out,
        LANGUAGE,
        settings(Acquire),
        ", drawn with Acquire",
        false,
    )
    .0;
    let two = run(
        out,
        LANGUAGE,
        settings(Release),
        ", drawn with Release",
        false,
    )
    .0;
    on_x86 && language && both && one && two
}

/// Each order in the source of this part is made weaker, one at a time. Something has to go wrong each
/// time, otherwise the weaker one would do.
fn weaker(out: &mut Out, part: &Part) -> bool {
    let cases = || {
        part.cases
            .iter()
            .filter(|named| named.extent == Extent::All)
    };
    let mut good = true;
    let sites_with = |memory, by_language| {
        let mut sites: Vec<(Site, _)> = Vec::new();
        for named in cases().filter(|named| named.leaves_out(LANGUAGE) != by_language) {
            let case = (named.make)();
            for site in search(memory, &*case, Settings::default()).sites {
                let known = sites.iter().any(|(known, _)| *known == site.0);
                if site.0.place.file() == part.source && !known {
                    sites.push(site);
                }
            }
        }
        sites
    };
    let mut sites = sites_with(LANGUAGE, true);
    // A place that only the others get to is not made weaker. So that nobody takes it for tried:
    for (site, _) in sites_with(X86, false) {
        if !sites.iter().any(|(known, _)| *known == site) {
            let at = place(site.place);
            let _ = writeln!(out, "weaker/{}, {at}: NOT TRIED, only on x86", part.name);
        }
    }
    sites.sort_by_key(|(site, _)| (site.place.file(), site.place.line(), site.failure));
    for (site, op) in &sites {
        let from = if site.failure { op.failure } else { op.order };
        for order in weaker_than(*site, op) {
            let settings = Settings {
                other: Some(Other {
                    site: *site,
                    order: *order,
                }),
                ..Settings::default()
            };
            let find = |memory| {
                let tried = |named: &&Named| !named.leaves_out(memory);
                cases().filter(tried).find_map(|named| {
                    let outcome = search(memory, &*(named.make)(), settings);
                    outcome.failure.map(|failure| (named.name, failure))
                })
            };
            let found = find(LANGUAGE);
            let at = place(site.place);
            let _ = write!(out, "weaker/{}, {at}, {from:?} -> {order:?}: ", part.name);
            let _ = match found {
                Some((name, failure)) => writeln!(out, "{name}: {}", failure.what),
                None => {
                    good = false;
                    writeln!(out, "NOTHING GOES WRONG")
                }
            };
            // The other orders make no difference there.
            if from == SeqCst {
                let _ = match find(X86) {
                    Some((name, failure)) => writeln!(out, "    x86: {name}: {}", failure.what),
                    None => writeln!(out, "    x86: nothing goes wrong"),
                };
            }
        }
    }
    good
}

pub fn replay(name: &str, memory: &str, moves: &str, weaker: &[&str]) -> bool {
    let (parts, narrow) = (parts(), narrow());
    let named = name.split_once('/').and_then(|(part, name)| {
        let few = narrow.iter().filter(|_| part == "ticket-runs-over");
        let cases = parts
            .iter()
            .filter(|p| p.name == part)
            .flat_map(|p| &p.cases);
        cases.chain(few).find(|named| named.name == name)
    });
    let Some(named) = named else {
        println!("no such case");
        return false;
    };
    let moves = moves.split(',').filter(|text| !text.is_empty());
    let moves: Result<Vec<Move>, _> = moves.map(str::parse).collect();
    let Ok(moves) = moves else {
        println!("the moves are numbers with commas between them, as a failure prints them");
        return false;
    };
    let case = (named.make)();
    let mut settings = Settings::default();
    if let [at, order] = weaker {
        let found = search(memory, &*case, settings).sites;
        let found = found.iter().find_map(|(site, _)| {
            let orders = [Relaxed, Acquire, Release, AcqRel, SeqCst];
            let order = orders.into_iter().find(|o| format!("{o:?}") == *order)?;
            let site = *site;
            (place(site.place) == *at).then_some(Other { site, order })
        });
        if found.is_none() {
            println!("no such order at this place");
            return false;
        }
        settings.other = found;
    }
    for line in steps(memory, &*case, settings, &moves) {
        println!("{line}");
    }
    true
}

/// The tries with names: the result in question, and all results against the axioms.
fn small(out: &mut Out) -> bool {
    let mut good = true;
    let _ = writeln!(out, "small: name, result, x86 and the language (states)");
    for row in ROWS {
        let case = Small::new(row.text);
        let known = axioms::results(&case);
        let x86 = search(X86, &case, Settings::default());
        let language = search(LANGUAGE, &case, Settings::default());
        let shown = language.results.contains(row.result);
        let allowed = match (shown, known.from_later.contains(row.result)) {
            (true, _) => Language::Yes,
            (false, true) => Language::Later,
            (false, false) => Language::No,
        };
        let fine = x86.results == known.x86
            && language.results == known.language
            && x86.failure.is_none()
            && language.failure.is_none()
            && x86.results.contains(row.result) == row.x86
            && allowed == row.language;
        good &= fine;
        let _ = writeln!(
            out,
            "  {:26} {:42} {:16} {:3} ({}) {:5?} ({}){}",
            row.name,
            row.text,
            format!("{:?}", row.result),
            if x86.results.contains(row.result) {
                "yes"
            } else {
                "no"
            },
            x86.states,
            allowed,
            language.states,
            if fine { "" } else { "  NOT AS EXPECTED" },
        );
    }
    good
}

/// Small programs as text, see `small.rs`: all their results, and who allows them. `false` if the search
/// and the axioms do not agree.
pub fn show(texts: &[&str]) -> bool {
    let mut good = true;
    for text in texts {
        let case = Small::new(text);
        let known = axioms::results(&case);
        let x86 = search(X86, &case, Settings::default()).results;
        let language = search(LANGUAGE, &case, Settings::default()).results;
        let agree = x86 == known.x86 && language == known.language;
        good &= agree;
        println!(
            "{text}{}",
            if agree { "" } else { "  NOT AS BY THE AXIOMS" }
        );
        let both: BTreeSet<_> = x86.union(&language).chain(&known.from_later).collect();
        for result in both {
            let who = [
                (x86.contains(result), " x86"),
                (language.contains(result), " language"),
                (known.from_later.contains(result), " later"),
            ];
            let who: String = who.iter().filter(|who| who.0).map(|who| who.1).collect();
            println!("  {result:?}{who}");
        }
    }
    good
}

/// A program by chance: 2 to 4 CPUs, 4 to 7 lines, 2 or 3 words.
fn any_program(random: &mut u64) -> Small {
    let mut next = |below: usize| {
        *random ^= *random << 13;
        *random ^= *random >> 7;
        *random ^= *random << 17;
        ((*random >> 20) % below as u64) as usize
    };
    let cpus = 2 + next(3);
    let words = 2 + cpus / 3;
    let mut lines = vec![Vec::new(); cpus];
    for value in 1..=4 + next(4) {
        let (what, orders) = match next(8) {
            0..3 => (Do::Read, [Relaxed, Acquire, SeqCst].as_slice()),
            3..6 => (Do::Write(value), [Relaxed, Release, SeqCst].as_slice()),
            6 => (Do::Fence, [Acquire, Release, AcqRel, SeqCst].as_slice()),
            _ => {
                let both = [Do::Add(10 * value), Do::Exchange(value)];
                let orders = [Relaxed, Acquire, Release, AcqRel, SeqCst].as_slice();
                (both[next(2)], orders)
            }
        };
        let word = next(words);
        let order: Ordering = orders[next(orders.len())];
        lines[next(cpus)].push(Line { what, word, order });
    }
    Small::from_lines(lines)
}

/// All results of programs by chance against the axioms.
fn programs(out: &mut Out, seed: u64, count: usize) -> bool {
    let mut random = seed;
    let (mut results, mut later, mut forbidden) = (0, 0, 0);
    for number in 0..count {
        let case = any_program(&mut random);
        let known = axioms::results(&case);
        let x86 = search(X86, &case, Settings::default());
        let language = search(LANGUAGE, &case, Settings::default());
        results += known.language.len();
        later += usize::from(!known.from_later.is_empty());
        let allowed = |result: &&Vec<usize>| {
            known.language.contains(*result) || known.from_later.contains(*result)
        };
        if !known.x86.iter().all(|result| allowed(&result)) {
            forbidden += 1;
            if out.steps {
                let _ = writeln!(out, "  more on x86 than the rules allow: {:?}", case.cpus);
            }
        }
        if x86.results != known.x86 || language.results != known.language {
            let _ = writeln!(
                out,
                "programs: number {number} is different: {:?}",
                case.cpus
            );
            for (found, known) in [
                (&x86.results, &known.x86),
                (&language.results, &known.language),
            ] {
                let _ = writeln!(out, "  only in the search {:?}", found - known);
                let _ = writeln!(out, "  only by the axioms {:?}", known - found);
            }
            return false;
        }
    }
    let _ = writeln!(
        out,
        "programs: {count} by chance, {results} results by the rules of the language, all as by the \
         axioms, on x86 too; {later} have more results with reads from later writes, {forbidden} \
         give results on x86 that the rules forbid"
    );
    true
}

/// The same results and the same verdicts without the two ways to avoid work.
fn nothing_left_out(out: &mut Out) -> bool {
    let plain = [
        (false, false, "all orders"),
        (true, false, "seen states cut"),
        (false, true, "own steps at once"),
    ];
    let mut good = true;
    let mut compare = |name: &str, case: &dyn Case, sums: &mut [usize; 4]| {
        for memory in [X86, LANGUAGE] {
            let both = search(memory, case, Settings::default());
            sums[3] += both.states;
            for ((merge, eager, way), sum) in plain.iter().zip(&mut *sums) {
                let settings = Settings {
                    merge: *merge,
                    eager: *eager,
                    ..Settings::default()
                };
                let other = search(memory, case, settings);
                *sum += other.states;
                let same = other.results == both.results
                    && other.failure.is_some() == both.failure.is_some()
                    && !other.given_up;
                if !same {
                    let _ = writeln!(out, "{name}, {memory}: DIFFERENT with {way}");
                    good = false;
                }
            }
        }
    };
    let mut sums = [0; 4];
    for row in ROWS {
        compare(row.name, &Small::new(row.text), &mut sums);
    }
    let mut random = 3;
    for number in 0..100 {
        compare(
            &format!("program {number}"),
            &any_program(&mut random),
            &mut sums,
        );
    }
    let small = sums;
    let mut sums = [0; 4];
    for part in parts() {
        for named in part
            .cases
            .iter()
            .filter(|named| ["2x1", "ask 2x1"].contains(&named.name))
        {
            let name = format!("{}/{}", part.name, named.name);
            compare(&name, &*(named.make)(), &mut sums);
        }
    }
    for (what, sums) in [("small tries", small), ("locks", sums)] {
        let [all, cut, own, both] = sums;
        let _ = writeln!(
            out,
            "nothing-left-out, {what}: {all} states with all orders, {cut} with seen states cut, {own} \
             with own steps at once, {both} with both"
        );
    }
    good
}
