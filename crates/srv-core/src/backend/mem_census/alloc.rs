// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! How much the process has allocated and not freed.
//!
//! The operating system reports what a process has committed, not how much of that is in use: a heap
//! that grew for one large short-lived buffer can keep the memory after the buffer is freed. To tell
//! the two apart srv counts its own allocations. [`CountingAlloc`] is the system allocator with three
//! counters in front of it; srv's `main.rs` installs it, and [`counts`] reads them. Committed memory
//! far above the live bytes is memory the heap is keeping, not memory a structure holds.
//!
//! It counts what goes through Rust's allocator. A C library's own `malloc` (SQLite's page caches) is
//! not in it.

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicIsize, AtomicUsize, Ordering::Relaxed};

/// An allocation of at least this many bytes is also counted as a large one: these are the buffers
/// that push a heap up (a transcript read whole, a serialized reply).
pub const LARGE_BYTES: usize = 1024 * 1024;

/// The counters are kept in this many separate places, each on its own cache lines, so threads that
/// allocate at the same time do not all write one line. A thread may free on another stripe than it
/// allocated on: a single stripe can go negative, only the sum means anything.
const STRIPES: usize = 16;

#[repr(align(128))]
struct Stripe {
    live_bytes: AtomicIsize,
    live_blocks: AtomicIsize,
    allocated_bytes: AtomicUsize,
}

static COUNTS: [Stripe; STRIPES] = [const {
    Stripe { live_bytes: AtomicIsize::new(0), live_blocks: AtomicIsize::new(0), allocated_bytes: AtomicUsize::new(0) }
}; STRIPES];
static LARGE_COUNT: AtomicUsize = AtomicUsize::new(0);
static LARGE_BYTES_TOTAL: AtomicUsize = AtomicUsize::new(0);
static LARGEST_BYTES: AtomicUsize = AtomicUsize::new(0);

/// The stripe for the calling thread, chosen by where its stack is: stacks are megabytes apart, so
/// two threads rarely share one, and nothing here can allocate (a thread-local with a destructor
/// could).
#[inline]
fn stripe() -> &'static Stripe {
    let here = 0u8;
    &COUNTS[((std::ptr::addr_of!(here) as usize) >> 20) % STRIPES]
}

#[cold]
fn count_large(bytes: usize) {
    LARGE_COUNT.fetch_add(1, Relaxed);
    LARGE_BYTES_TOTAL.fetch_add(bytes, Relaxed);
    LARGEST_BYTES.fetch_max(bytes, Relaxed);
    // Which call site made it (`super::sites`): a thread-local read and two atomics, and only for a
    // large one, so the attribution costs nothing on the small allocations that are most of the count.
    super::sites::record_large(bytes);
}

#[inline]
fn count_alloc(bytes: usize) {
    let s = stripe();
    s.live_bytes.fetch_add(bytes as isize, Relaxed);
    s.live_blocks.fetch_add(1, Relaxed);
    s.allocated_bytes.fetch_add(bytes, Relaxed);
    if bytes >= LARGE_BYTES {
        count_large(bytes);
    }
}

#[inline]
fn count_free(bytes: usize) {
    let s = stripe();
    s.live_bytes.fetch_sub(bytes as isize, Relaxed);
    s.live_blocks.fetch_sub(1, Relaxed);
}

#[inline]
fn count_resize(old: usize, new: usize) {
    let s = stripe();
    s.live_bytes.fetch_add(new as isize - old as isize, Relaxed);
    if new > old {
        s.allocated_bytes.fetch_add(new - old, Relaxed);
        if new >= LARGE_BYTES {
            count_large(new);
        }
    }
}

/// The system allocator, counted. It changes nothing about where memory comes from.
pub struct CountingAlloc;

// SAFETY: every call is passed to `System` unchanged, with the caller's own layout and pointer; the
// counters are atomics and never allocate.
unsafe impl GlobalAlloc for CountingAlloc {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        // SAFETY: the caller's contract for `alloc` is `System.alloc`'s.
        let ptr = unsafe { System.alloc(layout) };
        if !ptr.is_null() {
            count_alloc(layout.size());
        }
        ptr
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        // SAFETY: the caller's contract for `alloc_zeroed` is `System.alloc_zeroed`'s.
        let ptr = unsafe { System.alloc_zeroed(layout) };
        if !ptr.is_null() {
            count_alloc(layout.size());
        }
        ptr
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        // SAFETY: `ptr` came from this allocator with `layout`, so from `System` with `layout`.
        unsafe { System.dealloc(ptr, layout) };
        count_free(layout.size());
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        // SAFETY: `ptr` came from this allocator with `layout`, so from `System` with `layout`.
        let new_ptr = unsafe { System.realloc(ptr, layout, new_size) };
        if !new_ptr.is_null() {
            count_resize(layout.size(), new_size);
        }
        new_ptr
    }
}

