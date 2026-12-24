// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Which learned skills an agent uses (spec §10), read from the lines it writes: a call of the harness's `Skill` tool,
//! or a read of a skill's `SKILL.md`. Counts only: a name and a time, never the call's text. Where a harness writes
//! neither, use is not measured.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex, OnceLock};

use serde_json::Value;

use crate::backend::storage::store::Store;

/// How many counted calls are remembered, so that a line written again is not a second use.
const SEEN: usize = 256;

static STORE: OnceLock<Arc<Store>> = OnceLock::new();
static COUNTED: Mutex<VecDeque<String>> = Mutex::new(VecDeque::new());

/// The catalog store the records live in. Attached once at boot.
pub fn attach_store(store: Arc<Store>) {
    let _ = STORE.set(store);
}

/// Whether `line` can name a skill: a substring test, so most lines cost nothing.
fn wants(line: &str) -> bool {
    line.contains("\"tool_use\"") && (line.contains("\"Skill\"") || line.contains("SKILL.md"))
}

/// The skills the line's tool calls used, as `(tool_use id, skill name)`.
pub fn used_in(line: &str) -> Vec<(String, String)> {
    if !wants(line) {
        return Vec::new();
    }
    let Ok(v) = serde_json::from_str::<Value>(line) else { return Vec::new() };
    if v.get("type").and_then(Value::as_str) != Some("assistant") {
        return Vec::new();
    }
    let Some(blocks) = v.pointer("/message/content").and_then(Value::as_array) else { return Vec::new() };
    blocks
        .iter()
        .filter(|b| b.get("type").and_then(Value::as_str) == Some("tool_use"))
        .filter_map(|b| {
            let id = b.get("id")?.as_str()?;
            let name = skill_named(b.get("name")?.as_str()?, b.get("input")?)?;
            Some((id.to_string(), name.to_string()))
        })
        .collect()
}

fn skill_named<'a>(tool: &str, input: &'a Value) -> Option<&'a str> {
    let name = match tool {
        // AgentMux's own skills reach Claude as `agentmux:<name>`; another plugin's skill is not one of ours.
        "Skill" => {
            let called = input.get("skill")?.as_str()?;
            match called.split_once(':') {
                Some((plugin, name)) => (plugin == "agentmux").then_some(name)?,
                None => called,
            }
        }
        "Read" => skill_of_path(input.get("file_path")?.as_str()?)?,
        _ => return None,
    };
    (!name.is_empty()).then_some(name)
}

/// The `<name>` of `…/skills/<name>/SKILL.md`, with either slash.
fn skill_of_path(path: &str) -> Option<&str> {
    let mut parts = path.rsplit(['/', '\\']);
    if parts.next()? != "SKILL.md" {
        return None;
    }
    let name = parts.next()?;
    (parts.next()? == "skills").then_some(name)
}

/// The names `records` (newline-terminated lines) used, each call once.
fn fresh(records: &[u8], counted: &mut VecDeque<String>) -> Vec<String> {
    let mut names = Vec::new();
    for raw in records.split(|b| *b == b'\n') {
        let Ok(line) = std::str::from_utf8(raw) else { continue };
        for (id, name) in used_in(line) {
            if counted.contains(&id) {
                continue;
            }
            counted.push_back(id);
            if counted.len() > SEEN {
                counted.pop_front();
            }
            names.push(name);
        }
    }
    names
}

/// Count the skills `records`, an agent's own output in `zone`, used. The write is off the caller's thread: the caller
/// is appending a transcript and must not wait on the catalog.
pub fn note_records(zone: &str, records: &[u8]) {
    let Some(store) = STORE.get() else { return };
    let Some(agent) = crate::backend::audit_activity::agent_of_zone(zone) else { return };
    let names = fresh(records, &mut COUNTED.lock().unwrap_or_else(|e| e.into_inner()));
    if names.is_empty() {
        return;
    }
    let (store, agent, now) = (store.clone(), agent.to_string(), agentmux_common::time::now_ms());
    let _ = std::thread::Builder::new().name("skill-use".into()).spawn(move || {
        for name in names {
            if let Err(error) = store.learned_skill_note_use(&agent, &name, now) {
                tracing::warn!(%error, "learned skills: a use was not counted");
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn call(id: &str, tool: &str, input: Value) -> String {
        json!({ "type": "assistant", "message": { "content": [{ "type": "tool_use", "id": id, "name": tool, "input": input }] } }).to_string()
    }

    fn names(line: &str) -> Vec<String> {
        used_in(line).into_iter().map(|(_, n)| n).collect()
    }

    #[test]
    fn a_skill_call_and_a_read_of_its_file_name_the_skill() {
        assert_eq!(names(&call("1", "Skill", json!({ "skill": "agentmux:fix-ci" }))), ["fix-ci"]);
        assert_eq!(names(&call("2", "Skill", json!({ "skill": "fix-ci" }))), ["fix-ci"]);
        assert_eq!(names(&call("3", "Read", json!({ "file_path": "/w/plugin/skills/fix-ci/SKILL.md" }))), ["fix-ci"]);
        assert_eq!(names(&call("4", "Read", json!({ "file_path": "C:\\w\\skills\\fix-ci\\SKILL.md" }))), ["fix-ci"]);
    }

    #[test]
    fn other_calls_name_no_skill() {
        for line in [
            call("1", "Skill", json!({ "skill": "other:fix-ci" })),
            call("2", "Read", json!({ "file_path": "/w/docs/SKILL.md" })),
            call("3", "Edit", json!({ "file_path": "/w/skills/fix-ci/SKILL.md" })),
            json!({ "type": "user", "message": { "content": "call \"tool_use\" \"Skill\"" } }).to_string(),
        ] {
            assert!(names(&line).is_empty(), "{line}");
        }
    }

    #[test]
    fn a_line_written_again_is_one_use() {
        let line = format!("{}\n", call("1", "Skill", json!({ "skill": "fix-ci" })));
        let mut counted = VecDeque::new();
        assert_eq!(fresh(line.as_bytes(), &mut counted), ["fix-ci"]);
        assert!(fresh(line.as_bytes(), &mut counted).is_empty());
    }
}
