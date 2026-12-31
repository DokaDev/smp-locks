// SPDX-License-Identifier: GPL-2.0-or-later
//! Goes through all orders of steps of a case.

use std::collections::{BTreeSet, HashMap, VecDeque};
use std::fmt::{self, Write as _};
use std::num::ParseIntError;
use std::panic::Location;
use std::rc::Rc;
use std::str::FromStr;
use std::sync::atomic::Ordering::{self, AcqRel, Acquire, Relaxed, Release, SeqCst};

use crate::flows::{Case, Flows, Op, Stop, What, name_of};
use crate::hash::{BuildAsItIs, Hasher};
use crate::model::{FLOWS, Model, Refused, Start};

/// One of the orders in the source, and what the memory gets instead.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Other {
    pub site: Site,
    pub order: Ordering,
}

/// A place in the source that names an order.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Site {
    pub place: &'static Location<'static>,
    /// The second order of a compare and exchange.
    pub failure: bool,
}

#[derive(Clone, Copy)]
pub struct Settings {
    /// A state that was seen before is not looked at again.
    pub merge: bool,
    /// Steps that touch nothing of other CPUs are done at once.
    pub eager: bool,
    /// The steps nearest to the start first. Takes more memory, and finds the shortest way to a
    /// failure.
    pub breadth: bool,
    /// Gives up after so many states.
    pub limit: usize,
    pub other: Option<Other>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            merge: true,
            eager: true,
            breadth: false,
            limit: 30_000_000,
            other: None,
        }
    }
}

/// Who does the next step, and how. From `FLOWS` on it is the queue of a CPU.
///
/// As text: the number of the flow, or `q` and the number of the CPU, and `:` with the way if that is
/// not 0.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Move {
    who: u8,
    way: u8,
}

impl fmt::Display for Move {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match usize::from(self.who).checked_sub(FLOWS) {
            Some(cpu) => write!(f, "q{cpu}"),
            None if self.way == 0 => write!(f, "{}", self.who),
            None => write!(f, "{}:{}", self.who, self.way),
        }
    }
}

impl FromStr for Move {
    type Err = ParseIntError;

    fn from_str(text: &str) -> Result<Self, ParseIntError> {
        if let Some(cpu) = text.strip_prefix('q') {
            let who = FLOWS as u8 + cpu.parse::<u8>()?;
            return Ok(Self { who, way: 0 });
        }
        let (who, way) = text.split_once(':').unwrap_or((text, "0"));
        Ok(Self {
            who: who.parse()?,
            way: way.parse()?,
        })
    }
}

#[derive(Debug)]
pub struct Failure {
    pub what: String,
    pub moves: Vec<Move>,
}

#[derive(Default)]
pub struct Outcome {
    pub states: usize,
    pub steps: usize,
    pub ends: usize,
    pub results: BTreeSet<Vec<usize>>,
    pub failure: Option<Failure>,
    /// The limit was reached: not all orders were looked at.
    pub given_up: bool,
    /// The orders that the source names, as far as something came by, each with an operation there.
    pub sites: Vec<(Site, Op)>,
}

struct State<M> {
    memory: M,
    stops: [Option<Rc<Stop>>; FLOWS],
    /// CPUs with interrupts off, bits.
    off: u8,
    /// Flow and value, in the order of the flows.
    said: Vec<(usize, usize)>,
}

impl<M: Model> Clone for State<M> {
    fn clone(&self) -> Self {
        Self {
            memory: self.memory.clone(),
            stops: self.stops.clone(),
            off: self.off,
            said: self.said.clone(),
        }
    }

    fn clone_from(&mut self, other: &Self) {
        self.memory.clone_from(&other.memory);
        self.stops.clone_from(&other.stops);
        self.off = other.off;
        self.said.clone_from(&other.said);
    }
}

enum Broken {
    Impossible,
    /// There is a word, a fence or an order that the memory was not made for. Begin again.
    New,
    Wrong(String),
}

/// A state whose moves are not all done yet.
struct Open<M> {
    state: State<M>,
    number: u32,
    moves: Vec<Move>,
}