/// What [`CountingAlloc`] has counted since the process started.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize)]
pub struct HeapCounts {
    /// Bytes allocated and not freed.
    pub live_bytes: u64,
    /// Allocations not freed.
    pub live_blocks: u64,
    /// Every byte ever allocated: the difference between two readings is the churn in between.
    pub allocated_total_bytes: u64,
    /// Allocations of [`LARGE_BYTES`] or more, ever.
    pub large_count: u64,
    /// Their bytes together.
    pub large_total_bytes: u64,
    /// The largest single allocation.
    pub largest_bytes: u64,
}

fn read() -> HeapCounts {
    let (mut live_bytes, mut live_blocks, mut allocated) = (0isize, 0isize, 0usize);
    for s in &COUNTS {
        live_bytes = live_bytes.wrapping_add(s.live_bytes.load(Relaxed));
        live_blocks = live_blocks.wrapping_add(s.live_blocks.load(Relaxed));
        allocated = allocated.wrapping_add(s.allocated_bytes.load(Relaxed));
    }
    HeapCounts {
        live_bytes: live_bytes.max(0) as u64,
        live_blocks: live_blocks.max(0) as u64,
        allocated_total_bytes: allocated as u64,
        large_count: LARGE_COUNT.load(Relaxed) as u64,
        large_total_bytes: LARGE_BYTES_TOTAL.load(Relaxed) as u64,
        largest_bytes: LARGEST_BYTES.load(Relaxed) as u64,
    }
}

/// The counts, or `None` in a process that does not allocate through [`CountingAlloc`] (a test
/// binary, a helper program): there nothing was ever counted.
pub fn counts() -> Option<HeapCounts> {
    let counts = read();
    (counts.allocated_total_bytes > 0).then_some(counts)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One test, because the counters are the process's: two tests running at once would read each
    /// other's allocations. The test binary itself does not allocate through `CountingAlloc`, so
    /// nothing else moves them.
    #[test]
    fn allocations_are_counted_until_they_are_freed_on_any_thread() {
        let before = read();
        let small = Layout::from_size_align(4096, 8).unwrap();
        // SAFETY: a valid non-zero layout; the pointer is resized and freed below with the layouts it
        // was given.
        let ptr = unsafe { CountingAlloc.alloc(small) };
        assert!(!ptr.is_null());
        let held = read();
        assert_eq!(held.live_bytes - before.live_bytes, 4096);
        assert_eq!(held.live_blocks - before.live_blocks, 1);
        assert_eq!(held.allocated_total_bytes - before.allocated_total_bytes, 4096);
        assert_eq!(held.large_count, before.large_count, "4 KiB is not a large allocation");

        // Growing it past the large size counts one large allocation, and the block count stays.
        let big = 2 * LARGE_BYTES;
        // SAFETY: `ptr` came from `alloc(small)`; `big` is non-zero and within `isize`.
        let ptr = unsafe { CountingAlloc.realloc(ptr, small, big) };
        assert!(!ptr.is_null());
        let grown = read();
        assert_eq!(grown.live_bytes - before.live_bytes, big as u64);
        assert_eq!(grown.live_blocks - before.live_blocks, 1);
        assert_eq!(grown.large_count - before.large_count, 1);
        assert_eq!(grown.large_total_bytes - before.large_total_bytes, big as u64);
        assert!(grown.largest_bytes >= big as u64);
        assert_eq!(counts(), Some(grown), "once something was counted, the counts are reported");

        // Freed on another thread, so most likely on another stripe: the sums still come back.
        let grown_layout = Layout::from_size_align(big, 8).unwrap();
        let addr = ptr as usize;
        std::thread::spawn(move || {
            // SAFETY: the block from `realloc` above, with its current size and the same alignment;
            // nothing else uses it.
            unsafe { CountingAlloc.dealloc(addr as *mut u8, grown_layout) };
        })
        .join()
        .unwrap();
        let after = read();
        assert_eq!(after.live_bytes, before.live_bytes);
        assert_eq!(after.live_blocks, before.live_blocks);
        assert_eq!(after.allocated_total_bytes - before.allocated_total_bytes, big as u64, "a freed byte stays in the total");
    }
}
