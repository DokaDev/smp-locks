// SPDX-License-Identifier: GPL-2.0-or-later
//! The page allocator of which-page-next, which knows nothing of other CPUs, used by several at once:
//! behind a lock, and without one.

use core::cell::UnsafeCell;
use core::sync::atomic::{
    AtomicBool, AtomicU8, AtomicU64,
    Ordering::{AcqRel, Acquire, Relaxed},
};

use two_at_once::Lock;
use two_at_once::memory::Real;
use which_page_next::PageAllocator;
use which_page_next::buddy::Buddy;
use which_page_next::memory_map::MemoryMap;

use super::{Apart, LIMIT_US, Tries, counts, first, for_every_lock};
use crate::catch::{Caught, catch};
use crate::cpu::{self, MOST};
use crate::memory::{self, PAGE};
use crate::run::{self, Meeting};
use crate::{apic, wake};

/// The allocator says that only one CPU at a time may have it. Here all have it.
pub(super) struct Shared(pub(super) UnsafeCell<Option<Buddy>>);

// SAFETY: with a lock around each use this is sound. Without one it is not, and is meant not to be.
unsafe impl Sync for Shared {}

/// How a CPU gets the allocator for one request.
pub(super) trait Access: Sync {
    const NEW: Self;
    /// Whether it keeps the CPUs apart.
    const LOCKED: bool;
    fn lock(&self, place: usize);
    fn unlock(&self, place: usize);
}

struct Nothing;

impl Access for Nothing {
    const NEW: Self = Nothing;
    const LOCKED: bool = false;
    fn lock(&self, _: usize) {}
    fn unlock(&self, _: usize) {}
}

pub(super) struct Locked<L: Lock<Real>> {
    lock: Apart<L>,
    places: [Apart<L::Place>; MOST],
}

impl<L: Lock<Real>> Access for Locked<L> {
    const NEW: Self = Locked {
        lock: Apart(L::NEW),
        places: [const { Apart(L::NEW_PLACE) }; MOST],
    };
    const LOCKED: bool = true;

    fn lock(&self, place: usize) {
        // SAFETY: each CPU has a place of its own, and holds this lock once at a time.
        unsafe { self.lock.0.lock(&self.places[place].0) };
    }

    fn unlock(&self, place: usize) {
        // SAFETY: called by the CPU that holds the lock, with the same place.
        unsafe { self.lock.0.unlock(&self.places[place].0) };
    }
}

/// One request.
pub(super) fn with<A: Access, R>(
    access: &A,
    shared: &Shared,
    place: usize,
    request: impl FnOnce(&mut Buddy) -> R,
) -> Option<R> {
    access.lock(place);
    // SAFETY: sound if `access` is a lock, see `Shared`.
    let result = unsafe { (*shared.0.get()).as_mut() }.map(request);
    access.unlock(place);
    result
}

/// Pages that the allocator may hand out, and how many each CPU holds at the same time.
pub(super) const POOL: usize = 1024;
const HELD: usize = 8;

/// The largest block of the allocator. A block whose place and size come from two different CPUs may
/// end so far behind the pool, or begin so far before it.
const MARGIN: u64 = 512;

/// A map with nothing in it but the pool, and behind a margin one page in which the allocator keeps its
/// books. Returns the number of the first page too.
pub(super) fn map_of_pool(map: &MemoryMap) -> (u64, [u8; 48]) {
    let books = MARGIN + POOL as u64 + MARGIN;
    let piece = memory::piece(map, books + 1).expect("no piece of memory for the pool");
    let mut bytes = [0; 48];
    for (entry, (page, count)) in [(MARGIN, POOL as u64), (books, 1)].into_iter().enumerate() {
        let entry = &mut bytes[entry * 24..][..24];
        entry[..8].copy_from_slice(&(piece + page * PAGE).to_le_bytes());
        entry[8..16].copy_from_slice(&(count * PAGE).to_le_bytes());
        entry[16] = 1; // Usable
    }
    (piece / PAGE + MARGIN, bytes)
}

/// How a round has ended. The first CPU that notices something ends it.
#[derive(Clone, Copy)]
enum End {
    /// Two CPUs had the same page.
    Twice,
    /// The allocator has noticed by itself that its lists are wrong.
    Panic,
    /// It did not take back a page that it had handed out.
    Refused,
    /// It had none, or one that does not exist.
    NoPage,
    /// It has used an address that does not exist.
    Exception,
}

pub fn with_lock(tries: &mut Tries, map: &MemoryMap) {
    for_every_lock!(try_lock(tries, map));
}

fn try_lock<L: Lock<Real>>(tries: &mut Tries, map: &MemoryMap, name: &str) {
    try_all::<Locked<L>>(tries, map, name, 20);
}