pub struct Search<'a, M> {
    flows: Flows<'a>,
    cpus: usize,
    settings: Settings,
    fences: bool,
    single_order: bool,
    words: usize,
    plains: usize,
    sites: Vec<(Site, Op)>,
    log: Option<Vec<String>>,
    spare: Vec<State<M>>,
}

impl<'a, M: Model> Search<'a, M> {
    pub fn new(case: &'a dyn Case, settings: Settings) -> Self {
        let flows = Flows::new(case);
        assert!(flows.count() <= FLOWS, "too many CPUs and interrupts");
        Self {
            flows,
            cpus: case.cpus(),
            settings,
            fences: false,
            single_order: false,
            words: 0,
            plains: 0,
            sites: Vec::new(),
            log: None,
            spare: Vec::new(),
        }
    }

    /// All orders of steps, or the first one that fails.
    pub fn all(&mut self) -> Outcome {
        loop {
            if let Some(outcome) = self.try_all() {
                return Outcome {
                    sites: self.sites.clone(),
                    ..outcome
                };
            }
        }
    }

    /// `runs` orders of steps, chosen by chance.
    pub fn some(&mut self, seed: u64, runs: usize) -> Outcome {
        let mut outcome = Outcome::default();
        let mut random = seed;
        let mut run = 0;
        while run < runs {
            let mut moves = Vec::new();
            match self.one(&mut random, &mut moves, &mut outcome) {
                Ok(()) => run += 1,
                Err(Broken::New) => {}
                Err(Broken::Impossible) => unreachable!("such ways are passed over"),
                Err(Broken::Wrong(what)) => {
                    outcome.failure = Some(Failure { what, moves });
                    break;
                }
            }
        }
        outcome.sites = self.sites.clone();
        outcome
    }

    fn one(
        &mut self,
        random: &mut u64,
        path: &mut Vec<Move>,
        outcome: &mut Outcome,
    ) -> Result<(), Broken> {
        let mut state = self.begin()?;
        loop {
            let mut moves = self.moves(&state);
            if moves.is_empty() {
                outcome.ends += 1;
                let result = self.finish(&state).map_err(Broken::Wrong)?;
                outcome.results.insert(result);
                return Ok(());
            }
            loop {
                // Xorshift.
                *random ^= *random << 13;
                *random ^= *random >> 7;
                *random ^= *random << 17;
                let index = (*random % moves.len() as u64) as usize;
                let next = moves.swap_remove(index);
                let mut child = state.clone();
                path.push(next);
                match self.step(&mut child, next) {
                    Ok(()) => state = child,
                    Err(Broken::Impossible) => {
                        path.pop();
                        continue;
                    }
                    Err(broken) => return Err(broken),
                }
                break;
            }
            outcome.steps += 1;
            state.memory.tidy();
        }
    }

    /// Runs these moves and says what happens, step by step. Moves that are missing at the end are
    /// not made up.
    pub fn replay(&mut self, moves: &[Move]) -> Vec<String> {
        loop {
            self.log = Some(Vec::new());
            match self.replay_once(moves) {
                Err(Broken::New) => {}
                Err(Broken::Impossible) => {
                    self.note("this move does not exist here".into());
                    break;
                }
                Err(Broken::Wrong(what)) => {
                    self.note(what);
                    break;
                }
                Ok(state) => {
                    self.explain(&state);
                    break;
                }
            }
        }
        self.log.take().unwrap_or_default()
    }

    fn replay_once(&mut self, moves: &[Move]) -> Result<State<M>, Broken> {
        let mut state = self.begin()?;
        for next in moves {
            if !self.moves(&state).contains(next) {
                return Err(Broken::Impossible);
            }
            self.step(&mut state, *next)?;
            state.memory.tidy();
        }
        if self.moves(&state).is_empty() {
            self.finish(&state).map_err(Broken::Wrong)?;
        }
        Ok(state)
    }

    fn note(&mut self, line: String) {
        if let Some(log) = &mut self.log {
            log.push(line);
        }
    }

