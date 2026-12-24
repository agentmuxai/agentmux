// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! `pack.yaml`, the manifest of a pack (docs/specs/SPEC_PACK_FILE_2026_12_23.md §2).

use agentmux_common::update_manifest::version_core;

use super::yaml::{self, Node};
use super::{refuse, Refusal};
use crate::backend::widget::packages::{valid_id, valid_icon, valid_semver};

/// The only manifest version this build reads.
pub const MANIFEST_VERSION: u64 = 1;
/// The plan file a pack may carry.
pub const PLAN_FILE: &str = "factory.json";

const FIELDS: [&str; 10] = ["manifestVersion", "id", "version", "name", "summary", "icon", "minAgentMux", "widgets", "skills", "factory"];
/// Room for a later version's additions; read and ignored.
const IGNORED_FIELD: &str = "x-agentmux";

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Manifest {
    pub id: String,
    pub version: String,
    pub name: String,
    pub summary: String,
    /// A Font Awesome name, never a file: nothing is loaded from a pack to show it.
    pub icon: Option<String>,
    pub min_agentmux: Option<String>,
    /// The widgets it lists, by folder name (`widgets/<name>`).
    pub widgets: Vec<String>,
    /// The skills it lists, by folder name (`skills/<name>`).
    pub skills: Vec<String>,
    pub factory: bool,
}

type Entries = Vec<(String, Node)>;

/// Read the manifest. `running` is this AgentMux's version: what the pack asks of it is read first, so a newer
/// pack is told apart from a wrong one.
pub fn read(text: &str, running: &str) -> Result<Manifest, Refusal> {
    let root = yaml::parse(text).map_err(|e| refuse("yaml", format!("pack.yaml {e}")))?;
    let Node::Map(entries) = root else {
        return Err(refuse("bad-field", "pack.yaml must be a list of fields (name: value)"));
    };
    let asked = get(&entries, "minAgentMux").and_then(|n| match n {
        Node::Text { value, .. } => Some(value.clone()),
        _ => None,
    });
    format_version(&entries, asked.as_deref(), running)?;
    let min_agentmux = match get(&entries, "minAgentMux") {
        None => None,
        Some(_) => {
            let min = text_of(&entries, "minAgentMux", 64)?;
            let (Some(wanted), true) = (version_core(&min), valid_semver(&min)) else {
                return Err(refuse("bad-field", format!("minAgentMux {min:?} isn't a version like 1.2.0")));
            };
            if version_core(running).is_some_and(|here| wanted > here) {
                return Err(refuse("needs-newer-app", format!("this pack needs AgentMux {min} or newer; this one is {running}")));
            }
            Some(min)
        }
    };
    if let Some((key, _)) = entries.iter().find(|(k, _)| k != IGNORED_FIELD && !FIELDS.contains(&k.as_str())) {
        return Err(refuse("unknown-field", format!("pack.yaml has a field this AgentMux doesn't know: {key:?}")));
    }
    let id = text_of(&entries, "id", 64)?;
    if !valid_id(&id) {
        return Err(refuse("bad-field", format!("id {id:?} must look like publisher.name (lowercase letters, digits, -)")));
    }
    let version = text_of(&entries, "version", 64)?;
    if !valid_semver(&version) || !version.bytes().all(|b| b.is_ascii_alphanumeric() || b".-+".contains(&b)) {
        return Err(refuse("bad-field", format!("version {version:?} isn't a version like 1.2.0")));
    }
    let factory = match get(&entries, "factory") {
        None => false,
        Some(_) => {
            let path = text_of(&entries, "factory", 180)?;
            if escapes(&path) {
                return Err(stays_inside("factory", &path));
            }
            if path != PLAN_FILE {
                return Err(refuse("bad-field", format!("factory {path:?}: the plan file is {PLAN_FILE}")));
            }
            true
        }
    };
    let icon = match get(&entries, "icon") {
        None => None,
        Some(_) => Some(text_of(&entries, "icon", 60)?),
    };
    if !valid_icon(&icon) {
        return Err(refuse("bad-field", "icon is the name of an icon (lowercase letters, digits and -), not a file"));
    }
    Ok(Manifest {
        icon,
        id,
        version,
        name: shown(&entries, "name", 60)?,
        summary: shown(&entries, "summary", 300)?,
        min_agentmux,
        widgets: listed(&entries, "widgets")?,
        skills: listed(&entries, "skills")?,
        factory,
    })
}

fn get<'a>(entries: &'a Entries, key: &str) -> Option<&'a Node> {
    entries.iter().find(|(k, _)| k == key).map(|(_, v)| v)
}