/// Has to be the last try. Where the first block of a list is missing, the allocator keeps whatever was
/// there before, and a CPU that sees only half of a change takes that for the number of a page. Most of
/// these addresses do not exist, but some memory of the kernel can be hit.
pub fn without_lock(tries: &mut Tries, map: &MemoryMap) {
    try_all::<Nothing>(tries, map, "none", 4000);
}

fn try_all<A: Access>(tries: &mut Tries, map: &MemoryMap, name: &str, rounds: usize) {
    const STEPS: usize = 200;

    let (first_page, bytes) = map_of_pool(map);
    let pool = MemoryMap::from_bytes(&bytes, 24).expect("a map with two entries");
    static HOLDERS: [AtomicU8; POOL] = [const { AtomicU8::new(0) }; POOL];
    let shared = Shared(UnsafeCell::new(None));

    let mut twice_in_all = 0;
    for count in counts() {
        // Alone nothing ends a round early.
        let rounds = if count == 1 { 20 } else { rounds };
        let ends = [const { AtomicU64::new(0) }; 5];
        let handed_out = AtomicU64::new(0);
        let mut not_all_back = 0;
        for _ in 0..rounds {
            HOLDERS.iter().for_each(|holder| holder.store(0, Relaxed));
            // SAFETY: the pool is free memory in the direct map, and what was there in the round before
            // is not used any more.
            unsafe {
                *shared.0.get() = Buddy::start(&pool, memory::direct_map()).ok();
            }
            let access = A::NEW;
            let over = AtomicBool::new(false);
            let meeting = Meeting::new(count);
            run::on(first(count), "pages", LIMIT_US, &|place| {
                let done = AtomicU64::new(0);
                let begin = meeting.meet() + apic::from_us(1);
                while cpu::now() < begin {}
                let end = catch(|| {
                    for _ in 0..STEPS {
                        if over.load(Acquire) {
                            break;
                        }
                        let end = step(&access, &shared, place, first_page, &HOLDERS);
                        if end.is_some() {
                            return end;
                        }
                        done.fetch_add(1, Relaxed);
                    }
                    None
                })
                .unwrap_or_else(|how| {
                    Some(match how {
                        Caught::Panic => End::Panic,
                        Caught::Exception => End::Exception,
                    })
                });
                handed_out.fetch_add(done.load(Relaxed) * HELD as u64, Relaxed);
                if let Some(end) = end
                    && !over.swap(true, AcqRel)
                {
                    ends[end as usize].fetch_add(1, Relaxed);
                }
            });
            // SAFETY: all CPUs are back.
            let buddy = unsafe { (*shared.0.get()).as_ref() };
            not_all_back += u64::from(buddy.is_none_or(|buddy| buddy.free_pages() != POOL as u64));
        }
        let ends = ends.map(AtomicU64::into_inner);
        let wrong: u64 = ends.iter().sum();
        let [twice, panics, refused, no_page, exceptions] = ends;
        print!(
            "PAGES lock={name} cpus={count} rounds={rounds} handed_out={} wrong={wrong} twice={twice} \
             noticed_by_allocator={panics} refused={refused} no_page={no_page} \
             exceptions={exceptions} not_all_back={not_all_back}",
            handed_out.into_inner()
        );
        let alone = A::LOCKED || count == 1;
        tries.ends(if alone {
            wrong == 0 && not_all_back == 0
        } else {
            wrong > 0
        });
        twice_in_all += twice;
    }
    // With many CPUs the allocator nearly always notices first, so a single number of CPUs says little.
    if !A::LOCKED && wake::there() > 1 {
        print!("PAGES lock={name} twice_in_all={twice_in_all}");
        tries.ends(twice_in_all > 0);
    }
}

/// Takes `HELD` pages, one after the other, and gives them back.
fn step<A: Access>(
    access: &A,
    shared: &Shared,
    place: usize,
    first_page: u64,
    holders: &[AtomicU8; POOL],
) -> Option<End> {
    let mut held = [None; HELD];
    for entry in &mut held {
        let Some(Ok(range)) = with(access, shared, place, |buddy| buddy.alloc(1, 1)) else {
            return Some(End::NoPage);
        };
        // A broken allocator can return any number, and what comes next is a locked access.
        let holder = holders.get(range.first.wrapping_sub(first_page) as usize);
        let Some(holder) = holder else {
            return Some(End::NoPage);
        };
        if holder.fetch_add(1, AcqRel) > 0 {
            return Some(End::Twice);
        }
        *entry = Some((range, holder));
    }
    for (range, holder) in held.into_iter().flatten() {
        holder.fetch_sub(1, AcqRel);
        // SAFETY: this CPU has not written to the page.
        let freed = with(access, shared, place, |buddy| unsafe { buddy.free(range) });
        if !matches!(freed, Some(Ok(()))) {
            return Some(End::Refused);
        }
    }
    None
}
