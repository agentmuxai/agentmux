// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! srv's own memory, and what holds it: one report, logged every few minutes and served to
//! `muxspect memory`.
//!
//! Three things are read side by side, because the question on a machine where srv has grown large
//! is which of them the memory is in:
//!
//! 1. What the operating system has given the process ([`process`]).
//! 2. What srv has allocated and not freed ([`alloc`]). Committed memory far above this is memory the
//!    heap keeps after it was freed, and no structure holds it.
//! 3. The structures known to grow with use, each with its count and an estimate of its bytes
//!    ([`Held`]). Live bytes far above their sum is a structure this census does not know.
//!
//! The bytes of a structure are an estimate: the content of its strings and JSON values plus the
//! room its lists reserve, not the allocator's rounding. Taking the census walks each structure
//! under its own lock, one at a time; the report says how long that took.
//!
//! Report: `docs/reports/REPORT_SRV_MEMORY_UNDER_400MB_2026_12_01.md` (step 0 of its plan).

pub mod alloc;
pub mod process;
pub mod sites;

use std::time::{Duration, Instant};

use serde_json::Value;

use crate::backend::dock_snapshot::DockSnapshotCache;
use crate::backend::mps::Broker;
use crate::backend::subagent_watcher::{SubagentEvent, SubagentEventType};

/// The log line's target: `muxlog srv grep srv_mem`.
pub const LOG_TARGET: &str = "srv_mem";

/// The first report comes this long after start, when the windows and agents are restored.
pub const FIRST_REPORT_AFTER: Duration = Duration::from_secs(60);
/// Then one report per interval. The census walks every kept event, so it is not taken every few
/// seconds; a day of use still gives 288 readings.
pub const REPORT_EVERY: Duration = Duration::from_secs(300);

/// How many structures the log line names, largest first. `muxspect memory` lists all of them.
const LOGGED_STRUCTURES: usize = 12;

/// How many allocation sites the log line names, largest rate first.
const LOGGED_SITES: usize = 5;

/// The previous reading of the allocation sites, so the line reports the rate since the last one.
/// One reader only (this line); `muxspect memory` shows the totals.
static SITE_RATES: std::sync::Mutex<sites::Rates> = std::sync::Mutex::new(sites::Rates::new());

/// A JSON object is a B-tree of keys and values. This is the room one entry takes in it besides the
/// key's text and the value's own content: the key's `String`, the `Value`, and the usual third of a
/// node that is empty.
const JSON_MAP_ENTRY_BYTES: usize = (std::mem::size_of::<String>() + std::mem::size_of::<Value>()) * 3 / 2;

/// One structure that grows with use: how much it holds now.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize)]
pub struct Held {
    /// The structure; for the broker's kept events, with the event's name.
    pub name: String,
    /// Entries held (events, nodes, frames).
    pub count: u64,
    /// An estimate of their bytes on the heap.
    pub bytes: u64,
    /// How many lists the entries are in (scopes, subagents, panes); 0 where there is one list.
    pub groups: u64,
}

/// One reading of srv's memory.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize)]
pub struct MemReport {
    pub uptime_secs: u64,
    pub process: process::ProcessFigures,
    /// `None` in a process that does not count its allocations (see [`alloc::counts`]).
    pub heap: Option<alloc::HeapCounts>,
    /// The bytes of large allocations each named site has made since the process started, largest
    /// first, then [`sites::UNTAGGED`] for the ones no site was around (see [`sites`]).
    pub alloc_sites: Vec<sites::SiteTotal>,
    /// Largest first.
    pub structures: Vec<Held>,
    /// The structures' bytes together.
    pub counted_bytes: u64,
    /// How long the census of the structures took.
    pub census_ms: u64,
}

