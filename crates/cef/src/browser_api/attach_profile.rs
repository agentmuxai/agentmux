// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The `Debug` tool's renderer CPU profile (docs/specs/SPEC_ATTACH_TO_LIVE_INSTANCE_2026_12_19.md, section 2.2). srv holds the
//! lease and the rules (one profile at a time, the person not typing, the cap) and sends `start` and `stop` for the window that
//! holds the caller's own pane. The host calls a fixed set of CDP `Profiler` methods there (no method name comes from the request),
//! and reduces what `Profiler.stop` returns to numbers before it leaves: the functions that spent the most time, named by their
//! function and script file name only, with the share of the sampled time. No source text, URL, argument or value is in it.

use std::collections::HashMap;
use std::sync::Arc;

use axum::extract::State;
use axum::Json;
use serde::Deserialize;
use serde_json::{json, Value};

use super::attach_bridge::windows_to_read;
use super::cdp::CdpSession;
use super::shortcuts::{reply, Reply};
use crate::state::AppState;

/// The time between two samples, fixed by the host (the agent cannot change it): 1 ms costs the page a few percent.
const SAMPLE_INTERVAL_US: u64 = 1_000;
/// The functions a reduced profile lists.
const TOP: usize = 20;
/// The longest a function or file name is kept.
const NAME_MAX: usize = 60;
/// What a stop that returned no profile reduces.
static NO_PROFILE: Value = Value::Null;
/// The call-tree nodes the raw profile keeps that spent time themselves, before their callers are added.
const RAW_NODES: usize = 4_000;

#[derive(Deserialize)]
pub struct AttachProfileReq {
    pub block_id: String,
    /// `start`, `stop` (answers the reduced profile) or `abort` (stops and drops it).
    pub op: String,
    /// For `stop` and `abort`: the window `start` answered. The profile is stopped there, not in whatever window holds the pane now
    /// (the pane may have closed or moved since).
    #[serde(default)]
    pub window: Option<String>,
}

/// `POST /agentmux/browser/attach_profile`
pub async fn attach_profile(State(state): State<Arc<AppState>>, Json(req): Json<AttachProfileReq>) -> Reply {
    reply(run(&state, &req).await)
}

/// The window a profile was started in, if it is still one of AgentMux's own (an app window or floater, never an approval window).
fn pinned_window(state: &Arc<AppState>, label: &str) -> Result<String, String> {
    if state.is_approval_window(label) || !state.top_level_labels().iter().any(|l| l == label) {
        return Err("the window the profile ran in is gone".to_string());
    }
    Ok(label.to_string())
}

async fn run(state: &Arc<AppState>, req: &AttachProfileReq) -> Result<Value, String> {
    let label = match (&req.window, req.op.as_str()) {
        (Some(window), "stop" | "abort") => pinned_window(state, window)?,
        _ => windows_to_read(state, &req.block_id, false).await?.remove(0),
    };
    let mut cdp = CdpSession::attach(state, &label);
    match req.op.as_str() {
        "start" => {
            // A profile left over from a call that never stopped is dropped first, so this one is the one that is read.
            let _ = cdp.call("Profiler.stop", json!({})).await;
            call(&mut cdp, "Profiler.enable").await?;
            cdp.call("Profiler.setSamplingInterval", json!({ "interval": SAMPLE_INTERVAL_US })).await.map_err(|e| format!("profile: {e}"))?;
            call(&mut cdp, "Profiler.start").await?;
            Ok(json!({ "started": true, "interval_us": SAMPLE_INTERVAL_US, "window": label }))
        }
        "stop" | "abort" => {
            let stopped = call(&mut cdp, "Profiler.stop").await;
            let _ = call(&mut cdp, "Profiler.disable").await;
            let profile = stopped?;
            if req.op == "abort" {
                return Ok(json!({ "aborted": true }));
            }
            let inner = profile.get("profile").unwrap_or(&NO_PROFILE);
            let mut answer = reduce(inner, TOP);
            // The fuller call tree, names only. srv writes it to a file in the attach's own folder and answers the path instead.
            answer["raw"] = raw_tree(inner, RAW_NODES);
            Ok(answer)
        }
        other => Err(format!("profile: no such op {other:?}")),
    }
}

