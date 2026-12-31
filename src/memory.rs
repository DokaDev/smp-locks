// SPDX-License-Identifier: GPL-2.0-or-later
//! What the library asks of the memory, and the real one.

use core::cell::UnsafeCell;
use core::hint;
use core::sync::atomic::{self, AtomicUsize, Ordering};

/// One word that several CPUs use at the same time. All sums wrap around.
pub trait Word: Sync {
    /// A trait cannot have a constant function, so there is no constructor with a value.
    const ZERO: Self;

    fn load(&self, order: Ordering) -> usize;
    fn store(&self, value: usize, order: Ordering);
    /// Returns the old value, like the two below.
    fn swap(&self, value: usize, order: Ordering) -> usize;
    /// Writes `new` if `old` is there. An `Err` is always another value than `old`.
    fn compare_exchange(
        &self,
        old: usize,
        new: usize,
        success: Ordering,
        failure: Ordering,
    ) -> Result<usize, usize>;
    fn fetch_add(&self, value: usize, order: Ordering) -> usize;
}

/// One word that one CPU at a time writes, and nobody else reads meanwhile. Something else has to see
/// to that: a lock, or a [`Word`] that says whose turn it is.
pub trait Plain: Sync {
    const ZERO: Self;

    /// # Safety
    /// Every write by another CPU happens before this or after it.
    unsafe fn read(&self) -> usize;

    /// # Safety
    /// Every read and write by another CPU happens before this or after it.
    unsafe fn write(&self, value: usize);
}

pub trait Memory: 'static {
    type Word: Word;
    type Plain: Plain;
    /// The same, for what one CPU writes while others are busy with what lies next to it. These two
    /// alone decide what has a line of the cache of its own.
    type OwnWord: Word;
    type OwnPlain: Plain;

    fn fence(order: Ordering);

    /// Belongs at the end of each round of a loop that waits for another CPU. Says that the next
    /// round goes like this one until another CPU writes to a word that was read in it.
    fn pause();
}

/// The memory of the machine: each operation is that of `core` and nothing else.
pub struct Real;

impl Memory for Real {
    type Word = AtomicUsize;
    type Plain = RealPlain;
    type OwnWord = Own<AtomicUsize>;
    type OwnPlain = Own<RealPlain>;

    #[inline(always)]
    fn fence(order: Ordering) {
        atomic::fence(order);
    }

    #[inline(always)]
    fn pause() {
        hint::spin_loop();
    }
}

impl Word for AtomicUsize {
    const ZERO: Self = Self::new(0);

    #[inline(always)]
    fn load(&self, order: Ordering) -> usize {
        self.load(order)
    }

    #[inline(always)]
    fn store(&self, value: usize, order: Ordering) {
        self.store(value, order);
    }

    #[inline(always)]
    fn swap(&self, value: usize, order: Ordering) -> usize {
        self.swap(value, order)
    }

    #[inline(always)]
    fn compare_exchange(
        &self,
        old: usize,
        new: usize,
        success: Ordering,
        failure: Ordering,
    ) -> Result<usize, usize> {
        self.compare_exchange(old, new, success, failure)
    }

    #[inline(always)]
    fn fetch_add(&self, value: usize, order: Ordering) -> usize {
        self.fetch_add(value, order)
    }
}

/// Two lines of 64 bytes: some CPUs fetch the neighbour of a line with it.
#[repr(align(128))]
pub struct Own<T>(T);

impl<T: Word> Word for Own<T> {
    const ZERO: Self = Self(T::ZERO);

    #[inline(always)]
    fn load(&self, order: Ordering) -> usize {
        self.0.load(order)
    }

    #[inline(always)]
    fn store(&self, value: usize, order: Ordering) {
        self.0.store(value, order);
    }

    #[inline(always)]
    fn swap(&self, value: usize, order: Ordering) -> usize {
        self.0.swap(value, order)
    }

    #[inline(always)]
    fn compare_exchange(
        &self,
        old: usize,
        new: usize,
        success: Ordering,
        failure: Ordering,
    ) -> Result<usize, usize> {
        self.0.compare_exchange(old, new, success, failure)
    }

    #[inline(always)]
    fn fetch_add(&self, value: usize, order: Ordering) -> usize {
        self.0.fetch_add(value, order)
    }
}

impl<T: Plain> Plain for Own<T> {
    const ZERO: Self = Self(T::ZERO);

    #[inline(always)]
    unsafe fn read(&self) -> usize {
        // SAFETY: the caller promises the same.
        unsafe { self.0.read() }
    }

    #[inline(always)]
    unsafe fn write(&self, value: usize) {
        // SAFETY: the caller promises the same.
        unsafe { self.0.write(value) }
    }
}

pub struct RealPlain(UnsafeCell<usize>);

// SAFETY: `read` and `write` leave it to their callers that no two CPUs meet here.
unsafe impl Sync for RealPlain {}

impl Plain for RealPlain {
    const ZERO: Self = Self(UnsafeCell::new(0));

    #[inline(always)]
    unsafe fn read(&self) -> usize {
        // SAFETY: the caller sees to it that nobody writes meanwhile.
        unsafe { self.0.get().read() }
    }

    #[inline(always)]
    unsafe fn write(&self, value: usize) {
        // SAFETY: the caller sees to it that nobody else is here meanwhile.
        unsafe { self.0.get().write(value) }
    }
}
