// SPDX-License-Identifier: GPL-2.0-or-later
//! Small tries with a few words, written as text. The CPUs stand next to each other, with `|` between
//! them:
//!
//! - `x=1` writes 1 to x, `x` reads x, `x+1` adds, `x~1` exchanges, `f` is a fence
//! - with `.a` acquire, `.r` release, `.b` both, `.s` sequentially consistent, else relaxed
//!
//! The result are the values that were read, in this order, then the last values of the words that
//! are written more than once.

use std::sync::atomic::Ordering::{self, AcqRel, Acquire, Relaxed, Release, SeqCst};

use two_at_once::memory::{Memory, Word};

use crate::flows::{Case, Explored, Shared, say};

const WORDS: usize = 6;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Do {
    Read,
    Write(usize),
    Add(usize),
    Exchange(usize),
    Fence,
}

#[derive(Clone, Copy, Debug)]
pub struct Line {
    pub what: Do,
    pub word: usize,
    pub order: Ordering,
}

pub struct Small {
    pub cpus: Vec<Vec<Line>>,
    words: [Shared; WORDS],
}

impl Small {
    pub fn new(text: &str) -> Self {
        let mut names = Vec::new();
        let cpus = text.split('|').map(|cpu| {
            cpu.split_whitespace()
                .map(|line| parse(line, &mut names))
                .collect()
        });
        Self::from_lines(cpus.collect())
    }

    pub fn from_lines(cpus: Vec<Vec<Line>>) -> Self {
        Self {
            cpus,
            words: [const { Shared::ZERO }; WORDS],
        }
    }

    /// The words whose last value belongs to the result.
    pub fn written_twice(&self) -> impl Iterator<Item = usize> {
        (0..WORDS).filter(|word| {
            let lines = self.cpus.iter().flatten();
            let writes = lines
                .filter(|line| line.word == *word && !matches!(line.what, Do::Read | Do::Fence));
            writes.count() > 1
        })
    }
}

fn parse(line: &str, names: &mut Vec<char>) -> Line {
    let (line, order) = line.split_once('.').unwrap_or((line, ""));
    let order = match order {
        "" => Relaxed,
        "a" => Acquire,
        "r" => Release,
        "b" => AcqRel,
        "s" => SeqCst,
        _ => panic!("no such order: {order}"),
    };
    let mut rest = line.chars();
    let name = rest.next().expect("a line has a word");
    if name == 'f' {
        let (what, word) = (Do::Fence, WORDS);
        return Line { what, word, order };
    }
    let word = names.iter().position(|known| *known == name);
    let word = word.unwrap_or_else(|| {
        names.push(name);
        names.len() - 1
    });
    let kind = rest.next();
    let value = || rest.as_str().parse().expect("a value");
    let what = match kind {
        None => Do::Read,
        Some('=') => Do::Write(value()),
        Some('+') => Do::Add(value()),
        Some('~') => Do::Exchange(value()),
        Some(other) => panic!("no such operation: {other}"),
    };
    Line { what, word, order }
}

impl Case for Small {
    fn cpus(&self) -> usize {
        self.cpus.len()
    }

    fn cpu(&self, me: usize) {
        for line in &self.cpus[me] {
            let word = self.words.get(line.word);
            let word = || word.expect("the line has a word");
            match line.what {
                Do::Read => say(word().load(line.order)),
                Do::Write(value) => word().store(value, line.order),
                Do::Add(value) => say(word().fetch_add(value, line.order)),
                Do::Exchange(value) => say(word().swap(value, line.order)),
                Do::Fence => Explored::fence(line.order),
            }
        }
    }

    fn end(&self, said: &mut Vec<usize>) {
        said.extend(
            self.written_twice()
                .map(|word| self.words[word].load(Relaxed)),
        );
    }
}
