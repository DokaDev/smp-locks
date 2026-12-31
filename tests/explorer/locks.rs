// SPDX-License-Identifier: GPL-2.0-or-later
//! Cases for any lock.

use std::marker::PhantomData;

use two_at_once::memory::{Memory, Plain};
use two_at_once::ticket::Ticket;
use two_at_once::{Lock, TryLock};

use crate::flows::{Alone, Case, Explored, say};

/// Every CPU takes the lock `ROUNDS` times and adds 1 to a plain word each time.
pub struct Count<L: Lock<M>, const CPUS: usize, const ROUNDS: usize, M: Memory = Explored> {
    lock: L,
    places: [L::Place; CPUS],
    count: Alone,
    memory: PhantomData<M>,
}

impl<L: Lock<M>, const CPUS: usize, const ROUNDS: usize, M: Memory> Count<L, CPUS, ROUNDS, M> {
    pub fn new() -> Self {
        Self::with(L::NEW)
    }

    pub fn with(lock: L) -> Self {
        Self {
            lock,
            places: [const { L::NEW_PLACE }; CPUS],
            count: Alone::ZERO,
            memory: PhantomData,
        }
    }
}

impl<L: Lock<M>, const CPUS: usize, const ROUNDS: usize, M: Memory> Case
    for Count<L, CPUS, ROUNDS, M>
{
    fn cpus(&self) -> usize {
        CPUS
    }

    fn cpu(&self, me: usize) {
        let place = &self.places[me];
        for _ in 0..ROUNDS {
            // SAFETY: each CPU has its own place, and whether the lock keeps the others away from the
            // count is what is tried.
            unsafe {
                self.lock.lock(place);
                self.count.write(self.count.read() + 1);
                self.lock.unlock(place);
            }
        }
    }

    fn end(&self, _said: &mut Vec<usize>) {
        // SAFETY: all have ended.
        assert_eq!(unsafe { self.count.read() }, CPUS * ROUNDS, "additions");
    }
}

/// Two CPUs take a ticket lock, a third one looks how many hold it or wait.
pub struct Counted {
    lock: Ticket<Explored>,
}

impl Counted {
    pub fn new() -> Self {
        Self { lock: Ticket::NEW }
    }
}

impl Case for Counted {
    fn cpus(&self) -> usize {
        3
    }

    fn cpu(&self, me: usize) {
        if me == 2 {
            assert!(self.lock.count() <= 2, "more than there are");
            return;
        }
        // SAFETY: there is no place, and the lock is given back at once.
        unsafe {
            self.lock.lock(&());
            self.lock.unlock(&());
        }
    }
}

/// The first CPU waits for the lock, the others only ask for it, `ROUNDS` times each. The result is who
/// got it.
pub struct Ask<L: TryLock<M>, const CPUS: usize, const ROUNDS: usize, M: Memory = Explored> {
    lock: L,
    places: [L::Place; CPUS],
    count: Alone,
    memory: PhantomData<M>,
}

impl<L: TryLock<M>, const CPUS: usize, const ROUNDS: usize, M: Memory> Ask<L, CPUS, ROUNDS, M> {
    pub fn new() -> Self {
        Self {
            lock: L::NEW,
            places: [const { L::NEW_PLACE }; CPUS],
            count: Alone::ZERO,
            memory: PhantomData,
        }
    }
}

impl<L: TryLock<M>, const CPUS: usize, const ROUNDS: usize, M: Memory> Case
    for Ask<L, CPUS, ROUNDS, M>
{
    fn cpus(&self) -> usize {
        CPUS
    }

    fn cpu(&self, me: usize) {
        let place = &self.places[me];
        for _ in 0..ROUNDS {
            // SAFETY: as in `Count`.
            unsafe {
                let has = if me == 0 {
                    self.lock.lock(place);
                    true
                } else {
                    self.lock.try_lock(place)
                };
                if has {
                    self.count.write(self.count.read() + 1);
                    self.lock.unlock(place);
                }
                say(usize::from(has));
            }
        }
    }

    fn end(&self, said: &mut Vec<usize>) {
        // SAFETY: all have ended.
        let count = unsafe { self.count.read() };
        assert_eq!(count, said.iter().sum::<usize>(), "additions");
    }
}