/// An estimate of the heap bytes behind a JSON value (not the `Value` itself, which its holder
/// counts): string text, array slots and object entries, all the way down.
pub fn json_bytes(value: &Value) -> usize {
    match value {
        Value::Null | Value::Bool(_) | Value::Number(_) => 0,
        Value::String(text) => text.capacity(),
        Value::Array(items) => items.capacity() * std::mem::size_of::<Value>() + items.iter().map(json_bytes).sum::<usize>(),
        Value::Object(entries) => entries.iter().map(|(key, item)| key.len() + JSON_MAP_ENTRY_BYTES + json_bytes(item)).sum(),
    }
}

/// An estimate of the heap bytes behind one subagent event.
pub fn subagent_event_bytes(event: &SubagentEvent) -> usize {
    let content = match &event.event_type {
        SubagentEventType::Text { content } | SubagentEventType::Result { content } => content.capacity(),
        SubagentEventType::ToolUse { name, input } => name.capacity() + json_bytes(input),
        SubagentEventType::ToolResult { preview, .. } => preview.capacity(),
        SubagentEventType::Progress { output } => output.capacity(),
    };
    event.agent_id.capacity() + content
}

/// Take a reading. Blocking work (a walk of every counted structure, each under its own lock): call
/// it from the blocking pool.
pub fn collect(broker: &Broker, dock: &DockSnapshotCache) -> MemReport {
    let started = Instant::now();
    let mut structures = broker.kept_events_census();
    structures.push(dock.census());
    structures.push(crate::backend::storage::filestore::frames::cache_census());
    if let Some(watcher) = crate::backend::subagent_watcher::global() {
        structures.push(watcher.events_census());
    }
    let census_ms = started.elapsed().as_millis() as u64;
    assemble(
        crate::backend::sysinfo::uptime_secs(),
        process::own(),
        alloc::counts(),
        sites::totals(),
        structures,
        census_ms,
    )
}

fn assemble(
    uptime_secs: u64,
    process: process::ProcessFigures,
    heap: Option<alloc::HeapCounts>,
    alloc_sites: Vec<sites::SiteTotal>,
    mut structures: Vec<Held>,
    census_ms: u64,
) -> MemReport {
    structures.sort_by(|a, b| b.bytes.cmp(&a.bytes).then_with(|| a.name.cmp(&b.name)));
    let counted_bytes = structures.iter().map(|held| held.bytes).sum();
    MemReport { uptime_secs, process, heap, alloc_sites, structures, counted_bytes, census_ms }
}

/// Bytes as megabytes with one decimal: `12.3`.
fn mb(bytes: u64) -> String {
    format!("{:.1}", bytes as f64 / (1024.0 * 1024.0))
}

fn mb_or_unknown(bytes: Option<u64>) -> String {
    bytes.map_or_else(|| "unknown".to_string(), mb)
}

fn count_or_unknown(count: Option<u32>) -> String {
    count.map_or_else(|| "unknown".to_string(), |n| n.to_string())
}

/// The structures as one log field, largest first: `name=count/MB` and, where there are several
/// lists, `/lists`. Past [`LOGGED_STRUCTURES`] the rest are summed.
fn structures_field(structures: &[Held]) -> String {
    let mut parts: Vec<String> = structures
        .iter()
        .take(LOGGED_STRUCTURES)
        .map(|held| {
            let lists = if held.groups > 0 { format!("/{} lists", held.groups) } else { String::new() };
            format!("{}={}/{}MB{lists}", held.name, held.count, mb(held.bytes))
        })
        .collect();
    let rest = &structures[structures.len().min(LOGGED_STRUCTURES)..];
    if !rest.is_empty() {
        parts.push(format!("{} more={}MB", rest.len(), mb(rest.iter().map(|held| held.bytes).sum())));
    }
    parts.join("; ")
}

