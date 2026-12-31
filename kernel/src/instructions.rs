// SPDX-License-Identifier: GPL-2.0-or-later
//! Each operation of the library's memory with each order, in a function of its own, so that
//! tools/instructions.py finds it in the finished kernel. Built only for that.

use core::sync::atomic::Ordering::{self, AcqRel, Acquire, Relaxed, Release, SeqCst};

use two_at_once::counter::Counter;
use two_at_once::memory::{Memory, Plain, Real, Word};

type RealWord = <Real as Memory>::Word;
type RealPlain = <Real as Memory>::Plain;

macro_rules! operations {
    ($($name:ident ($($argument:ident: $type:ty),*) $(-> $result:ty)? { $body:expr })+) => {
        $(
            #[unsafe(no_mangle)]
            extern "C" fn $name($($argument: $type),*) $(-> $result)? {
                $body
            }
        )+

        /// So that the linker keeps them.
        #[used]
        static ALL: [Function; [$(stringify!($name)),+].len()] =
            [$(Function($name as *const ())),+];
    };
}

struct Function(#[allow(dead_code)] *const ());

// SAFETY: the address of a function, which nobody changes.
unsafe impl Sync for Function {}

/// The old value. Whether it was exchanged is left out: that takes more instructions, and in a lock
/// the compiler uses the flags instead.
fn exchange(
    word: &RealWord,
    old: usize,
    new: usize,
    success: Ordering,
    failure: Ordering,
) -> usize {
    word.compare_exchange(old, new, success, failure)
        .unwrap_or_else(|other| other)
}

operations! {
    // The first is a read and a write: does the compiler make one instruction of them?
    op_counter_add(counter: &Counter<Real, 1>, value: usize) { counter.add(0, value) }
    op_counter_at_once(counter: &Counter<Real, 1>, value: usize) { counter.add_at_once(0, value) }
    op_load_relaxed(word: &RealWord) -> usize { Word::load(word, Relaxed) }
    op_load_acquire(word: &RealWord) -> usize { Word::load(word, Acquire) }
    op_load_seqcst(word: &RealWord) -> usize { Word::load(word, SeqCst) }
    op_store_relaxed(word: &RealWord, value: usize) { Word::store(word, value, Relaxed) }
    op_store_release(word: &RealWord, value: usize) { Word::store(word, value, Release) }
    op_store_seqcst(word: &RealWord, value: usize) { Word::store(word, value, SeqCst) }
    op_swap_relaxed(word: &RealWord, value: usize) -> usize { Word::swap(word, value, Relaxed) }
    op_swap_acqrel(word: &RealWord, value: usize) -> usize { Word::swap(word, value, AcqRel) }
    op_swap_seqcst(word: &RealWord, value: usize) -> usize { Word::swap(word, value, SeqCst) }
    op_compare_exchange_relaxed(word: &RealWord, old: usize, new: usize) -> usize {
        exchange(word, old, new, Relaxed, Relaxed)
    }
    op_compare_exchange_acqrel(word: &RealWord, old: usize, new: usize) -> usize {
        exchange(word, old, new, AcqRel, Acquire)
    }
    op_compare_exchange_seqcst(word: &RealWord, old: usize, new: usize) -> usize {
        exchange(word, old, new, SeqCst, SeqCst)
    }
    op_fetch_add_relaxed(word: &RealWord, value: usize) -> usize { Word::fetch_add(word, value, Relaxed) }
    op_fetch_add_acqrel(word: &RealWord, value: usize) -> usize { Word::fetch_add(word, value, AcqRel) }
    op_fetch_add_seqcst(word: &RealWord, value: usize) -> usize { Word::fetch_add(word, value, SeqCst) }
    op_fence_acquire() { Real::fence(Acquire) }
    op_fence_release() { Real::fence(Release) }
    op_fence_acqrel() { Real::fence(AcqRel) }
    op_fence_seqcst() { Real::fence(SeqCst) }
    op_pause() { Real::pause() }
    // SAFETY: never called.
    op_plain_read(word: &RealPlain) -> usize { unsafe { word.read() } }
    // SAFETY: never called.
    op_plain_write(word: &RealPlain, value: usize) { unsafe { word.write(value) } }
}