    /// Where the flows are.
    fn explain(&mut self, state: &State<M>) {
        for flow in 0..self.flows.count() {
            let op = Self::op(state, flow);
            let line = match op.what {
                What::End => continue,
                What::Begin => format!("{} has not begun", self.name(flow)),
                _ => format!("{} is at {}", self.name(flow), place(op.site)),
            };
            self.note(line);
        }
    }

    fn name(&self, flow: usize) -> String {
        if flow < self.cpus {
            format!("CPU {flow}")
        } else {
            format!("interrupt on CPU {}", self.flows.cpu(flow))
        }
    }

    fn op(state: &State<M>, flow: usize) -> Op {
        state.stops[flow].as_ref().expect("the flow exists").op
    }

    fn begin(&mut self) -> Result<State<M>, Broken> {
        let mut stops = [const { None }; FLOWS];
        for (flow, stop) in stops[..self.flows.count()].iter_mut().enumerate() {
            *stop = Some(Rc::new(self.flows.start(flow)));
        }
        let [words, plains] = self.flows.first_values();
        (self.words, self.plains) = (words.len(), plains.len());
        let start = Start {
            cpus: (0..self.flows.count()).map(|f| self.flows.cpu(f)).collect(),
            words,
            plains,
            fences: self.fences,
            single_order: self.single_order,
        };
        let mut state = State {
            memory: M::new(&start),
            stops,
            off: 0,
            said: Vec::new(),
        };
        for flow in 0..self.flows.count() {
            self.look_at(&mut state, flow)?;
        }
        self.settle(&mut state)?;
        state.memory.tidy();
        Ok(state)
    }

    /// An operation that a flow is about to do for the first time.
    fn look_at(&mut self, state: &mut State<M>, flow: usize) -> Result<(), Broken> {
        let stop = state.stops[flow].as_ref().expect("the flow exists");
        let written = stop.op;
        let mut op = written;
        let has_order = !matches!(
            op.what,
            What::Read
                | What::Write(_)
                | What::Pause
                | What::Say(_)
                | What::Interrupts(_)
                | What::Begin
                | What::End
                | What::Panicked
        );
        if has_order {
            for failure in [false, true] {
                if failure && !matches!(op.what, What::CompareExchange(..)) {
                    continue;
                }
                let place = op.site;
                let site = Site { place, failure };
                if !self.sites.iter().any(|(known, _)| *known == site) {
                    self.sites.push((site, written));
                }
                if let Some(other) = self.settings.other
                    && other.site == site
                {
                    if failure {
                        op.failure = other.order;
                    } else {
                        op.order = other.order;
                    }
                    // Nobody else has this one yet.
                    let stop = state.stops[flow].as_mut().and_then(Rc::get_mut);
                    stop.expect("the stop is new").op = op;
                }
            }
            let fence = op.what == What::Fence;
            let single = op.order == SeqCst || op.failure == SeqCst;
            if fence && !self.fences || single && !self.single_order {
                self.fences |= fence;
                self.single_order |= single;
                return Err(Broken::New);
            }
        }
        let [words, plains] = self.flows.first_values_count();
        if words != self.words || plains != self.plains {
            return Err(Broken::New);
        }
        if op.what == What::Panicked {
            return Err(Broken::Wrong(self.flows.panic()));
        }
        Ok(())
    }

    /// Whether an interrupt runs on the CPU of this flow, which is not it.
    fn cut_off(&self, state: &State<M>, flow: usize) -> bool {
        flow < self.cpus
            && self.interrupt_of(flow).is_some_and(|interrupt| {
                !matches!(Self::op(state, interrupt).what, What::Begin | What::End)
            })
    }

    fn interrupt_of(&self, cpu: usize) -> Option<usize> {
        (self.cpus..self.flows.count()).find(|flow| self.flows.cpu(*flow) == cpu)
    }

    fn can_begin(&self, state: &State<M>, interrupt: usize) -> bool {
        let cpu = self.flows.cpu(interrupt);
        state.off >> cpu & 1 == 0 && Self::op(state, cpu).what != What::End
    }