async fn call(cdp: &mut CdpSession, method: &str) -> Result<Value, String> {
    cdp.call(method, json!({})).await.map_err(|e| format!("profile: {e}"))
}

/// A function or file name as the answer may carry it: the characters of an identifier or a file name, cut short.
fn tidy_name(s: &str) -> String {
    s.chars().filter(|c| c.is_ascii_alphanumeric() || "_$.-:<>()[] ".contains(*c)).take(NAME_MAX).collect()
}

/// The file name of a script (the last part of its address, without a query or fragment); empty for native code.
fn file_of(url: &str) -> String {
    let path = url.split(['?', '#']).next().unwrap_or("");
    tidy_name(path.rsplit('/').next().unwrap_or(""))
}

/// Where the samples went: the functions that spent the most time (self time), and the idle, garbage collection and program totals.
/// A sample's time is the time since the previous sample, charged to the node that sample sits in.
pub(super) fn reduce(profile: &Value, top: usize) -> Value {
    let nodes = profile.get("nodes").and_then(Value::as_array).map(Vec::as_slice).unwrap_or_default();
    let samples = profile.get("samples").and_then(Value::as_array).map(Vec::as_slice).unwrap_or_default();
    let deltas = profile.get("timeDeltas").and_then(Value::as_array).map(Vec::as_slice).unwrap_or_default();
    let mut names: HashMap<i64, (String, String)> = HashMap::new();
    for n in nodes {
        let frame = &n["callFrame"];
        let (function, url) = (frame["functionName"].as_str().unwrap_or(""), frame["url"].as_str().unwrap_or(""));
        let function = if function.is_empty() { "(anonymous)".to_string() } else { tidy_name(function) };
        names.insert(n["id"].as_i64().unwrap_or(-1), (function, file_of(url)));
    }
    let mut by_function: HashMap<(String, String), (u64, u64)> = HashMap::new();
    let (mut total_us, mut idle_us, mut gc_us, mut program_us) = (0u64, 0u64, 0u64, 0u64);
    for (i, id) in samples.iter().enumerate() {
        let us = deltas.get(i).and_then(Value::as_i64).unwrap_or(0).max(0) as u64;
        let key = names.get(&id.as_i64().unwrap_or(-1)).cloned().unwrap_or_else(|| ("(unknown)".into(), String::new()));
        total_us += us;
        match key.0.as_str() {
            "(idle)" => idle_us += us,
            "(garbage collector)" => gc_us += us,
            "(program)" => program_us += us,
            _ => {}
        }
        let row = by_function.entry(key).or_default();
        row.0 += us;
        row.1 += 1;
    }
    let busy_us = total_us.saturating_sub(idle_us).max(1);
    let mut rows: Vec<_> = by_function.into_iter().filter(|((f, _), _)| f != "(idle)" && f != "(root)").collect();
    rows.sort_by(|a, b| b.1 .0.cmp(&a.1 .0).then_with(|| a.0.cmp(&b.0)));
    let ms = |us: u64| (us as f64 / 10.0).round() / 100.0;
    json!({
        "samples": samples.len(),
        "sampled_ms": ms(total_us),
        "idle_ms": ms(idle_us),
        "gc_ms": ms(gc_us),
        "program_ms": ms(program_us),
        "top_self_time": rows.into_iter().take(top).map(|((function, file), (us, hits))| json!({
            "function": function,
            "file": file,
            "self_ms": ms(us),
            "self_pct_of_busy": ((us as f64 / busy_us as f64) * 1000.0).round() / 10.0,
            "samples": hits,
        })).collect::<Vec<Value>>(),
    })
}

