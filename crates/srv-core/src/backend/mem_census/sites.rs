// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Which call sites make the large allocations, and how fast, so the `srv memory` line can say where
//! the churn comes from instead of only its total.
//!
//! A site is a `file:line` named by [`enter`], which is `#[track_caller]`: put `let _site = enter();`
//! at the top of a function (or around one synchronous block) and the allocations of
//! [`super::alloc::LARGE_BYTES`] or more made inside it — and inside everything it calls that enters
//! no site of its own — are counted there. Large allocations made outside any site are counted
//! together as `untagged`, which says how much the named sites still miss.
//!
//! **A site must be entered and left without an `await` between**: the current site is per *thread*
//! (the allocator cannot see a tokio task), and an async task may resume on another thread. Enter it
//! around the synchronous work, not around a whole async request.
//!
//! The cost is paid per large allocation, not per allocation: an allocation below [`LARGE_BYTES`] is
//! looked at by [`super::alloc`] and never comes here, and one at or above it reads a `const`
//! thread-local and bumps two atomics. The `srv memory` line reports the measured rate (see
//! `README`/the PR) and the counters are read once per report.

use std::cell::Cell;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering::Relaxed};

/// How many sites are named. Sites past this are counted together as untagged.
pub const SITES: usize = 32;

/// The label of the allocations made outside every site.
pub const UNTAGGED: &str = "untagged";

struct Slot {
    /// The `std::panic::Location` of the site's `enter()` call, as a pointer, or 0 while unused.
    location: AtomicUsize,
    bytes: AtomicU64,
    count: AtomicU64,
}

static SLOTS: [Slot; SITES] =
    [const { Slot { location: AtomicUsize::new(0), bytes: AtomicU64::new(0), count: AtomicU64::new(0) } }; SITES];

static UNTAGGED_BYTES: AtomicU64 = AtomicU64::new(0);
static UNTAGGED_COUNT: AtomicU64 = AtomicU64::new(0);

thread_local! {
    /// The slot this thread is inside, 1-based; 0 is no site. A `const` initializer, so reading it
    /// neither allocates nor registers a destructor: it is read from the allocator.
    static CURRENT: Cell<u32> = const { Cell::new(0) };
    /// The site this thread entered last, so the common case is one comparison and no table scan.
    static LAST: Cell<(*const u8, u32)> = const { Cell::new((std::ptr::null(), 0)) };
}

/// One thing that allocates, and what it has allocated since the process started.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize)]
pub struct SiteTotal {
    /// `file.rs:line`, or [`UNTAGGED`].
    pub site: String,
    /// Bytes allocated there in buffers of [`super::alloc::LARGE_BYTES`] or more.
    pub bytes: u64,
    /// How many such buffers.
    pub count: u64,
}

/// The current site of the calling thread, put back when the guard is dropped.
///
/// `#[must_use]`: a scope that is not bound to a name is dropped at once and attributes nothing.
#[must_use = "the guard is the scope: bind it (`let _site = enter();`) for as long as the work runs"]
pub struct Scope {
    previous: u32,
}

impl Drop for Scope {
    fn drop(&mut self) {
        let _ = CURRENT.try_with(|c| c.set(self.previous));
    }
}

/// Count the large allocations of this thread's current site, until the returned guard is dropped.
///
/// The site is this call's own `file:line`, so no name is written by hand and moving the line moves
/// the name with it. Must not span an `await` (see the module docs).
///
/// **Do not call it directly inside a `#[track_caller]` function.** `#[track_caller]` propagates
/// that function's caller location into the call, so the site would be named for each *caller* of
/// the function instead — one slot per call site, which fills [`SITES`] and leaves everything after
/// it untagged. Put one small function that is not `#[track_caller]` at the place to name and call
/// `enter()` there (`filestore::core::enter_write_site`).
#[track_caller]
pub fn enter() -> Scope {
    let location = std::panic::Location::caller();
    let slot = slot_for(location);
    let previous = CURRENT.try_with(|c| c.replace(slot)).unwrap_or(0);
    Scope { previous }
}