    fn moves(&self, state: &State<M>) -> Vec<Move> {
        let mut moves = Vec::new();
        for flow in 0..self.flows.count() {
            let op = Self::op(state, flow);
            let ways = match op.what {
                What::End | What::Panicked => 0,
                What::Begin => usize::from(self.can_begin(state, flow)),
                _ if self.cut_off(state, flow) => 0,
                _ => state.memory.ways(flow, &op),
            };
            let who = flow as u8;
            moves.extend((0..ways as u8).map(|way| Move { who, way }));
        }
        for cpu in 0..self.cpus {
            if state.memory.queued(cpu) {
                let who = (FLOWS + cpu) as u8;
                moves.push(Move { who, way: 0 });
            }
        }
        moves
    }

    fn step(&mut self, state: &mut State<M>, next: Move) -> Result<(), Broken> {
        let who = usize::from(next.who);
        if let Some(cpu) = who.checked_sub(FLOWS) {
            let (word, value) = state.memory.write_out(cpu);
            if self.log.is_some() {
                self.note(format!("CPU {cpu}: {} reaches word {word}", name_of(value)));
            }
        } else {
            self.run(state, who, usize::from(next.way))?;
        }
        self.settle(state)
    }

    /// The flow does its operation and goes on until the next one.
    fn run(&mut self, state: &mut State<M>, flow: usize, way: usize) -> Result<(), Broken> {
        let stop = state.stops[flow].take().expect("the flow exists");
        let op = &stop.op;
        let answer = match state.memory.run(flow, op, way) {
            Ok(answer) => answer,
            Err(Refused::Impossible) => return Err(Broken::Impossible),
            Err(Refused::TooMany) => {
                let text = format!(
                    "no end, or too long for the search: {} is at {} again and again",
                    self.name(flow),
                    place(op.site)
                );
                return Err(Broken::Wrong(text));
            }
            Err(Refused::Race) => {
                let text = format!(
                    "{} uses plain word {} at {}, and nothing orders that and another access",
                    self.name(flow),
                    op.word,
                    place(op.site)
                );
                return Err(Broken::Wrong(text));
            }
        };
        match op.what {
            What::Say(value) => {
                let end = state.said.partition_point(|(of, _)| *of <= flow);
                state.said.insert(end, (flow, value));
            }
            What::Interrupts(on) => {
                let bit = 1 << self.flows.cpu(flow);
                state.off = if on {
                    state.off & !bit
                } else {
                    state.off | bit
                };
            }
            _ => {}
        }
        if self.log.is_some() {
            self.note(self.line(flow, op, way, answer));
        }
        state.stops[flow] = Some(Rc::new(self.flows.resume(flow, &stop.image, answer)));
        self.look_at(state, flow)?;
        let at = Self::op(state, flow).what;
        if at == What::End {
            // Not a step of its own: nothing sees it.
            let end = Self::op(state, flow);
            let _ = state.memory.run(flow, &end, 0);
        }
        Ok(())
    }

    fn line(&self, flow: usize, op: &Op, way: usize, answer: usize) -> String {
        let mut line = format!("{}: ", self.name(flow));
        let (word, order) = (op.word, op.order);
        let old = if way > 0 { ", an old value" } else { "" };
        let behind = if way > 0 { ", behind an old value" } else { "" };
        let found = name_of(answer);
        let exchanged = |new: usize| {
            let new = name_of(new);
            format!("word {word}: {found} -> {new}{behind} ({order:?})")
        };
        let _ = match op.what {
            What::Load => write!(line, "reads {found} from word {word}{old} ({order:?})"),
            What::Store(value) => {
                let value = name_of(value);
                write!(line, "writes {value} to word {word}{behind} ({order:?})")
            }
            What::Swap(value) => write!(line, "exchanges {}", exchanged(value)),
            What::Add(value, kept) => {
                let new = answer.wrapping_add(value) & kept;
                write!(line, "adds to {}", exchanged(new))
            }
            What::CompareExchange(expected, new) if expected == answer => {
                write!(line, "exchanges {}", exchanged(new))
            }
            What::CompareExchange(expected, _) => write!(
                line,
                "finds {found} in word {word}, not {}{old} ({:?})",
                name_of(expected),
                op.failure
            ),
            What::Fence => write!(line, "fence ({order:?})"),
            What::Read => write!(line, "reads {found} from plain word {word}"),
            What::Write(value) => {
                write!(line, "writes {} to plain word {word}", name_of(value))
            }
            What::Pause => write!(line, "has waited"),
            What::Say(value) => write!(line, "says {}", name_of(value)),
            What::Interrupts(on) => {
                write!(line, "interrupts {}", if on { "on" } else { "off" })
            }
            What::Begin => write!(line, "begins"),
            What::End => write!(line, "ends"),
            What::Panicked => write!(line, "panics"),
        };
        let _ = write!(line, "  {}", place(op.site));
        line
    }

