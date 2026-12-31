// SPDX-License-Identifier: GPL-2.0-or-later
//! The single order of all sequentially consistent operations, as N4861 has it in [atomics.order]: a
//! total order in which A comes before B if A strongly happens before B, or
//! - A and B are such accesses and A is "coherence-ordered before" B,
//! - A is such an access, coherence-ordered before X, and X happens before the fence B,
//! - the fence A happens before X, and X is coherence-ordered before the access B,
//! - the fence A happens before X, X is coherence-ordered before Y, Y happens before the fence B.
//!
//! It exists if these pairs have no circle. It need not be the order of the steps: the rules allow
//! results in which the two contradict each other.
//!
//! Places in the order of a word are given as 2 * position for a write and + 1 for a read of it. Then A
//! is coherence-ordered before B if its number is smaller. An operation that reads and writes counts
//! with its read towards what follows, and with its write towards what it follows.
//!
//! In here all these numbers are larger by 2. So 0 is left for what lies before every write that is
//! still kept.

use crate::hash::Hasher;
use crate::model::{FLOWS, Refused, WORDS};

const NONE: u8 = u8::MAX;
/// Events of one flow.
const EVENTS: usize = 64 / FLOWS;

#[derive(Clone, Copy)]
enum Kind {
    Access {
        word: u8,
        from: u8,
        to: u8,
    },
    Fence {
        /// The last place of each word that happens before it.
        before: [u8; WORDS],
        /// The first place of each word of an access that it happens before.
        after: [u8; WORDS],
    },
}

#[derive(Clone, Copy)]
struct Event {
    /// Flow * `EVENTS` + count, so that it does not depend on the order of the steps.
    number: u8,
    /// All that have to come after it, bits.
    later: u64,
    kind: Kind,
}

/// In the order of the numbers.
#[derive(Default)]
pub struct Single(Vec<Event>);

impl Clone for Single {
    fn clone(&self) -> Self {
        Self(self.0.clone())
    }

    fn clone_from(&mut self, other: &Self) {
        self.0.clone_from(&other.0);
    }
}

fn bits(mut bits: u64) -> impl Iterator<Item = u8> {
    std::iter::from_fn(move || {
        let bit = bits.trailing_zeros() as u8;
        bits &= bits.wrapping_sub(1);
        (bit < 64).then_some(bit)
    })
}

impl Single {
    /// The number of the next event of this flow.
    pub fn next(&self, flow: usize) -> u8 {
        let of_flow = |event: &&Event| usize::from(event.number) / EVENTS == flow;
        let count = self.0.iter().filter(of_flow).count();
        assert!(
            count < EVENTS,
            "too many sequentially consistent operations"
        );
        (flow * EVENTS + count) as u8
    }

    fn insert(&mut self, number: u8, kind: Kind) {
        let index = self.0.partition_point(|event| event.number < number);
        let later = 0;
        self.0.insert(
            index,
            Event {
                number,
                later,
                kind,
            },
        );
    }

    fn later(&self, number: u8) -> u64 {
        let event = self.0.iter().find(|event| event.number == number);
        event.expect("the event exists").later
    }

    /// `first` comes before `second`.
    fn add(&mut self, first: u8, second: u8) -> Result<(), Refused> {
        let more = self.later(second) | 1 << second;
        if more >> first & 1 != 0 {
            return Err(Refused::Impossible);
        }
        for event in &mut self.0 {
            if event.number == first || event.later >> first & 1 != 0 {
                event.later |= more;
            }
        }
        Ok(())
    }

    fn add_all(&mut self, first: u64, second: u8) -> Result<(), Refused> {
        bits(first).try_for_each(|first| self.add(first, second))
    }

    /// Any access to a word. `event` if it is sequentially consistent itself. `fences` happen before
    /// it.
    pub fn access(
        &mut self,
        event: Option<u8>,
        word: usize,
        places: [u8; 2],
        fences: u64,
        strongly: u64,
    ) -> Result<(), Refused> {
        let [from, to] = places.map(|place| place + 2);
        let mut earlier = 0;
        let mut later = 0;
        for other in &self.0 {
            let bit = 1 << other.number;
            match &other.kind {
                Kind::Access {
                    word: at,
                    from: other_from,
                    to: other_to,
                } if usize::from(*at) == word => {
                    earlier |= if *other_from < to { bit } else { 0 };
                    later |= if from < *other_to { bit } else { 0 };
                }
                Kind::Access { .. } => {}
                Kind::Fence { before, after } => {
                    earlier |= if after[word] < to { bit } else { 0 };
                    later |= if from < before[word] { bit } else { 0 };
                }
            }
        }
        if let Some(event) = event {
            let word = word as u8;
            self.insert(event, Kind::Access { word, from, to });
            self.add_all(earlier | strongly, event)?;
        }
        let own = event.map_or(0, |event| 1 << event);
        for second in bits(later) {
            self.add_all(own | fences, second)?;
        }
        for other in &mut self.0 {
            if let Kind::Fence { after, .. } = &mut other.kind
                && fences >> other.number & 1 != 0
            {
                after[word] = after[word].min(from);
            }
        }
        Ok(())
    }

    /// A fence. `at` is what happens before it.
    pub fn fence(&mut self, event: u8, at: &[u8; WORDS], strongly: u64) -> Result<(), Refused> {
        let at = at.map(|place| place + 2);
        let mut earlier = strongly;
        for other in &self.0 {
            let before = match &other.kind {
                Kind::Access { word, from, .. } => *from < at[usize::from(*word)],
                Kind::Fence { after, .. } => after.iter().zip(&at).any(|(after, at)| after < at),
            };
            earlier |= if before { 1 << other.number } else { 0 };
        }
        self.insert(
            event,
            Kind::Fence {
                before: at,
                after: [NONE; WORDS],
            },
        );
        self.add_all(earlier, event)
    }

    fn places(&mut self, word: usize) -> impl Iterator<Item = &mut u8> {
        self.0.iter_mut().flat_map(move |event| {
            let places = match &mut event.kind {
                Kind::Access { word: at, from, to } if usize::from(*at) == word => {
                    [Some(from), Some(to)]
                }
                Kind::Access { .. } => [None, None],
                Kind::Fence { before, after } => [Some(&mut before[word]), Some(&mut after[word])],
            };
            places.into_iter().flatten().filter(|place| **place != NONE)
        })
    }

    /// A write was put in front of what has been at `at`.
    pub fn moved(&mut self, word: usize, at: u8) {
        for place in self.places(word) {
            if *place >= at + 2 {
                *place += 2;
            }
        }
    }

    /// The first `gone / 2` writes of the word are gone.
    pub fn forget(&mut self, word: usize, gone: u8) {
        for place in self.places(word) {
            *place = if *place < gone + 2 { 0 } else { *place - gone };
        }
    }

    pub fn hash(&self, words: usize, hasher: &mut Hasher) {
        for event in &self.0 {
            hasher.words(&[u64::from(event.number), event.later]);
            match &event.kind {
                Kind::Access { word, from, to } => hasher.bytes(&[*word, *from, *to]),
                Kind::Fence { before, after } => {
                    hasher.bytes(&before[..words]);
                    hasher.bytes(&after[..words]);
                }
            }
        }
        hasher.word(self.0.len() as u64);
    }
}
