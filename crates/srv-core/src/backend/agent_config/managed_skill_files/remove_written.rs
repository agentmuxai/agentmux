// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Taking back what AgentMux wrote into an agent's working folder, for an agent that is being removed again (Move
//! in's undo). Only files AgentMux wrote and nobody has changed since go; what a person wrote or added stays.

use std::collections::BTreeSet;
use std::path::Path;

use serde_json::Value;

use super::super::edited_startup_file::{find_edit, Found};
use super::super::{
    read_managed_mcp_server_names, CLAUDE_MD_MANAGED_MARKER, MANAGED_MCP_SERVERS_MANIFEST, MCP_JSON_WRITE_LOCK,
    STARTUP_INSTRUCTIONS_MANAGED_MARKER,
};
use super::{cleanup_stale_managed_skill_files, MANAGED_SKILL_FILES_MANIFEST};
use crate::backend::claude_project_settings::without_our_hooks;
use crate::backend::workdir_fs::Workdir;

/// The startup-instructions files AgentMux writes, with the marker each carries.
const WRITTEN_FILES: [(&str, &str); 5] = [
    ("CLAUDE.md", CLAUDE_MD_MANAGED_MARKER),
    ("AGENTS.md", STARTUP_INSTRUCTIONS_MANAGED_MARKER),
    ("GEMINI.md", STARTUP_INSTRUCTIONS_MANAGED_MARKER),
    ("QWEN.md", STARTUP_INSTRUCTIONS_MANAGED_MARKER),
    (".pi/APPEND_SYSTEM.md", STARTUP_INSTRUCTIONS_MANAGED_MARKER),
];

/// What was removed from the folder, and what was left because it holds a person's changes, each by name.
pub fn remove_written(base_path: &Path) -> (Vec<String>, Vec<String>) {
    let (mut removed, mut kept) = (Vec::new(), Vec::new());
    let Ok(wd) = Workdir::open(base_path) else { return (removed, kept) };
    for (filename, marker) in WRITTEN_FILES {
        // A link is not ours: it is neither read through nor removed.
        if wd.resolve(filename).is_err() {
            continue;
        }
        let Ok(content) = std::fs::read_to_string(base_path.join(filename)) else { continue };
        if !content.starts_with(marker) {
            continue;
        }
        if !matches!(find_edit(base_path, &wd, marker, filename, &content), Found::Ours) {
            kept.push(filename.to_string());
        } else if wd.remove_file(filename).is_ok() {
            removed.push(filename.to_string());
            let _ = wd.remove_file(&format!(".claude/.agentmux-written-{}", filename.replace('/', "-")));
        }
    }
    if wd.resolve(MANAGED_SKILL_FILES_MANIFEST).is_ok() && base_path.join(MANAGED_SKILL_FILES_MANIFEST).is_file() {
        cleanup_stale_managed_skill_files(base_path, &BTreeSet::new());
        if wd.remove_file(MANAGED_SKILL_FILES_MANIFEST).is_ok() {
            removed.push("its skill files".to_string());
        }
    }
    // The two JSON files carry no marker: each goes only when nothing in it is anyone else's.
    let mcp = |text: &str| mcp_is_only_ours(base_path, text);
    if take_back_json(&wd, base_path, ".mcp.json", mcp, &mut removed, &mut kept) {
        let _ = wd.remove_file(MANAGED_MCP_SERVERS_MANIFEST);
        let _ = wd.remove_file(MCP_JSON_WRITE_LOCK);
    }
    take_back_json(&wd, base_path, ".claude/settings.json", settings_are_only_ours, &mut removed, &mut kept);
    // Folders that are now empty; one with anything in it stays.
    for dir in [".claude/skills", ".claude/commands", ".claude", ".pi"] {
        let _ = wd.remove_dir(dir);
    }
    (removed, kept)
}

/// Remove `filename` when `only_ours` says all of it is AgentMux's, naming it in `kept` when only part of it is.
/// `None` from `only_ours` is a file with nothing of ours in it: not spoken of. True when it was removed.
fn take_back_json(
    wd: &Workdir,
    base_path: &Path,
    filename: &str,
    only_ours: impl Fn(&str) -> Option<bool>,
    removed: &mut Vec<String>,
    kept: &mut Vec<String>,
) -> bool {
    if wd.resolve(filename).is_err() {
        return false;
    }
    let Ok(text) = std::fs::read_to_string(base_path.join(filename)) else { return false };
    match only_ours(&text) {
        Some(true) if wd.remove_file(filename).is_ok() => {
            removed.push(filename.to_string());
            true
        }
        Some(false) => {
            kept.push(filename.to_string());
            false
        }
        _ => false,
    }
}