/// The allocation sites as one log field, largest rate first: `site=MB/s (count)`. The untagged
/// remainder is always named last, so a reader can tell how much the named sites miss.
pub(crate) fn alloc_sites_field(rates: &[sites::SiteRate]) -> String {
    let mbps = |bytes_per_sec: f64| format!("{:.1}", bytes_per_sec / (1024.0 * 1024.0));
    let named: Vec<&sites::SiteRate> = rates.iter().filter(|r| r.site != sites::UNTAGGED).collect();
    let mut parts: Vec<String> = named
        .iter()
        .take(LOGGED_SITES)
        .map(|r| format!("{}={}MB/s ({})", r.site, mbps(r.bytes_per_sec), r.count))
        .collect();
    if named.len() > LOGGED_SITES {
        let rest: f64 = named.iter().skip(LOGGED_SITES).map(|r| r.bytes_per_sec).sum();
        parts.push(format!("{} more={}MB/s", named.len() - LOGGED_SITES, mbps(rest)));
    }
    let untagged = rates.iter().find(|r| r.site == sites::UNTAGGED);
    parts.push(match untagged {
        Some(u) => format!("untagged={}MB/s ({})", mbps(u.bytes_per_sec), u.count),
        None => "untagged=0.0MB/s (0)".to_string(),
    });
    parts.join("; ")
}

