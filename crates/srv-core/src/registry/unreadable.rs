// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Records this build cannot fully read, said instead of skipped.
//!
//! `DefinitionStore::list_active` and `Registry::list_active` leave a file out when its `schema_version` is outside what this
//! build supports (a newer AgentMux wrote it), when it is not JSON, or when it fails validation. The file stays on disk and a
//! later build reads it back, but until then the agent it describes is simply not there. [`explain`] reads such a file as far as
//! it goes and says why in one sentence, so every surface that lists agents can show the agent and its reason, and a start can
//! be refused with it. Nothing here writes: a record that cannot be read is never rewritten (`merge_for_write` refuses a
//! downgrade), so its unknown fields stay exactly as the newer build wrote them.

use serde::Serialize;
use serde_json::Value;

/// One record that is on disk and was not loaded.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct UnreadableRecord {
    /// The file's name without `.json`: the agent's id for a definition, the instance id for a registry record.
    pub id: String,
    /// What the record calls itself, when that much could be read; else empty.
    pub name: String,
    /// The harness it names, when that much could be read; else empty.
    pub provider: String,
    /// The record format it declares, when it declares one.
    pub schema_version: Option<u64>,
    /// Why it is not loaded, in a sentence a person can read.
    pub reason: String,
}

/// Where a record keeps what [`explain`] reads: the object holding the fields, and their names there.
pub(super) struct Shape {
    pub name_key: &'static str,
    pub provider_key: Option<&'static str>,
    /// The record's own note of the AgentMux version that wrote it (instance records have one, definitions do not).
    pub version_keys: &'static [&'static str],
    pub min: u32,
    pub max: u32,
}

/// Reads the bytes of a record that did not load, as far as they go. `why_not` is the loader's own error text, used only when
/// the file is well formed and in a supported format (so it is the record's content that is wrong).
pub(super) fn explain(bytes: &[u8], stem: &str, shape: &Shape, why_not: &str) -> UnreadableRecord {
    let mut out = UnreadableRecord { id: stem.to_string(), name: String::new(), provider: String::new(), schema_version: None, reason: String::new() };
    let value: Value = match serde_json::from_slice(bytes) {
        Ok(v) => v,
        Err(e) => {
            out.reason = format!("its record file is damaged and could not be read ({e}); it is left as it is");
            return out;
        }
    };
    let data = value.get("data");
    let text = |key: &str| data.and_then(|d| d.get(key)).and_then(Value::as_str).unwrap_or_default().to_string();
    out.name = text(shape.name_key);
    if let Some(key) = shape.provider_key {
        out.provider = text(key);
    }
    out.schema_version = value.get("schema_version").and_then(Value::as_u64);
    out.reason = match out.schema_version {
        Some(v) if v > u64::from(shape.max) => {
            let by = shape.version_keys.iter().map(|k| text(k)).find(|s| !s.is_empty());
            match by {
                Some(version) => format!("made by a newer AgentMux, version {version} (record format {v}; this version reads up to {})", shape.max),
                None => format!("made by a newer AgentMux (record format {v}; this version reads up to {})", shape.max),
            }
        }
        Some(v) if v < u64::from(shape.min) => format!("made by an older AgentMux whose record format ({v}) this version no longer reads"),
        Some(_) => format!("its record is incomplete or does not make sense to this version ({why_not})"),
        None => "its record says nothing of its format, so this version does not touch it".to_string(),
    };
    out
}

#[cfg(test)]
#[path = "unreadable_tests.rs"]
mod tests;
