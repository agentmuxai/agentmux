// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! How `Tasks` words an epic (docs/specs/SPEC_KANBAN_EPICS_2026_12_31.md). srv decides who is told; this only
//! prints what it answered.

use serde_json::Value;

fn said<'a>(v: &'a Value, key: &str) -> &'a str {
    v.get(key).and_then(Value::as_str).unwrap_or("")
}

fn number(v: &Value, key: &str) -> i64 {
    v.get(key).and_then(Value::as_i64).unwrap_or(0)
}

fn lines(v: &Value, keys: &[&str]) -> String {
    keys.iter().map(|k| said(v, k)).filter(|s| !s.is_empty()).map(|s| format!("\n{s}")).collect()
}

/// `Part of E3: <name>` under a task, and what srv has to say about it.
pub(super) fn line(v: &Value) -> String {
    lines(v, &["epic", "epic_error", "epic_note"])
}

/// What srv has to say about an `edit` that moved a task between epics.
pub(super) fn note(v: &Value) -> String {
    lines(v, &["epic_note"])
}

/// The answer to an `edit` of an epic itself; `None` for a task's.
pub(super) fn edited(v: &Value) -> Option<String> {
    let id = said(v, "id");
    (v.get("edited").and_then(Value::as_bool) == Some(true) && !id.is_empty()).then(|| format!("Epic {id}: edit done."))
}

/// Refuses an epic's `done_when` that is no list: it would be dropped, and the epic made without its points.
pub(super) fn check_points(arguments: &Value) -> anyhow::Result<()> {
    let epic = said(arguments, "kind").trim().eq_ignore_ascii_case("epic");
    let unreadable = arguments.get("done_when").is_some_and(|d| !d.is_null() && !d.is_array());
    anyhow::ensure!(!(epic && unreadable), "Tasks enqueue: done_when of an epic is a list of sentences; nothing was made");
    Ok(())
}

/// srv's "no epic E3", from a refusal's body; `None` for a task's.
pub(super) fn missing(body: &str) -> Option<String> {
    let v: Value = serde_json::from_str(body).ok()?;
    let why = said(&v, "error");
    why.starts_with("no epic ").then(|| why.to_string())
}

/// The answer to `enqueue` with `kind: "epic"`; `None` for a task's answer.
pub(super) fn made(v: &Value) -> Option<String> {
    let (id, name) = (said(v, "id"), said(v, "name"));
    (!name.is_empty() && said(v, "epic") == id)
        .then(|| format!("Made epic {id}: {name}. Add tasks with epic: \"{id}\" on enqueue or edit; get {id} reads it."))
}

fn counts(v: &Value) -> String {
    format!("{} done, {} in progress, {} not started", number(v, "done"), number(v, "doing"), number(v, "todo"))
}

/// `get E3`.
pub(super) fn text(v: &Value) -> String {
    let owner = said(v, "owner");
    let mut out = format!("epic {} ({}", said(v, "epic_ref"), said(v, "state"));
    if !owner.is_empty() {
        out.push_str(&format!(", owned by {owner}"));
    }
    out.push_str(&format!(")\nName: {}\n", said(v, "name")));
    let goal = said(v, "goal");
    if !goal.is_empty() {
        out.push_str(&format!("Goal: {goal}\n"));
    }
    let points = v.get("done_when").and_then(Value::as_array).cloned().unwrap_or_default();
    for (i, point) in points.iter().filter_map(Value::as_str).enumerate() {
        out.push_str(&format!("Done when {}. {point}\n", i + 1));
    }
    out.push_str(&format!("Tasks: {}", counts(v)));
    for task in v.get("tasks").and_then(Value::as_array).into_iter().flatten() {
        out.push_str(&format!("\n  {} [{}] {}", said(task, "ref"), said(task, "state"), said(task, "title")));
    }
    out
}

/// `list` with `epic: "all"`.
pub(super) fn list_text(epics: &[Value]) -> String {
    if epics.is_empty() {
        return "No epics that you can see.".to_string();
    }
    let lines: Vec<String> = epics
        .iter()
        .map(|e| format!("{} ({}) {}: {}", said(e, "ref"), said(e, "state"), said(e, "name"), counts(e)))
        .collect();
    lines.join("\n")
}