/// Write the reading as one log line.
pub fn log(report: &MemReport) {
    let heap = report.heap.unwrap_or_default();
    let counted = report.heap.is_some();
    let rates = SITE_RATES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .update(report.uptime_secs, report.alloc_sites.clone());
    tracing::info!(
        target: LOG_TARGET,
        uptime_secs = report.uptime_secs,
        private_mb = %mb_or_unknown(report.process.private_bytes),
        resident_mb = %mb(report.process.resident_bytes),
        threads = %count_or_unknown(report.process.threads),
        handles = %count_or_unknown(report.process.handles),
        heap_counted = counted,
        heap_live_mb = %mb(heap.live_bytes),
        heap_live_blocks = heap.live_blocks,
        heap_allocated_total_mb = %mb(heap.allocated_total_bytes),
        large_allocs = heap.large_count,
        large_allocs_total_mb = %mb(heap.large_total_bytes),
        largest_alloc_mb = %mb(heap.largest_bytes),
        alloc_sites = %alloc_sites_field(&rates),
        structures_mb = %mb(report.counted_bytes),
        structures = %structures_field(&report.structures),
        census_ms = report.census_ms,
        "srv memory"
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn held(name: &str, count: u64, bytes: u64, groups: u64) -> Held {
        Held { name: name.to_string(), count, bytes, groups }
    }

    #[test]
    fn a_json_value_is_sized_by_its_text_and_its_entries() {
        assert_eq!(json_bytes(&json!(null)), 0);
        assert_eq!(json_bytes(&json!(12.5)), 0);
        let text = "x".repeat(1000);
        assert!(json_bytes(&json!(text)) >= 1000);
        // An object: each key, an entry's room, and the value's own content.
        let object = json!({ "text": text, "n": 1 });
        let expected = "text".len() + "n".len() + 2 * JSON_MAP_ENTRY_BYTES + 1000;
        assert!(json_bytes(&object) >= expected, "{} < {expected}", json_bytes(&object));
        // An array: a slot per item, and what the items hold.
        let array = json!([text, text, { "k": text }]);
        assert!(json_bytes(&array) >= 3 * std::mem::size_of::<Value>() + 3000 + JSON_MAP_ENTRY_BYTES);
        // Nesting adds up, it does not multiply.
        assert!(json_bytes(&json!({ "a": { "b": [text] } })) < 2000);
    }

    #[test]
    fn a_subagent_event_is_sized_by_what_it_carries() {
        let event = |event_type| SubagentEvent { agent_id: "a".repeat(10), event_type, timestamp: 1 };
        let text = "y".repeat(500);
        assert!(subagent_event_bytes(&event(SubagentEventType::Text { content: text.clone() })) >= 510);
        assert!(subagent_event_bytes(&event(SubagentEventType::Progress { output: text.clone() })) >= 510);
        assert!(subagent_event_bytes(&event(SubagentEventType::ToolResult { is_error: false, preview: text.clone() })) >= 510);
        let tool = SubagentEventType::ToolUse { name: "Bash".to_string(), input: json!({ "command": text }) };
        assert!(subagent_event_bytes(&event(tool)) >= 10 + 4 + 500 + JSON_MAP_ENTRY_BYTES);
    }

    #[test]
    fn a_report_lists_the_largest_structure_first_and_sums_them() {
        let structures = vec![held("small", 1, 10, 0), held("large", 5, 3000, 2), held("middle", 2, 200, 0)];
        let report = assemble(7, process::ProcessFigures::default(), None, Vec::new(), structures, 3);
        let names: Vec<&str> = report.structures.iter().map(|h| h.name.as_str()).collect();
        assert_eq!(names, ["large", "middle", "small"]);
        assert_eq!(report.counted_bytes, 3210);
        assert_eq!((report.uptime_secs, report.census_ms), (7, 3));
    }

    #[test]
    fn the_log_field_names_the_sites_by_rate_and_always_the_untagged_share() {
        let mib = 1024.0 * 1024.0;
        let rate = |site: &str, bps: f64, count: u64| sites::SiteRate { site: site.to_string(), bytes_per_sec: bps, count };
        let rates = vec![rate("websocket.rs:104", 41.2 * mib, 312), rate("store.rs:430", 2.0 * mib, 9), rate(sites::UNTAGGED, 10.0 * mib, 90)];
        assert_eq!(
            alloc_sites_field(&rates),
            "websocket.rs:104=41.2MB/s (312); store.rs:430=2.0MB/s (9); untagged=10.0MB/s (90)"
        );
        assert_eq!(alloc_sites_field(&[]), "untagged=0.0MB/s (0)");
    }

    #[test]
    fn the_log_field_sums_the_sites_it_does_not_name() {
        let mib = 1024.0 * 1024.0;
        let rates: Vec<sites::SiteRate> = (0..LOGGED_SITES + 2)
            .map(|i| sites::SiteRate { site: format!("s{i}.rs:1"), bytes_per_sec: mib, count: 1 })
            .collect();
        let field = alloc_sites_field(&rates);
        assert!(field.contains("; 2 more=2.0MB/s;"), "{field}");
        assert!(field.contains(sites::UNTAGGED), "{field}");
    }

    #[test]
    fn the_log_field_names_each_structure_with_its_count_size_and_lists() {
        let mib = 1024 * 1024;
        let structures = vec![held("kept events: bash:output", 2048, 3 * mib, 3), held("decoded frame cache", 12, mib / 2, 0)];
        assert_eq!(structures_field(&structures), "kept events: bash:output=2048/3.0MB/3 lists; decoded frame cache=12/0.5MB");
        assert_eq!(structures_field(&[]), "");
    }

    #[test]
    fn the_log_field_sums_what_it_does_not_name() {
        let mib = 1024 * 1024;
        let structures: Vec<Held> = (0..LOGGED_STRUCTURES + 3).map(|i| held(&format!("s{i}"), 1, mib, 0)).collect();
        let field = structures_field(&structures);
        assert_eq!(field.matches(';').count(), LOGGED_STRUCTURES, "{field}");
        assert!(field.ends_with("; 3 more=3.0MB"), "{field}");
    }

    #[test]
    fn unknown_figures_say_so() {
        assert_eq!(mb_or_unknown(None), "unknown");
        assert_eq!(mb_or_unknown(Some(1024 * 1024 * 3 / 2)), "1.5");
        assert_eq!(count_or_unknown(None), "unknown");
        assert_eq!(count_or_unknown(Some(187)), "187");
    }

    /// A reading of this test process: the structures it can reach are there, and the census is
    /// quick when they are empty.
    #[test]
    fn a_reading_has_the_process_and_every_counted_structure() {
        let report = collect(&Broker::new(), &DockSnapshotCache::new());
        assert!(report.process.resident_bytes > 0);
        let names: Vec<&str> = report.structures.iter().map(|h| h.name.as_str()).collect();
        assert!(names.contains(&"tool status cache"), "{names:?}");
        assert!(names.contains(&"decoded frame cache"), "{names:?}");
        log(&report);
    }
}
