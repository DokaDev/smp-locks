// SPDX-License-Identifier: GPL-2.0-or-later
//! Something that is read through its address, and replaced as a whole: a new copy is written, then the
//! address is exchanged. Readers may still be at the old copy. Two ways to know when that can be used
//! for something else.
//!
//! In both a CPU writes to its word again when it reads the next time, and the writer may see only
//! that. So each of these writes is a release, not only the one that says that the CPU is done: by the
//! rules of the language a later write of the same CPU does not hand on what an earlier one has.

use core::sync::atomic::Ordering::{Acquire, Relaxed, Release, SeqCst};

use crate::memory::{Memory, Word};

/// Each CPU says when it begins and when it ends to use anything at all. The writer waits until each
/// one was outside once. A CPU that stays inside holds up every writer.
pub struct Inside<M: Memory, const CPUS: usize> {
    /// Odd while the CPU is inside. Written by that CPU alone.
    times: [M::OwnWord; CPUS],
}

impl<M: Memory, const CPUS: usize> Inside<M, CPUS> {
    pub const NEW: Self = Self {
        times: [const { M::OwnWord::ZERO }; CPUS],
    };

    #[inline]
    fn say(&self, cpu: usize, more: usize) {
        let times = &self.times[cpu];
        times.store(times.load(Relaxed).wrapping_add(more), Release);
    }

    /// From here on what an address says stays as it is until `leave`, if it is read with acquire. Not
    /// one inside the other.
    #[inline]
    pub fn enter(&self, cpu: usize) {
        self.say(cpu, 1);
        // Either the writer sees that this CPU is inside, or this CPU sees the new address.
        M::fence(SeqCst);
    }

    #[inline]
    pub fn leave(&self, cpu: usize) {
        self.say(cpu, 1);
    }

    /// Inside, but nothing read so far is used any more. A CPU that says this now and then can stay
    /// inside, and its readers have nothing to do.
    #[inline]
    pub fn hold_nothing(&self, cpu: usize) {
        self.say(cpu, 2);
        // As in `enter`.
        M::fence(SeqCst);
    }

    /// Exchanges the address. Returns the old one when nobody uses it any more. Not to be called
    /// inside.
    pub fn replace(&self, current: &M::Word, new: usize) -> usize {
        let old = current.swap(new, SeqCst);
        for times in &self.times {
            let before = times.load(SeqCst);
            while before % 2 != 0 && times.load(Acquire) == before {
                M::pause();
            }
        }
        old
    }
}

/// Each CPU says which address it is about to use (Michael 2004). The writer waits only for those that
/// have said the old one.
pub struct Marks<M: Memory, const CPUS: usize> {
    /// 0 if the CPU uses nothing. Written by that CPU alone.
    used: [M::OwnWord; CPUS],
}

impl<M: Memory, const CPUS: usize> Marks<M, CPUS> {
    pub const NEW: Self = Self {
        used: [const { M::OwnWord::ZERO }; CPUS],
    };

    /// Returns what the word says now, not 0. That stays as it is until `leave`. Begins again if the
    /// address is exchanged meanwhile.
    #[inline]
    pub fn enter(&self, cpu: usize, current: &M::Word) -> usize {
        let mut address = current.load(Relaxed);
        loop {
            self.used[cpu].store(address, Release);
            // Either the writer sees the mark, or this CPU sees the new address.
            M::fence(SeqCst);
            let now = current.load(Acquire);
            if now == address {
                return address;
            }
            address = now;
        }
    }

    #[inline]
    pub fn leave(&self, cpu: usize) {
        self.used[cpu].store(0, Release);
    }

    /// As for [`Inside`].
    pub fn replace(&self, current: &M::Word, new: usize) -> usize {
        let old = current.swap(new, SeqCst);
        for used in &self.used {
            let mut address = used.load(SeqCst);
            while address == old {
                M::pause();
                address = used.load(Acquire);
            }
        }
        old
    }
}
