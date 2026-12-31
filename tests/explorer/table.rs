// SPDX-License-Identifier: GPL-2.0-or-later
//! The small tries that have names, each with one result and whether it is allowed.

/// What the rules of the language say.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Language {
    Yes,
    No,
    /// Yes, but only with a read that gets its value from a later write. The search does not show it.
    Later,
}

pub struct Row {
    pub name: &'static str,
    pub text: &'static str,
    /// What was read, then the last values of the words written more than once.
    pub result: &'static [usize],
    pub x86: bool,
    pub language: Language,
}

const fn row(
    name: &'static str,
    text: &'static str,
    result: &'static [usize],
    x86: bool,
    language: Language,
) -> Row {
    Row {
        name,
        text,
        result,
        x86,
        language,
    }
}

use Language::{Later, No, Yes};

pub const ROWS: &[Row] = &[
    // Store buffering.
    row("SB", "x=1 y | y=1 x", &[0, 0], true, Yes),
    row(
        "SB release, acquire",
        "x=1.r y.a | y=1.r x.a",
        &[0, 0],
        true,
        Yes,
    ),
    row(
        "SB single order",
        "x=1.s y.s | y=1.s x.s",
        &[0, 0],
        false,
        No,
    ),
    row(
        "SB only writes in it",
        "x=1.s y.a | y=1.s x.a",
        &[0, 0],
        false,
        Yes,
    ),
    row("SB fences", "x=1 f.s y | y=1 f.s x", &[0, 0], false, No),
    row("SB one fence", "x=1 f.s y | y=1 x", &[0, 0], true, Yes),
    row(
        "SB weaker fences",
        "x=1 f.b y | y=1 f.b x",
        &[0, 0],
        true,
        Yes,
    ),
    row(
        "SB exchange",
        "x~1.s y.s | y~1.s x.s",
        &[0, 0, 0, 0],
        false,
        No,
    ),
    row(
        "SB exchange of others",
        "x=1 z~1.s y | y=1 w~1.s x",
        &[0, 0, 0, 0],
        false,
        Yes,
    ),
    row("SB+rfi", "x=1 x y | y=1 y x", &[1, 0, 1, 0], true, Yes),
    // The rules forbid what x86 does. An error in their text: issue 3941 of the library working group.
    row(
        "SB+rfi reads in it",
        "x=1 x.s y.s | y=1 y.s x.s",
        &[1, 0, 1, 0],
        true,
        No,
    ),
    row("n6", "x=1 x y | y=2 x=2", &[1, 0, 1], true, Yes),
    // Message passing.
    row("MP", "x=1 y=1 | y x", &[1, 0], false, Yes),
    row(
        "MP release, acquire",
        "x=1 y=1.r | y.a x",
        &[1, 0],
        false,
        No,
    ),
    row("MP only release", "x=1 y=1.r | y x", &[1, 0], false, Yes),
    row("MP only acquire", "x=1 y=1 | y.a x", &[1, 0], false, Yes),
    row("MP fences", "x=1 f.r y=1 | y f.a x", &[1, 0], false, No),
    row(
        "MP fence, acquire",
        "x=1 f.r y=1 | y.a x",
        &[1, 0],
        false,
        No,
    ),
    row(
        "MP release, fence",
        "x=1 y=1.r | y f.a x",
        &[1, 0],
        false,
        No,
    ),
    row(
        "MP only one fence",
        "x=1 f.r y=1 | y x",
        &[1, 0],
        false,
        Yes,
    ),
    // What still belongs to a release.
    row(
        "MP addition between",
        "x=1 y=1.r | y+1 | y.a x",
        &[1, 2, 0],
        false,
        No,
    ),
    row(
        "MP own write between",
        "x=1 y=1.r y=2 | y.a x",
        &[2, 0, 2],
        false,
        Yes,
    ),
    row(
        "MP foreign write between",
        "x=1 y=1.r | y=2 | y.a x",
        &[2, 0, 2],
        false,
        Yes,
    ),
    // Load buffering.
    row("LB", "x y=1 | y x=1", &[1, 1], false, Later),
    row("LB acquire", "x.a y=1 | y.a x=1", &[1, 1], false, Later),
    row(
        "LB release, acquire",
        "x.a y=1.r | y.a x=1.r",
        &[1, 1],
        false,
        No,
    ),
    row("LB one of each", "x.a y=1 | y x=1.r", &[1, 1], false, No),
    // Two writes, or a write and a read.
    row("S", "x=2 y=1 | y x=1", &[1, 2], false, Yes),
    row(
        "S release, acquire",
        "x=2 y=1.r | y.a x=1",
        &[1, 2],
        false,
        No,
    ),
    row("R", "x=1 y=1 | y=2 x", &[0, 2], true, Yes),
    row(
        "R release, acquire",
        "x=1 y=1.r | y=2.r x.a",
        &[0, 2],
        true,
        Yes,
    ),
    row("R fences", "x=1 f.s y=1 | y=2 f.s x", &[0, 2], false, No),
    row(
        "R single order",
        "x=1.s y=1.s | y=2.s x.s",
        &[0, 2],
        false,
        No,
    ),
    row("2+2W", "x=1 y=2 | y=1 x=2", &[1, 1], false, Yes),
    row(
        "2+2W release",
        "x=1.r y=2.r | y=1.r x=2.r",
        &[1, 1],
        false,
        Yes,
    ),
    row(
        "2+2W fences",
        "x=1 f.s y=2 | y=1 f.s x=2",
        &[1, 1],
        false,
        No,
    ),
    row(
        "2+2W single order",
        "x=1.s y=2.s | y=1.s x=2.s",
        &[1, 1],
        false,
        No,
    ),
    // Three and four CPUs.
    row("WRC", "x=1 | x y=1 | y x", &[1, 1, 0], false, Yes),
    row(
        "WRC release, acquire",
        "x=1 | x y=1.r | y.a x",
        &[1, 1, 0],
        false,
        No,
    ),
    row("ISA2", "x=1 y=1 | y z=1 | z x", &[1, 1, 0], false, Yes),
    row(
        "ISA2 release, acquire",
        "x=1 y=1.r | y.a z=1.r | z.a x",
        &[1, 1, 0],
        false,
        No,
    ),
    row(
        "ISA2 fences outside",
        "x=1 f.s y=1 | y z=1 | z f.s x",
        &[1, 1, 0],
        false,
        Yes,
    ),
    row("RWC", "x=1 | x y | y=1 x", &[1, 0, 0], true, Yes),
    row(
        "RWC fences",
        "x=1 | x f.s y | y=1 f.s x",
        &[1, 0, 0],
        false,
        No,
    ),
    row(
        "RWC single order",
        "x=1.s | x.s y.s | y=1.s x.s",
        &[1, 0, 0],
        false,
        No,
    ),
    row(
        "W+RWC fences",
        "x=1 z=1.r | z.a f.s y | y=1 f.s x",
        &[1, 0, 0],
        false,
        No,
    ),
    row(
        "Z6.U",
        "x=1.s y=1.r | y+1.s y | y=3.s x.s",
        &[1, 3, 0, 3],
        false,
        Yes,
    ),
    row("IRIW", "x=1 | y=1 | x y | y x", &[1, 0, 1, 0], false, Yes),
    row(
        "IRIW release, acquire",
        "x=1.r | y=1.r | x.a y.a | y.a x.a",
        &[1, 0, 1, 0],
        false,
        Yes,
    ),
    row(
        "IRIW fences",
        "x=1 | y=1 | x f.s y | y f.s x",
        &[1, 0, 1, 0],
        false,
        No,
    ),
    row(
        "IRIW single order",
        "x=1.s | y=1.s | x.s y.s | y.s x.s",
        &[1, 0, 1, 0],
        false,
        No,
    ),
    row(
        "IRIW reads in it",
        "x=1 | y=1 | x.s y.s | y.s x.s",
        &[1, 0, 1, 0],
        false,
        No,
    ),
    row(
        "IRIW first reads outside",
        "x=1.s | y=1.s | x.a y.s | y.a x.s",
        &[1, 0, 1, 0],
        false,
        Yes,
    ),
    // One word.
    row("CoRR", "x=1 | x x", &[1, 0], false, No),
    row(
        "CoRR two readers",
        "x=1 | x=2 | x x | x x",
        &[1, 2, 2, 1, 2],
        false,
        No,
    ),
    row("CoWW", "x=1 x=2 | x x", &[2, 1, 2], false, No),
    row("CoRW", "x x=1 | x=2", &[2, 2], false, No),
    row("CoWR", "x=1 x | x=2", &[2, 1], false, No),
    row("additions", "x+1 | x+1", &[0, 0, 1], false, No),
];
