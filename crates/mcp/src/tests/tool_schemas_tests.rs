// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What agents are shown, held still: the whole tool list against a snapshot file, and no schema
//! may name a key twice.

use super::*;
use serde::de::{DeserializeSeed, Deserializer, Error as _, MapAccess, SeqAccess, Visitor};
use serde_json::Value;

/// The snapshot: every tool as `tools/list` sends it, the granted ones after the advertised.
const SNAPSHOT: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/src/tests/tool_list.snapshot.json");
/// Set to rewrite the snapshot from the code instead of comparing.
const UPDATE: &str = "UPDATE_TOOL_LIST_SNAPSHOT";

/// `v` as text that depends on nothing but `v`: two spaces a level, an object's keys in byte
/// order whatever order `serde_json` keeps them in for this build, scalars as `serde_json` writes them.
fn write_canonical(v: &Value, depth: usize, out: &mut String) {
    fn pad(n: usize, out: &mut String) {
        out.push_str(&"  ".repeat(n));
    }
    match v {
        Value::Object(map) if !map.is_empty() => {
            let mut keys: Vec<&String> = map.keys().collect();
            keys.sort();
            out.push_str("{\n");
            for (i, key) in keys.iter().enumerate() {
                pad(depth + 1, out);
                out.push_str(&Value::String((*key).clone()).to_string());
                out.push_str(": ");
                write_canonical(&map[*key], depth + 1, out);
                out.push_str(if i + 1 < keys.len() { ",\n" } else { "\n" });
            }
            pad(depth, out);
            out.push('}');
        }
        Value::Array(items) if !items.is_empty() => {
            out.push_str("[\n");
            for (i, item) in items.iter().enumerate() {
                pad(depth + 1, out);
                write_canonical(item, depth + 1, out);
                out.push_str(if i + 1 < items.len() { ",\n" } else { "\n" });
            }
            pad(depth, out);
            out.push(']');
        }
        scalar_or_empty => out.push_str(&scalar_or_empty.to_string()),
    }
}

/// The whole list as the snapshot file holds it.
fn rendered_tool_list() -> String {
    let every_service: Vec<String> = GRANTED.iter().map(|(service, _)| service.to_string()).collect();
    let mut out = String::new();
    write_canonical(&Value::Array(tools_for(&every_service)), 0, &mut out);
    out.push('\n');
    out
}

/// The first line where two texts differ, 1-based, with both lines cut to a readable length.
fn first_difference(was: &str, now: &str) -> String {
    let cut = |line: Option<&&str>| line.map_or("<end>".to_string(), |s| s.chars().take(240).collect::<String>());
    let (a, b): (Vec<&str>, Vec<&str>) = (was.lines().collect(), now.lines().collect());
    match (0..a.len().max(b.len())).find(|&i| a.get(i) != b.get(i)) {
        Some(i) => format!("line {}\n  snapshot: {}\n  code:     {}", i + 1, cut(a.get(i)), cut(b.get(i))),
        None => "no line differs (only the line endings or the last newline)".to_string(),
    }
}

/// The tool list is what every agent reads at the start of every session, so a change to it is
/// never a side effect: a refactor of the schemas must leave this file as it is, and a change
/// that means to alter a tool rewrites the file in the same commit, where the diff shows it.
#[test]
fn the_tool_list_is_what_the_snapshot_says() {
    let now = rendered_tool_list();
    if std::env::var_os(UPDATE).is_some() {
        std::fs::write(SNAPSHOT, &now).expect("write the snapshot");
        return;
    }
    let was = std::fs::read_to_string(SNAPSHOT).expect("read the snapshot").replace("\r\n", "\n");
    assert!(
        was == now,
        "the MCP tool list differs from {SNAPSHOT}, first at {}\nIf the change is meant, rewrite the snapshot and commit it:\n  {UPDATE}=1 cargo test -p agentmux-mcp the_tool_list_is_what_the_snapshot_says",
        first_difference(&was, &now)
    );
}

