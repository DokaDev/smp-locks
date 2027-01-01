// SPDX-License-Identifier: GPL-2.0-or-later
//! The memory map, the direct map, and the page tables of the loader, which stay in use.

use core::slice;
use core::sync::atomic::{AtomicU64, Ordering::Relaxed};

use page_allocators::DirectMap;
use page_allocators::memory_map::{MemoryMap, RegionKind};

use crate::boot_info::BootInfo;
use crate::cpu;

pub const PAGE: u64 = 4096;

pub const PRESENT: u64 = 1 << 0;
pub const WRITABLE: u64 = 1 << 1;
pub const LARGE: u64 = 1 << 7;
const ADDRESS: u64 = 0x000f_ffff_ffff_f000;

/// Added to a physical address: where the direct map has it.
static DIRECT: AtomicU64 = AtomicU64::new(0);

pub fn start(info: &BootInfo) {
    DIRECT.store(info.hhdm_offset, Relaxed);
}

/// Of the loader. It lies in memory that nobody is given.
pub fn map(info: &BootInfo) -> MemoryMap<'static> {
    let length = info.memmap_count * info.memmap_stride;
    // SAFETY: the loader has put so many bytes there, in memory that the direct map has, and nothing
    // writes to them.
    let bytes = unsafe {
        slice::from_raw_parts(
            (info.memmap_addr + info.hhdm_offset) as *const u8,
            length as usize,
        )
    };
    MemoryMap::from_bytes(bytes, info.memmap_stride as usize)
        .unwrap_or_else(|error| panic!("the memory map is wrong: {error:?}"))
}

/// Physical address of so many pages in one piece below `limit`, but not of page 0.
pub fn low_pages(map: &MemoryMap, count: u64, limit: u64) -> Option<u64> {
    map.regions()
        .filter(|region| region.kind == RegionKind::Usable)
        .find_map(|region| {
            let start = region.base.max(PAGE);
            let end = (region.base + region.length).min(limit);
            (start + count * PAGE <= end).then_some(start)
        })
}

/// Physical address of so many pages in one piece above 1 MiB, at a multiple of 2 MiB.
pub fn piece(map: &MemoryMap, count: u64) -> Option<u64> {
    const ALIGNMENT: u64 = 2 << 20;
    map.regions()
        .filter(|region| region.kind == RegionKind::Usable)
        .find_map(|region| {
            let start = region.base.max(1 << 20).next_multiple_of(ALIGNMENT);
            (start + count * PAGE <= region.base + region.length).then_some(start)
        })
}

pub fn direct_map() -> DirectMap {
    DirectMap {
        offset: DIRECT.load(Relaxed),
    }
}

/// A page as a table, or as words.
///
/// # Safety
/// The page is in the direct map, and nobody has a reference to it that says it does not change.
pub unsafe fn words(physical: u64) -> &'static [AtomicU64; 512] {
    let address = (physical & ADDRESS) + DIRECT.load(Relaxed);
    // SAFETY: aligned, and the caller answers for the rest.
    unsafe { &*(address as *const [AtomicU64; 512]) }
}

/// Takes a page of the image out of the tables. Only this CPU forgets what it knew of it, so the others
/// must not have used the tables yet.
///
/// # Safety
/// Nobody uses the page.
pub unsafe fn unmap(address: u64) {
    let mut table = cpu::cr3();
    for level in (0..4).rev() {
        // SAFETY: a table in use. They all lie in memory that the direct map has.
        let entry = &unsafe { words(table) }[(address >> (12 + 9 * level)) as usize % 512];
        let value = entry.load(Relaxed);
        assert!(value & PRESENT != 0, "{address:#x} is not mapped");
        if level == 0 {
            entry.store(0, Relaxed);
        } else {
            assert!(value & LARGE == 0, "{address:#x} is in a large page");
        }
        table = value;
    }
    // SAFETY: the caller answers for what is not there any more.
    unsafe {
        core::arch::asm!("invlpg [{}]", in(reg) address, options(nostack, preserves_flags));
    }
}