/// The slot of `location`, registering it the first time this process enters it.
fn slot_for(location: &'static std::panic::Location<'static>) -> u32 {
    let pointer = std::ptr::from_ref(location).cast::<u8>();
    // The same site as the last one on this thread is the common case (a handler that runs in a
    // loop); it costs one thread-local read.
    let (last_pointer, last_slot) = LAST.try_with(|c| c.get()).unwrap_or((std::ptr::null(), 0));
    if !pointer.is_null() && last_pointer == pointer {
        return last_slot;
    }
    let key = pointer as usize;
    // A retry covers the only race there is: two threads entering a new site at the same moment.
    for _ in 0..2 {
        let mut empty = None;
        for (index, slot) in SLOTS.iter().enumerate() {
            let known = slot.location.load(Relaxed);
            if known == key {
                let slot_id = (index + 1) as u32;
                let _ = LAST.try_with(|c| c.set((pointer, slot_id)));
                return slot_id;
            }
            if known == 0 && empty.is_none() {
                empty = Some((index, slot));
            }
        }
        if let Some((index, slot)) = empty {
            if slot.location.compare_exchange(0, key, Relaxed, Relaxed).is_ok() {
                let slot_id = (index + 1) as u32;
                let _ = LAST.try_with(|c| c.set((pointer, slot_id)));
                return slot_id;
            }
        }
    }
    // The table is full: count it as untagged rather than grow (growing allocates, and the
    // allocator cannot allocate).
    0
}

/// Count one allocation of `bytes` (at least [`super::alloc::LARGE_BYTES`]) at the calling thread's
/// current site. Called from the allocator: it must not allocate, lock or panic.
#[inline]
pub fn record_large(bytes: usize) {
    let slot = CURRENT.try_with(|c| c.get()).unwrap_or(0);
    if slot == 0 {
        UNTAGGED_BYTES.fetch_add(bytes as u64, Relaxed);
        UNTAGGED_COUNT.fetch_add(1, Relaxed);
        return;
    }
    if let Some(s) = SLOTS.get((slot - 1) as usize) {
        s.bytes.fetch_add(bytes as u64, Relaxed);
        s.count.fetch_add(1, Relaxed);
    }
}

