// SPDX-License-Identifier: GPL-2.0-or-later
use std::thread;
use two_at_once::exchange::Exchange;
use two_at_once::memory::{Memory, Plain, Real};
use two_at_once::{Lock, TryLock};

static LOCK: Exchange<Real> = Exchange::NEW;
static COUNT: <Real as Memory>::Plain = Plain::ZERO;

#[test]
fn none_is_lost() {
    thread::scope(|scope| {
        for _ in 0..2 {
            scope.spawn(|| {
                for _ in 0..100_000 {
                    // SAFETY: there is no place, and the lock is given back below.
                    unsafe {
                        LOCK.lock(&());
                        COUNT.write(COUNT.read() + 1);
                        LOCK.unlock(&());
                    }
                }
            });
        }
    });
    // SAFETY: the threads have ended.
    assert_eq!(unsafe { COUNT.read() }, 200_000);
    // SAFETY: as above.
    assert!(unsafe { LOCK.try_lock(&()) });
}