fn format_version(entries: &Entries, asked: Option<&str>, running: &str) -> Result<(), Refusal> {
    let Some(Node::Text { value, quoted: false }) = get(entries, "manifestVersion") else {
        return Err(refuse("bad-field", format!("pack.yaml needs manifestVersion: {MANIFEST_VERSION}")));
    };
    match value.parse::<u64>() {
        Ok(MANIFEST_VERSION) => Ok(()),
        Ok(newer) if newer > MANIFEST_VERSION => {
            let asked = asked.map(|a| format!(" (it asks for {a:?} or newer)")).unwrap_or_default();
            Err(refuse(
                "newer-format",
                format!("this pack is manifestVersion {newer} and AgentMux {running} reads {MANIFEST_VERSION}: it needs a newer AgentMux{asked}"),
            ))
        }
        _ => Err(refuse("bad-field", format!("pack.yaml needs manifestVersion: {MANIFEST_VERSION}"))),
    }
}

/// Whether a bare word would be read as something other than text by a YAML reader.
fn reads_as_something_else(v: &str) -> bool {
    const WORDS: [&str; 9] = ["null", "~", "true", "false", "yes", "no", "on", "off", ""];
    let dated = v.len() >= 10 && v.as_bytes()[..4].iter().all(u8::is_ascii_digit) && v.as_bytes()[4] == b'-';
    WORDS.contains(&v.to_ascii_lowercase().as_str())
        || v.parse::<f64>().is_ok()
        || v.starts_with("0x")
        || v.starts_with("0o")
        || v.bytes().all(|b| b.is_ascii_digit() || b == b'_')
        || dated
}

/// A required field of text, `1..=max` characters.
fn text_of(entries: &Entries, key: &str, max: usize) -> Result<String, Refusal> {
    match get(entries, key) {
        None => Err(refuse("bad-field", format!("pack.yaml needs {key}"))),
        Some(Node::Text { value, quoted }) => {
            if value.trim().is_empty() {
                return Err(refuse("bad-field", format!("{key} is empty")));
            }
            if !quoted && reads_as_something_else(value) {
                return Err(refuse("bad-field", format!("{key} must be text: put {value:?} in quotes")));
            }
            if value.chars().count() > max {
                return Err(refuse("bad-field", format!("{key} is longer than {max} characters")));
            }
            Ok(value.clone())
        }
        Some(_) => Err(refuse("bad-field", format!("{key} must be one line of text"))),
    }
}

/// Text a person is shown before they approve: nothing in it that hides or reorders what they read.
fn shown(entries: &Entries, key: &str, max: usize) -> Result<String, Refusal> {
    let value = text_of(entries, key, max)?;
    if value.chars().any(|c| c.is_control() || matches!(c, '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{2069}' | '\u{feff}')) {
        return Err(refuse("bad-field", format!("{key} has a line break or an invisible character")));
    }
    Ok(value)
}

/// Whether a path names something outside the folder it is written in.
fn escapes(path: &str) -> bool {
    path.starts_with('/') || path.contains('\\') || path.contains(':') || path.split('/').any(|part| part == "..")
}

fn stays_inside(field: &str, path: &str) -> Refusal {
    refuse("path-escapes", format!("{field} lists {path:?}; a path in pack.yaml stays inside the pack"))
}

/// A list such as `widgets`: each entry `<field>/<name>`, none twice. Absent is empty.
fn listed(entries: &Entries, field: &str) -> Result<Vec<String>, Refusal> {
    let items = match get(entries, field) {
        None => return Ok(Vec::new()),
        Some(Node::List(items)) => items,
        Some(_) => return Err(refuse("bad-field", format!("{field} must be a list"))),
    };
    let mut names: Vec<String> = Vec::new();
    for item in items {
        let Node::Text { value, .. } = item else {
            return Err(refuse("bad-field", format!("{field} lists something that isn't a path")));
        };
        if escapes(value) {
            return Err(stays_inside(field, value));
        }
        let name = value.strip_prefix(field).and_then(|rest| rest.strip_prefix('/')).filter(|n| !n.is_empty() && !n.contains('/'));
        let Some(name) = name else {
            return Err(refuse("bad-field", format!("{field} lists {value:?}; write it as {field}/<name>")));
        };
        if names.iter().any(|n| n == name) {
            return Err(refuse("bad-field", format!("{field} lists {value:?} twice")));
        }
        names.push(name.to_string());
    }
    Ok(names)
}