/// The sites registered so far, by name. A site registers on `enter()`, before it allocates
/// anything, so [`totals`] cannot show a zero-byte one; this is for a test that checks which line a
/// code path names.
#[cfg(test)]
pub fn registered() -> Vec<String> {
    SLOTS
        .iter()
        .filter_map(|slot| {
            let pointer = slot.location.load(Relaxed);
            if pointer == 0 {
                return None;
            }
            // SAFETY: as in `totals`: a `&'static Location<'static>` stored by `slot_for`.
            let location: &'static std::panic::Location<'static> =
                unsafe { &*(pointer as *const std::panic::Location<'static>) };
            Some(site_name(location.file(), location.line()))
        })
        .collect()
}

/// Every site's total so far, largest first, with [`UNTAGGED`] last (it is always present).
pub fn totals() -> Vec<SiteTotal> {
    let mut out = Vec::with_capacity(SITES + 1);
    for slot in SLOTS.iter() {
        let pointer = slot.location.load(Relaxed);
        let bytes = slot.bytes.load(Relaxed);
        let count = slot.count.load(Relaxed);
        if pointer == 0 || (bytes == 0 && count == 0) {
            continue;
        }
        // SAFETY: the pointer was stored from a `&'static Location<'static>` in `slot_for`, which
        // lives as long as the program, and it is only replaced by another such pointer.
        let location: &'static std::panic::Location<'static> =
            unsafe { &*(pointer as *const std::panic::Location<'static>) };
        out.push(SiteTotal { site: site_name(location.file(), location.line()), bytes, count });
    }
    out.sort_by(|a, b| b.bytes.cmp(&a.bytes).then_with(|| a.site.cmp(&b.site)));
    out.push(SiteTotal {
        site: UNTAGGED.to_string(),
        bytes: UNTAGGED_BYTES.load(Relaxed),
        count: UNTAGGED_COUNT.load(Relaxed),
    });
    out
}

/// `...\websocket.rs`, 104 → `websocket.rs:104`.
fn site_name(file: &str, line: u32) -> String {
    let base = file.rsplit(|c| c == '/' || c == '\\').next().unwrap_or(file);
    format!("{base}:{line}")
}

/// One site's rate over the last report interval.
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize)]
pub struct SiteRate {
    pub site: String,
    /// Bytes per second over the interval.
    pub bytes_per_sec: f64,
    /// Allocations in the interval.
    pub count: u64,
}

/// Turns successive [`totals`] readings into rates, by subtracting the previous reading.
///
/// Each log line that reports a rate keeps its own `Rates`: the counters are the process's, and one
/// reader using up the interval's delta would leave the other with nothing.
#[derive(Debug, Default)]
pub struct Rates {
    previous: Option<(u64, Vec<SiteTotal>)>,
}

impl Rates {
    /// `const` so a `static Mutex<Rates>` can hold one.
    pub const fn new() -> Self {
        Self { previous: None }
    }

    /// The rates since the previous call, given the current totals and the process's uptime (seconds,
    /// from the same clock each time). On the first call there is no previous reading, so the rate is
    /// over the whole uptime.
    pub fn update(&mut self, uptime_secs: u64, totals: Vec<SiteTotal>) -> Vec<SiteRate> {
        let (elapsed, previous) = match self.previous.take() {
            Some((at, previous)) if uptime_secs > at => (uptime_secs - at, previous),
            _ => (uptime_secs.max(1), Vec::new()),
        };
        let before: std::collections::HashMap<&str, (u64, u64)> =
            previous.iter().map(|t| (t.site.as_str(), (t.bytes, t.count))).collect();
        let mut out: Vec<SiteRate> = totals
            .iter()
            .map(|t| {
                let (was_bytes, was_count) = before.get(t.site.as_str()).copied().unwrap_or((0, 0));
                let bytes = t.bytes.saturating_sub(was_bytes);
                SiteRate {
                    site: t.site.clone(),
                    bytes_per_sec: bytes as f64 / elapsed as f64,
                    count: t.count.saturating_sub(was_count),
                }
            })
            .collect();
        out.sort_by(|a, b| b.bytes_per_sec.total_cmp(&a.bytes_per_sec).then_with(|| a.site.cmp(&b.site)));
        self.previous = Some((uptime_secs, totals));
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_scope_names_its_own_line_and_nests() {
        let outer = enter();
        record_large(2 * super::super::alloc::LARGE_BYTES);
        {
            let _inner = enter();
            record_large(super::super::alloc::LARGE_BYTES);
        }
        drop(outer);
        record_large(super::super::alloc::LARGE_BYTES);
        let totals = totals();
        assert!(totals.iter().any(|t| t.site == UNTAGGED && t.bytes >= 1024 * 1024), "{totals:?}");
        // A shared process (a whole-workspace `cargo test`, not one test per process) must still
        // see two named sites here. If it does not, either the 32-slot table is full or `enter()`
        // is being called inside a `#[track_caller]` function, which names one site per caller and
        // is how this test came out untagged in the nightly (`filestore::core::enter_write_site`).
        assert!(
            totals.iter().filter(|t| t.site != UNTAGGED).count() >= 2,
            "the scope's allocations came out untagged: the site table is full, or `enter()` is \
             called inside a `#[track_caller]` function (see `enter`): {totals:?}"
        );
    }

    #[test]
    fn rates_subtract_the_previous_reading() {
        let mut rates = Rates::new();
        let first = rates.update(10, vec![SiteTotal { site: "a.rs:1".into(), bytes: 1000, count: 1 }]);
        assert!((first[0].bytes_per_sec - 100.0).abs() < 0.001, "{first:?}");
        assert_eq!(first[0].count, 1, "the first reading has no earlier one to subtract");
        let second = rates.update(20, vec![SiteTotal { site: "a.rs:1".into(), bytes: 3000, count: 3 }]);
        assert!((second[0].bytes_per_sec - 200.0).abs() < 0.001, "{second:?}");
        assert_eq!(second[0].count, 2, "the count is the interval's too, not the process's total");
    }

    #[test]
    fn a_site_name_is_the_file_and_line_only() {
        assert_eq!(site_name("crates\\srv\\src\\server\\websocket.rs", 104), "websocket.rs:104");
        assert_eq!(site_name("crates/srv-core/src/backend/mps.rs", 9), "mps.rs:9");
        assert_eq!(site_name("x.rs", 1), "x.rs:1");
    }

    /// How much the attribution costs, printed so a run says it (`--nocapture`). The bound is only a
    /// sanity ceiling (a wrong implementation that scans or locks would blow far past it): the real
    /// figure is what is printed, and the overhead is that figure times the number of sites entered
    /// and the number of large allocations a second — tens, not millions.
    #[test]
    fn the_attribution_costs_a_tens_of_nanoseconds_per_call() {
        const ROUNDS: u32 = 100_000;
        let scale = super::super::alloc::LARGE_BYTES;

        let started = std::time::Instant::now();
        let _site = enter();
        for _ in 0..ROUNDS {
            record_large(scale);
        }
        let tagged = started.elapsed();
        drop(_site);

        let started = std::time::Instant::now();
        for _ in 0..ROUNDS {
            record_large(scale);
        }
        let untagged = started.elapsed();

        let started = std::time::Instant::now();
        for _ in 0..ROUNDS {
            drop(enter());
        }
        let scoped = started.elapsed();

        let per = |d: std::time::Duration| d.as_nanos() as f64 / ROUNDS as f64;
        println!(
            "alloc site cost: record_large {:.0} ns (tagged), {:.0} ns (untagged), enter+drop {:.0} ns",
            per(tagged),
            per(untagged),
            per(scoped)
        );
        // A debug build with a loaded machine is still far under this; anything near it means the
        // hot path stopped being a thread-local read and two atomics.
        assert!(per(tagged) < 5_000.0, "{:.0} ns per tagged large allocation", per(tagged));
        assert!(per(scoped) < 20_000.0, "{:.0} ns per scope", per(scoped));
    }
}