/// Whether `.mcp.json` holds AgentMux's servers and nothing else, by the record of the ones it wrote.
fn mcp_is_only_ours(base_path: &Path, text: &str) -> Option<bool> {
    let written = read_managed_mcp_server_names(base_path)?;
    let Ok(Value::Object(file)) = serde_json::from_str(text) else { return Some(false) };
    Some(file.iter().all(|(key, value)| {
        key == "mcpServers" && value.as_object().is_some_and(|servers| servers.keys().all(|name| written.contains(name)))
    }))
}

/// Whether Claude's settings hold AgentMux's hooks and nothing else.
fn settings_are_only_ours(text: &str) -> Option<bool> {
    let left = without_our_hooks(text)?;
    Some(serde_json::from_str::<Value>(&left).is_ok_and(|left| left.as_object().is_some_and(|keys| keys.is_empty())))
}

#[cfg(test)]
mod tests {
    use super::super::super::{
        build_mcp_config, build_settings_with_hooks, write_claude_md_respecting_ownership,
        write_mcp_json_respecting_user_servers,
    };
    use super::*;

    fn write_json_files(at: &Path) {
        std::fs::create_dir_all(at.join(".claude")).unwrap();
        std::fs::write(at.join(".claude/settings.json"), build_settings_with_hooks(None, None).unwrap()).unwrap();
        write_mcp_json_respecting_user_servers(at, &build_mcp_config(None, "webby", "").unwrap()).unwrap();
    }

    fn add_to(at: &Path, filename: &str, key: &str, value: Value) {
        let mut file: Value = serde_json::from_str(&std::fs::read_to_string(at.join(filename)).unwrap()).unwrap();
        file[key]["theirs"] = value;
        std::fs::write(at.join(filename), file.to_string()).unwrap();
    }

    #[test]
    fn the_settings_and_mcp_files_go_only_when_nothing_in_them_is_anyone_elses() {
        let dir = tempfile::tempdir().unwrap();
        let at = dir.path();
        write_json_files(at);

        let (removed, kept) = remove_written(at);

        assert!(kept.is_empty(), "{kept:?}");
        assert!(std::fs::read_dir(at).unwrap().next().is_none(), "the folder is left empty: {removed:?}");

        write_json_files(at);
        add_to(at, ".mcp.json", "mcpServers", serde_json::json!({ "command": "pg-mcp" }));
        add_to(at, ".claude/settings.json", "env", serde_json::json!("1"));

        let (_, kept) = remove_written(at);

        assert_eq!(kept, vec![".mcp.json".to_string(), ".claude/settings.json".to_string()]);
        assert!(at.join(".mcp.json").exists() && at.join(".claude/settings.json").exists());
    }

    #[test]
    fn what_agentmux_wrote_goes_and_the_persons_own_files_stay() {
        let dir = tempfile::tempdir().unwrap();
        let at = dir.path();
        std::fs::write(at.join("main.rs"), "fn main() {}").unwrap();
        write_claude_md_respecting_ownership(at, "instructions").unwrap();
        std::fs::create_dir_all(at.join(".claude/skills/tidy")).unwrap();
        std::fs::write(at.join(".claude/skills/tidy/SKILL.md"), "skill").unwrap();
        std::fs::write(at.join(MANAGED_SKILL_FILES_MANIFEST), r#"[".claude/skills/tidy/SKILL.md"]"#).unwrap();

        let (removed, kept) = remove_written(at);

        assert!(kept.is_empty(), "{kept:?}");
        assert!(!at.join("CLAUDE.md").exists(), "{removed:?}");
        assert!(!at.join(".claude").exists(), "{removed:?}");
        assert!(at.join("main.rs").exists());
    }

    #[test]
    fn an_instructions_file_a_person_changed_or_wrote_stays() {
        let dir = tempfile::tempdir().unwrap();
        let at = dir.path();
        write_claude_md_respecting_ownership(at, "instructions").unwrap();
        let written = std::fs::read_to_string(at.join("CLAUDE.md")).unwrap();
        std::fs::write(at.join("CLAUDE.md"), format!("{written}\nalways use pnpm\n")).unwrap();
        std::fs::write(at.join("AGENTS.md"), "my own notes").unwrap();

        let (_, kept) = remove_written(at);

        assert_eq!(kept, vec!["CLAUDE.md".to_string()]);
        assert!(at.join("CLAUDE.md").exists());
        assert!(at.join("AGENTS.md").exists());
    }
}