#[test]
fn the_canonical_text_does_not_depend_on_key_order() {
    let a: Value = serde_json::from_str(r#"{"b": [1, {"y": null, "x": "é\n"}], "a": {}, "c": []}"#).unwrap();
    let b: Value = serde_json::from_str(r#"{"c": [], "a": {}, "b": [1, {"x": "é\n", "y": null}]}"#).unwrap();
    let (mut ta, mut tb) = (String::new(), String::new());
    write_canonical(&a, 0, &mut ta);
    write_canonical(&b, 0, &mut tb);
    assert_eq!(ta, tb);
    assert_eq!(ta, "{\n  \"a\": {},\n  \"b\": [\n    1,\n    {\n      \"x\": \"é\\n\",\n      \"y\": null\n    }\n  ],\n  \"c\": []\n}");
}

/// Reads any JSON value and fails at the first object that names a key twice. `serde_json::Value`
/// keeps the last of the two and says nothing, so the tool would advertise one and lose the other.
struct NoKeyTwice(String);

impl<'de> DeserializeSeed<'de> for NoKeyTwice {
    type Value = ();
    fn deserialize<D: Deserializer<'de>>(self, deserializer: D) -> Result<(), D::Error> {
        deserializer.deserialize_any(self)
    }
}

impl<'de> Visitor<'de> for NoKeyTwice {
    type Value = ();
    fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str("any JSON value")
    }
    fn visit_bool<E>(self, _: bool) -> Result<(), E> {
        Ok(())
    }
    fn visit_i64<E>(self, _: i64) -> Result<(), E> {
        Ok(())
    }
    fn visit_u64<E>(self, _: u64) -> Result<(), E> {
        Ok(())
    }
    fn visit_f64<E>(self, _: f64) -> Result<(), E> {
        Ok(())
    }
    fn visit_str<E>(self, _: &str) -> Result<(), E> {
        Ok(())
    }
    fn visit_unit<E>(self) -> Result<(), E> {
        Ok(())
    }
    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<(), A::Error> {
        let mut i = 0;
        while seq.next_element_seed(NoKeyTwice(format!("{}[{i}]", self.0)))?.is_some() {
            i += 1;
        }
        Ok(())
    }
    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<(), A::Error> {
        let mut seen = std::collections::BTreeSet::new();
        while let Some(key) = map.next_key::<String>()? {
            if !seen.insert(key.clone()) {
                return Err(A::Error::custom(format!("`{key}` is declared twice in {}", self.0)));
            }
            map.next_value_seed(NoKeyTwice(format!("{}.{key}", self.0)))?;
        }
        Ok(())
    }
}

/// The first key `json` names twice in one object, as "`key` is declared twice in <path>".
fn key_named_twice(json: &str, root: &str) -> Option<String> {
    let mut de = serde_json::Deserializer::from_str(json);
    NoKeyTwice(root.to_string()).deserialize(&mut de).err().map(|e| e.to_string())
}

#[test]
fn a_key_named_twice_is_found_at_any_depth() {
    assert_eq!(key_named_twice(r#"{"a": 1, "b": {"a": 2}, "c": [{"a": 3}, {"a": 4}]}"#, "t"), None);
    let top = key_named_twice(r#"{"a": 1, "a": 2}"#, "t").unwrap();
    assert!(top.starts_with("`a` is declared twice in t"), "{top}");
    let deep = key_named_twice(r#"{"inputSchema": {"properties": {"width": {}, "fit": {}, "width": {}}}}"#, "Browser").unwrap();
    assert!(deep.starts_with("`width` is declared twice in Browser.inputSchema.properties"), "{deep}");
    let listed = key_named_twice(r#"{"anyOf": [{"x": 1}, {"y": 1, "y": 2}]}"#, "t").unwrap();
    assert!(listed.starts_with("`y` is declared twice in t.anyOf[1]"), "{listed}");
}

/// Every tool, advertised or granted: a property declared twice has two descriptions in the
/// source and one in what the agent reads.
#[test]
fn no_tool_schema_names_a_key_twice() {
    let granted = GRANTED.iter().map(|(_, def)| *def);
    let twice: Vec<String> = ADVERTISED
        .iter()
        .copied()
        .chain(granted)
        .filter_map(|def| {
            let name = serde_json::from_str::<Value>(def).ok().and_then(|v| v["name"].as_str().map(str::to_string)).unwrap_or_else(|| "a tool".to_string());
            key_named_twice(def, &name)
        })
        .collect();
    assert!(twice.is_empty(), "{}", twice.join("\n"));
}

/// Stop and Agents name the window srv counts.
#[test]
fn stop_and_agents_name_the_stop_window() {
    let window = format!("{}-second window", agentmux_common::stop_window::STOP_OVERRIDE_SECS);
    for tool in [crate::tool_schemas::STOP_TOOL, crate::tool_schemas::AGENTS_TOOL] {
        assert!(tool.contains(&window), "{window}");
        assert!(!tool.contains("30-second window"));
        assert!(!tool.contains("15-second window"));
    }
}
