// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The `state` group of a Debug attach observe: counts that explain load (docs/specs/SPEC_ATTACH_TO_LIVE_INSTANCE_2026_12_19.md,
//! section 2.1, "instance state size"). It is srv's own memory census, the one `muxspect memory` serves: what the operating system has
//! given srv, what srv has allocated and not freed, and the count and estimated bytes of each structure that grows with use (the
//! broker's kept events by name, the dock snapshots, the frame cache, the subagent events). Names are fixed identifiers of those
//! structures; the figures are counts and bytes, never content.

use serde_json::{json, Value};

use super::AppState;
use crate::backend::mem_census;

/// The structures a reading lists, largest first; the rest are summed into `more`.
const LISTED: usize = 15;

/// One reading, on the blocking pool (the census walks each structure under its own lock; the answer says how long it took).
pub(super) async fn sizes(state: &AppState) -> Value {
    let (broker, dock, work) = (state.broker.clone(), state.dock_snapshots.clone(), state.work_store.clone());
    match tokio::task::spawn_blocking(move || {
        let mut out = shape(&mem_census::collect(&broker, &dock));
        out["tasks"] = tasks_per_board(&work);
        out
    })
    .await
    {
        Ok(out) => out,
        Err(_) => json!({ "available": false, "message": "the census did not finish" }),
    }
}

/// The task counts of each board, by position (the default first): never a board's name or a task's words. One count query
/// per board, with no task loaded.
fn tasks_per_board(work: &crate::backend::storage::store::Store) -> Value {
    match work.work_boards_sizes() {
        Ok(s) => json!({
            "boards": s.boards.iter().map(|b| json!({ "default": b.is_default, "archived": b.archived, "open": b.open, "total": b.total })).collect::<Vec<_>>(),
            "unboarded": s.unboarded,
        }),
        Err(_) => json!({ "available": false }),
    }
}

/// The report as the observe carries it.
fn shape(report: &mem_census::MemReport) -> Value {
    let rest = report.structures.iter().skip(LISTED);
    let (more_count, more_bytes) = rest.fold((0u64, 0u64), |(n, b), h| (n + 1, b + h.bytes));
    json!({
        "uptime_s": report.uptime_secs,
        "process": report.process,
        "heap": report.heap,
        "structures": report.structures.iter().take(LISTED).collect::<Vec<_>>(),
        "more": { "structures": more_count, "bytes": more_bytes },
        "counted_bytes": report.counted_bytes,
        "census_ms": report.census_ms,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use mem_census::{Held, MemReport};

    #[test]
    fn the_largest_structures_are_listed_and_the_rest_are_summed() {
        let structures: Vec<Held> = (0..20).map(|i| Held { name: format!("s{i}"), count: i, bytes: 1_000 - i * 10, groups: 0 }).collect();
        let report = MemReport { structures, counted_bytes: 5, census_ms: 3, ..MemReport::default() };
        let out = shape(&report);
        assert_eq!(out["structures"].as_array().unwrap().len(), LISTED);
        assert_eq!(out["more"]["structures"], 5);
        assert_eq!(out["more"]["bytes"], (15..20).map(|i| 1_000 - i * 10).sum::<u64>());
        assert_eq!(out["census_ms"], 3);
        assert!(out["structures"][0]["name"].is_string() && out["structures"][0]["count"].is_number());
    }
}