    /// Does all the steps that touch nothing of other CPUs.
    fn settle(&mut self, state: &mut State<M>) -> Result<(), Broken> {
        if !self.settings.eager {
            return Ok(());
        }
        let mut again = true;
        while again {
            again = false;
            for flow in 0..self.flows.count() {
                while self.own(state, flow) {
                    self.run(state, flow, 0)?;
                    again = true;
                }
            }
        }
        Ok(())
    }

    fn own(&self, state: &State<M>, flow: usize) -> bool {
        let op = Self::op(state, flow);
        match op.what {
            What::End | What::Begin | What::Interrupts(_) | What::Panicked => return false,
            _ if self.cut_off(state, flow) => return false,
            What::Say(_) => return true,
            _ => {}
        }
        let alone = flow >= self.cpus
            || self.interrupt_of(flow).is_none_or(|interrupt| {
                Self::op(state, interrupt).what == What::End || state.off >> flow & 1 != 0
            });
        state.memory.own(flow, &op, alone)
    }

    /// The state has no next step. Returns the result if that is the end, or what is wrong.
    fn finish(&self, state: &State<M>) -> Result<Vec<usize>, String> {
        let waits = |flow: &usize| {
            let what = Self::op(state, *flow).what;
            !matches!(what, What::End | What::Begin)
        };
        let waiting: Vec<_> = (0..self.flows.count())
            .filter(waits)
            .map(|flow| {
                let site = Self::op(state, flow).site;
                format!("{} waits at {}", self.name(flow), place(site))
            })
            .collect();
        if !waiting.is_empty() {
            return Err(format!("nobody can go on: {}", waiting.join(", ")));
        }
        let mut said = state.said.iter().map(|(_, value)| *value).collect();
        let [words, plains] = state.memory.values();
        self.flows.end([&words, &plains], &mut said)?;
        Ok(said)
    }

    fn number_of(&self, state: &State<M>) -> u128 {
        let mut hasher = Hasher::new();
        state.memory.hash(&mut hasher);
        for stop in state.stops.iter().flatten() {
            hasher.word(stop.hash as u64);
            hasher.word((stop.hash >> 64) as u64);
        }
        hasher.word(u64::from(state.off));
        for (flow, value) in &state.said {
            hasher.words(&[*flow as u64, *value as u64]);
        }
        hasher.finish()
    }