/// The call tree of a profile, names only: every node that spent time itself (the `keep` largest by self time) and the callers above
/// them, each with its parent, its function and file name, its self time and its samples. No line, column, address or argument.
pub(super) fn raw_tree(profile: &Value, keep: usize) -> Value {
    let nodes = profile.get("nodes").and_then(Value::as_array).map(Vec::as_slice).unwrap_or_default();
    let samples = profile.get("samples").and_then(Value::as_array).map(Vec::as_slice).unwrap_or_default();
    let deltas = profile.get("timeDeltas").and_then(Value::as_array).map(Vec::as_slice).unwrap_or_default();
    let mut parent: HashMap<i64, i64> = HashMap::new();
    for n in nodes {
        let id = n["id"].as_i64().unwrap_or(-1);
        for child in n["children"].as_array().map(Vec::as_slice).unwrap_or_default() {
            if let Some(c) = child.as_i64() {
                parent.insert(c, id);
            }
        }
    }
    let mut own: HashMap<i64, (u64, u64)> = HashMap::new();
    for (i, id) in samples.iter().enumerate() {
        let us = deltas.get(i).and_then(Value::as_i64).unwrap_or(0).max(0) as u64;
        let row = own.entry(id.as_i64().unwrap_or(-1)).or_default();
        row.0 += us;
        row.1 += 1;
    }
    let mut spent: Vec<(i64, u64)> = own.iter().filter(|(_, (us, _))| *us > 0).map(|(id, (us, _))| (*id, *us)).collect();
    spent.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    let dropped = spent.len().saturating_sub(keep);
    let mut wanted: std::collections::BTreeSet<i64> = std::collections::BTreeSet::new();
    for (id, _) in spent.iter().take(keep) {
        let mut at = Some(*id);
        while let Some(n) = at {
            if !wanted.insert(n) {
                break;
            }
            at = parent.get(&n).copied();
        }
    }
    let ms = |us: u64| (us as f64 / 10.0).round() / 100.0;
    let rows: Vec<Value> = nodes
        .iter()
        .filter(|n| wanted.contains(&n["id"].as_i64().unwrap_or(-1)))
        .map(|n| {
            let id = n["id"].as_i64().unwrap_or(-1);
            let frame = &n["callFrame"];
            let function = frame["functionName"].as_str().unwrap_or("");
            let (us, hits) = own.get(&id).copied().unwrap_or_default();
            json!({
                "id": id,
                "parent": parent.get(&id),
                "function": if function.is_empty() { "(anonymous)".to_string() } else { tidy_name(function) },
                "file": file_of(frame["url"].as_str().unwrap_or("")),
                "self_ms": ms(us),
                "samples": hits,
            })
        })
        .collect();
    json!({ "nodes": rows, "nodes_beyond_cap": dropped })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn node(id: i64, function: &str, url: &str) -> Value {
        json!({ "id": id, "callFrame": { "functionName": function, "url": url, "lineNumber": 10 } })
    }

    #[test]
    fn the_functions_that_spent_the_most_time_are_ranked_with_names_only() {
        let profile = json!({
            "nodes": [node(1, "(root)", ""), node(2, "renderRow", "https://app.local/assets/index-abc123.js?v=1#x"), node(3, "(idle)", ""), node(4, "(garbage collector)", ""), node(5, "", "")],
            "samples": [2, 2, 3, 3, 3, 4, 5, 2],
            "timeDeltas": [1000, 1000, 1000, 1000, 1000, 500, 250, 1000],
        });
        let out = reduce(&profile, 10);
        assert_eq!(out["samples"], 8);
        assert_eq!(out["sampled_ms"], 6.75);
        assert_eq!(out["idle_ms"], 3.0);
        assert_eq!(out["gc_ms"], 0.5);
        let rows = out["top_self_time"].as_array().unwrap();
        assert_eq!((rows[0]["function"].as_str(), rows[0]["file"].as_str(), rows[0]["self_ms"].as_f64()), (Some("renderRow"), Some("index-abc123.js"), Some(3.0)));
        assert_eq!(rows[0]["samples"], 3);
        assert_eq!(rows[0]["self_pct_of_busy"], 80.0, "3 ms of the 3.75 ms that was not idle");
        assert!(rows.iter().all(|r| r["function"] != "(idle)"), "idle is a total, not a function");
        assert_eq!(rows[2]["function"], "(anonymous)");
        let text = out.to_string();
        assert!(!text.contains("app.local") && !text.contains("https"), "{text}");
    }

    #[test]
    fn names_are_cut_to_identifier_characters_and_a_short_length() {
        assert_eq!(tidy_name("a/b\"c'<d>"), "abc<d>");
        assert_eq!(tidy_name(&"x".repeat(200)).len(), NAME_MAX);
        assert_eq!(file_of("https://h/p/q/file.js?token=secret#frag"), "file.js");
        assert_eq!(file_of(""), "");
    }

    #[test]
    fn the_raw_tree_keeps_the_nodes_that_spent_time_and_their_callers_with_names_only() {
        let profile = json!({
            "nodes": [
                { "id": 1, "callFrame": { "functionName": "(root)", "url": "" }, "children": [2, 3] },
                { "id": 2, "callFrame": { "functionName": "onKey", "url": "https://app.local/a/index-1.js?t=SECRET", "lineNumber": 5, "columnNumber": 9 }, "children": [4] },
                { "id": 3, "callFrame": { "functionName": "idleThing", "url": "" } },
                { "id": 4, "callFrame": { "functionName": "render", "url": "https://app.local/a/index-1.js" } },
            ],
            "samples": [4, 4, 2, 3],
            "timeDeltas": [1000, 1000, 500, 0],
        });
        let out = raw_tree(&profile, 10);
        let rows = out["nodes"].as_array().unwrap();
        let ids: Vec<i64> = rows.iter().map(|r| r["id"].as_i64().unwrap()).collect();
        assert_eq!(ids, vec![1, 2, 4], "the callers (1, 2) come with the node that spent time (4); node 3 spent none");
        let render = rows.iter().find(|r| r["id"] == 4).unwrap();
        assert_eq!((render["parent"].as_i64(), render["function"].as_str(), render["file"].as_str(), render["self_ms"].as_f64(), render["samples"].as_u64()), (Some(2), Some("render"), Some("index-1.js"), Some(2.0), Some(2)));
        let text = out.to_string();
        assert!(!text.contains("SECRET") && !text.contains("https") && !text.contains("lineNumber") && !text.contains("columnNumber"), "{text}");
    }

    #[test]
    fn the_raw_tree_is_cut_to_the_nodes_with_the_most_self_time() {
        let profile = json!({
            "nodes": [
                { "id": 1, "callFrame": { "functionName": "(root)", "url": "" }, "children": [2, 3] },
                { "id": 2, "callFrame": { "functionName": "big", "url": "" } },
                { "id": 3, "callFrame": { "functionName": "small", "url": "" } },
            ],
            "samples": [2, 2, 3],
            "timeDeltas": [1000, 1000, 1000],
        });
        let out = raw_tree(&profile, 1);
        let names: Vec<&str> = out["nodes"].as_array().unwrap().iter().filter_map(|r| r["function"].as_str()).collect();
        assert_eq!(names, vec!["(root)", "big"]);
        assert_eq!(out["nodes_beyond_cap"], 1);
    }

    #[test]
    fn a_profile_with_nothing_in_it_reduces_to_zeros() {
        let out = reduce(&Value::Null, 5);
        assert_eq!(out["samples"], 0);
        assert!(out["top_self_time"].as_array().unwrap().is_empty());
    }
}
