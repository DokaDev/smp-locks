// SPDX-License-Identifier: GPL-2.0-or-later
//! Runs the library through all orders of steps, with two kinds of memory.
//!
//! Without arguments all that takes seconds. `list` names everything, a name or its beginning runs
//! that alone, and what takes long only its whole name. `replay <case> <memory> <moves> [<place>
//! <order>]` shows one order of steps, as a failure prints it. `show <program>...` gives all results of
//! small programs like "x=1 y | y=1 x".

mod axioms;
mod cases;
mod flows;
mod gives_up;
mod hash;
mod interrupts;
mod jobs;
mod locks;
mod model;
mod narrow;
mod orders;
mod queues;
mod search;
mod single;
mod small;
mod stacks;
mod stocks;
mod structures;
mod table;
mod views;
mod without;

use std::env;
use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    let words: Vec<&str> = args.iter().map(String::as_str).collect();
    let good = match words[..] {
        ["list"] => {
            for job in jobs::all() {
                let note = match (job.name.as_str(), job.long) {
                    // With that much it was not done.
                    ("mcs/4x2", _) => "  (long, takes more than 2.9 GB of memory)",
                    (_, true) => "  (long)",
                    (_, false) => "",
                };
                println!("{}{note}", job.name);
            }
            true
        }
        ["replay", case, memory, moves, ref weaker @ ..] => {
            jobs::replay(case, memory, moves, weaker)
        }
        ["show", ref texts @ ..] => jobs::show(texts),
        ref names => jobs::run(names),
    };
    if good {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
