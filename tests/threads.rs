// SPDX-License-Identifier: GPL-2.0-or-later
//! The locks with threads of the operating system on the real memory. Proves less than the explorer:
//! only what this CPU and this scheduler happen to do.

use std::array;
use std::sync::Barrier;
use std::thread;

use two_at_once::Lock;
use two_at_once::clh::Clh;
use two_at_once::exchange::Exchange;
use two_at_once::mcs::Mcs;
use two_at_once::memory::{Memory, Plain, Real};
use two_at_once::read_first::ReadFirst;
use two_at_once::ticket::Ticket;

/// The real memory, but who waits gives up the CPU: there can be more threads than CPUs, and the one
/// that is next may not be running.
struct Yielding;

impl Memory for Yielding {
    type Word = <Real as Memory>::Word;
    type Plain = <Real as Memory>::Plain;
    type OwnWord = <Real as Memory>::OwnWord;
    type OwnPlain = <Real as Memory>::OwnPlain;

    fn fence(order: std::sync::atomic::Ordering) {
        Real::fence(order);
    }

    fn pause() {
        thread::yield_now();
    }
}

const THREADS: usize = 4;
/// Each thread goes on until it has had the lock so often, and the lock has changed from one thread to
/// another so often. Otherwise they could run one after the other, and nothing would be tried.
const ROUNDS: usize = 20_000;
const CHANGES: usize = 100;

fn count<L: Lock<Yielding>>() {
    let lock = L::NEW;
    let places = [const { L::NEW_PLACE }; THREADS];
    let [count, last, changes] = [const { <Yielding as Memory>::Plain::ZERO }; 3];
    let begin = Barrier::new(THREADS);
    let one = |me: usize| {
        let mut rounds = 0;
        let mut enough = false;
        begin.wait();
        while rounds < ROUNDS || !enough {
            // SAFETY: each thread has its own place, and the plain words are used under the lock only.
            unsafe {
                lock.lock(&places[me]);
                count.write(count.read() + 1);
                if last.read() != me {
                    last.write(me);
                    changes.write(changes.read() + 1);
                }
                enough = changes.read() >= CHANGES;
                lock.unlock(&places[me]);
            }
            rounds += 1;
        }
        rounds
    };
    let rounds: usize = thread::scope(|scope| {
        let one = &one;
        let threads = array::from_fn::<_, THREADS, _>(|me| scope.spawn(move || one(me)));
        threads.map(|thread| thread.join().unwrap()).iter().sum()
    });
    // SAFETY: the threads have ended.
    let (count, changes) = unsafe { (count.read(), changes.read()) };
    println!("{count} rounds, {changes} changes");
    assert_eq!(count, rounds);
}

macro_rules! locks {
    ($($name:ident: $lock:ty,)*) => {
        $(
            #[test]
            fn $name() {
                count::<$lock>();
            }
        )*
    };
}

locks! {
    exchange: Exchange<Yielding>,
    read_first: ReadFirst<Yielding>,
    growing: ReadFirst<Yielding, 64>,
    ticket: Ticket<Yielding>,
    mcs: Mcs<Yielding>,
    clh: Clh<Yielding>,
}