    /// `None` if it has to begin again.
    fn try_all(&mut self) -> Option<Outcome> {
        let mut outcome = Outcome::default();
        let mut seen: HashMap<u128, u32, BuildAsItIs> = HashMap::default();
        // For every state how it was reached first, and all steps between states.
        let mut reached: Vec<(u32, Move)> = Vec::new();
        let mut steps: Vec<(u32, u32)> = Vec::new();
        let mut ends: Vec<u32> = Vec::new();
        let mut open: VecDeque<Open<M>> = VecDeque::new();

        let mut from = 0;
        let mut by = Move { who: 0, way: 0 };
        let mut arrived = self.begin();
        loop {
            let wrong = match arrived {
                Ok(state) => {
                    let number = if self.settings.merge {
                        let next = seen.len() as u32;
                        *seen.entry(self.number_of(&state)).or_insert(next)
                    } else {
                        outcome.states as u32
                    };
                    if outcome.steps > 0 {
                        steps.push((from, number));
                    }
                    if number as usize != outcome.states {
                        self.spare.push(state);
                        None
                    } else {
                        outcome.states += 1;
                        reached.push((from, by));
                        let moves = self.moves(&state);
                        if moves.is_empty() {
                            ends.push(number);
                            match self.finish(&state) {
                                Ok(result) => {
                                    outcome.results.insert(result);
                                    self.spare.push(state);
                                    None
                                }
                                Err(what) => Some((number, None, what)),
                            }
                        } else {
                            open.push_back(Open {
                                state,
                                number,
                                moves,
                            });
                            None
                        }
                    }
                }
                Err(Broken::New) => return None,
                Err(Broken::Impossible) => None,
                Err(Broken::Wrong(what)) => {
                    let last = (outcome.steps > 0).then_some(by);
                    Some((from, last, what))
                }
            };
            outcome.ends = ends.len();
            if let Some((number, last, what)) = wrong {
                let mut moves = way_to(&reached, number);
                moves.extend(last);
                outcome.failure = Some(Failure { what, moves });
                return Some(outcome);
            }
            if outcome.states >= self.settings.limit {
                outcome.given_up = true;
                return Some(outcome);
            }

            // The next move of the state that is looked at now.
            let next = loop {
                let (state, breadth) = (open.len(), self.settings.breadth);
                let at = if breadth { 0 } else { state.wrapping_sub(1) };
                let Some(now) = open.get_mut(at) else {
                    break None;
                };
                match now.moves.pop() {
                    Some(next) => break Some((at, next)),
                    None => self.spare.extend(open.remove(at).map(|open| open.state)),
                }
            };
            let Some((at, next)) = next else {
                break;
            };
            let state = &open[at].state;
            let mut child = match self.spare.pop() {
                Some(mut spare) => {
                    spare.clone_from(state);
                    spare
                }
                None => state.clone(),
            };
            (from, by) = (open[at].number, next);
            outcome.steps += 1;
            arrived = self.step(&mut child, next).map(|()| {
                child.memory.tidy();
                child
            });
        }
        if let Some(lost) = without_end(outcome.states, &steps, &ends) {
            let moves = way_to(&reached, lost);
            let what = "no end can be reached any more from here".into();
            outcome.failure = Some(Failure { what, moves });
        }
        Some(outcome)
    }
}

/// The moves from the first state to this one.
fn way_to(reached: &[(u32, Move)], mut number: u32) -> Vec<Move> {
    let mut moves = Vec::new();
    while number != 0 {
        let (from, by) = reached[number as usize];
        moves.push(by);
        number = from;
    }
    moves.reverse();
    moves
}

/// The first state from which no steps lead to an end.
fn without_end(states: usize, steps: &[(u32, u32)], ends: &[u32]) -> Option<u32> {
    // The states before each state, one state after the other.
    let mut begins = vec![0_u32; states + 1];
    for (_, to) in steps {
        begins[*to as usize] += 1;
    }
    let mut sum = 0;
    for begin in &mut begins {
        sum += *begin;
        *begin = sum;
    }
    let mut before = vec![0; steps.len()];
    for (from, to) in steps {
        let slot = &mut begins[*to as usize];
        *slot -= 1;
        before[*slot as usize] = *from;
    }
    let mut good = vec![false; states];
    let mut open = ends.to_vec();
    while let Some(state) = open.pop() {
        if !std::mem::replace(&mut good[state as usize], true) {
            let [from, to] = [state, state + 1].map(|index| begins[index as usize] as usize);
            open.extend(&before[from..to]);
        }
    }
    good.iter().position(|good| !good).map(|state| state as u32)
}

pub fn place(site: &Location) -> String {
    format!("{}:{}", site.file(), site.line())
}

/// The orders that are weaker than the one at this place by one step.
pub fn weaker_than(site: Site, op: &Op) -> &'static [Ordering] {
    let order = if site.failure { op.failure } else { op.order };
    match (order, op.what) {
        (SeqCst, What::Load) => &[Acquire],
        (SeqCst, What::Store(_)) => &[Release],
        (SeqCst, _) if site.failure => &[Acquire],
        (SeqCst, _) => &[AcqRel],
        (AcqRel, _) => &[Acquire, Release],
        (Acquire | Release, _) => &[Relaxed],
        _ => &[],
    }
}
