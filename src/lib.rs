// SPDX-License-Identifier: GPL-2.0-or-later
//! Locks, and structures that several CPUs use without one.
//!
//! Memory is touched only through [`Memory`], so the same code runs in a kernel and in a program that
//! goes through all orders of steps. Nothing here allocates, knows of interrupts or has a global
//! state.
//!
//! Every structure begins with all its words 0, and its constructor is a constant: it can lie in a
//! static.
#![no_std]

pub mod clh;
pub mod counter;
pub mod exchange;
pub mod free_list;
pub mod many_ring;
pub mod mcs;
pub mod memory;
pub mod numbered;
pub mod order;
pub mod read_first;
pub mod replaced;
pub mod ring;
pub mod stock;
pub mod ticket;

use memory::Memory;

/// A lock of the memory `M`.
pub trait Lock<M: Memory>: Sync {
    /// Nobody holds it.
    const NEW: Self;

    /// What a CPU brings along for each lock that it holds or waits for: its place in a queue, or
    /// nothing.
    type Place: Sync;
    const NEW_PLACE: Self::Place;

    /// Comes back when this CPU holds the lock.
    ///
    /// # Safety
    /// From this call to the end of `unlock` the place is used for nothing else. It stays where it
    /// is for as long as there are locks that it was used for: with some locks another CPU goes on
    /// using it after `unlock`.
    unsafe fn lock(&self, place: &Self::Place);

    /// # Safety
    /// This CPU holds the lock, and has brought this place along for it.
    unsafe fn unlock(&self, place: &Self::Place);
}

/// A lock that can be asked for without waiting.
pub trait TryLock<M: Memory>: Lock<M> {
    /// Whether this CPU holds the lock now. If not, the place is free again.
    ///
    /// # Safety
    /// As for `lock`.
    unsafe fn try_lock(&self, place: &Self::Place) -> bool;
}
