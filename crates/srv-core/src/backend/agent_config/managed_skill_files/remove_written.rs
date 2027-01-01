// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Taking back what AgentMux wrote into an agent's working folder, for an agent that is being removed again (Move
//! in's undo). Only files AgentMux wrote and nobody has changed since go; what a person wrote or added stays.

use std::collections::BTreeSet;
use std::path::Path;

use serde_json::Value;

use super::super::edited_startup_file::{find_edit, Found};
use super::super::{
    read_managed_mcp_server_names, AGENTMUX_MEMORY_FILENAME, CLAUDE_MD_IMPORT_MARKER_COMMENT, CLAUDE_MD_MANAGED_MARKER,
    CLAUDE_MD_OWNERSHIP_MARKER_PATH, MANAGED_MCP_SERVERS_MANIFEST, MCP_JSON_WRITE_LOCK,
    STARTUP_INSTRUCTIONS_MANAGED_MARKER,
};
use super::{cleanup_stale_managed_skill_files, read_managed_skill_file_manifest, MANAGED_SKILL_FILES_MANIFEST};
use crate::backend::claude_project_settings::without_our_hooks;
use crate::backend::git_exclude::show_to_git;
use crate::backend::startup_fit::STARTUP_OVERFLOW_FILENAME;
use crate::backend::workdir_fs::Workdir;

/// The startup-instructions files AgentMux writes, or once wrote, with the marker each carries.
pub(in crate::backend::agent_config) const WRITTEN_FILES: [(&str, &str); 6] = [
    ("CLAUDE.md", CLAUDE_MD_MANAGED_MARKER),
    ("AGENTS.md", STARTUP_INSTRUCTIONS_MANAGED_MARKER),
    ("GEMINI.md", STARTUP_INSTRUCTIONS_MANAGED_MARKER),
    ("QWEN.md", STARTUP_INSTRUCTIONS_MANAGED_MARKER),
    (".pi/APPEND_SYSTEM.md", STARTUP_INSTRUCTIONS_MANAGED_MARKER),
    (STARTUP_OVERFLOW_FILENAME, STARTUP_INSTRUCTIONS_MANAGED_MARKER),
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
            // The person's own file by this name, made later, must show in git.
            show_to_git(base_path, &[filename]);
        }
    }
    take_back_import(&wd, base_path, &mut removed);
    if wd.resolve(MANAGED_SKILL_FILES_MANIFEST).is_ok() && base_path.join(MANAGED_SKILL_FILES_MANIFEST).is_file() {
        let edited = skill_files_changed_since(base_path);
        cleanup_stale_managed_skill_files(base_path, &edited);
        kept.extend(edited);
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
    for dir in [".claude/skills", ".claude/commands", ".claude", ".pi", ".agentmux"] {
        let _ = wd.remove_dir(dir);
    }
    (removed, kept)
}

/// Take back the side file and the line offered to a person's own `CLAUDE.md` to import it. Their text stays as it
/// was. The record of the offer goes only with the line, so a person who had removed the line stays opted out.
fn take_back_import(wd: &Workdir, base_path: &Path, removed: &mut Vec<String>) {
    if wd.resolve(AGENTMUX_MEMORY_FILENAME).is_ok() && wd.remove_file(AGENTMUX_MEMORY_FILENAME).is_ok() {
        removed.push(AGENTMUX_MEMORY_FILENAME.to_string());
        show_to_git(base_path, &[AGENTMUX_MEMORY_FILENAME]);
    }
    if wd.resolve("CLAUDE.md").is_err() {
        return;
    }
    let Ok(content) = std::fs::read_to_string(base_path.join("CLAUDE.md")) else { return };
    let Some(without) = without_import(&content) else { return };
    if wd.write("CLAUDE.md", without.as_bytes(), false).is_ok() {
        removed.push("the import line in CLAUDE.md".to_string());
        let _ = wd.remove_file(CLAUDE_MD_OWNERSHIP_MARKER_PATH);
    }
}

/// `content` without the comment and import line AgentMux added, or `None` when it does not hold them as written
/// (an editor's CRLF line ends aside).
fn without_import(content: &str) -> Option<String> {
    ["\n", "\r\n"].iter().find_map(|end| {
        let lines = format!("{CLAUDE_MD_IMPORT_MARKER_COMMENT}{end}@{AGENTMUX_MEMORY_FILENAME}");
        // The name has to end its line: a longer one, such as `....md.backup`, is a line of the person's own.
        let ends_line = |rest: &str| rest.is_empty() || rest.starts_with('\n') || rest.starts_with("\r\n");
        let (at, _) = content.match_indices(&lines).find(|(at, _)| ends_line(&content[at + lines.len()..]))?;
        let (before, after) = (&content[..at], &content[at + lines.len()..]);
        let after = after.strip_prefix(end).unwrap_or(after);
        // Still at the end, as appended: the blank line added ahead of it goes too.
        let gap = format!("{end}{end}");
        let before = if after.is_empty() { before.strip_suffix(&gap).unwrap_or(before) } else { before };
        Some(format!("{before}{after}"))
    })
}

/// The skill files changed after AgentMux last wrote them: the list of what it wrote is saved after the files.
fn skill_files_changed_since(base_path: &Path) -> BTreeSet<String> {
    let modified = |name: &str| std::fs::metadata(base_path.join(name)).and_then(|m| m.modified()).ok();
    let Some(written) = modified(MANAGED_SKILL_FILES_MANIFEST) else { return BTreeSet::new() };
    read_managed_skill_file_manifest(base_path)
        .into_iter()
        .filter(|name| modified(name).is_some_and(|at| at > written))
        .collect()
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

/// Whether Claude's settings hold only what AgentMux writes: its hooks, and the empty commit and PR attribution.
fn settings_are_only_ours(text: &str) -> Option<bool> {
    let left = without_our_hooks(text)?;
    let Ok(Value::Object(mut left)) = serde_json::from_str(&left) else { return Some(false) };
    if left.get("attribution") == Some(&serde_json::json!({ "commit": "", "pr": "" })) {
        left.remove("attribution");
    }
    Some(left.is_empty())
}

#[cfg(test)]
mod tests {
    use super::super::super::{
        build_mcp_config, build_settings_with_hooks, write_claude_md_respecting_ownership,
        write_mcp_json_respecting_user_servers,
    };
    use super::*;

    #[test]
    fn a_persons_own_claude_md_gets_its_text_back_and_the_side_file_goes() {
        for theirs in ["# My project\nuse pnpm\n", "# My project\r\nuse pnpm"] {
            let dir = tempfile::tempdir().unwrap();
            let at = dir.path();
            std::fs::write(at.join("CLAUDE.md"), theirs).unwrap();
            write_claude_md_respecting_ownership(at, "instructions").unwrap();
            assert!(at.join(AGENTMUX_MEMORY_FILENAME).exists());

            let (removed, _) = remove_written(at);

            assert_eq!(std::fs::read_to_string(at.join("CLAUDE.md")).unwrap(), theirs, "{removed:?}");
            assert!(!at.join(".claude").exists(), "{removed:?}");
        }
    }

    #[test]
    fn a_longer_name_a_person_made_of_the_import_line_is_left_whole() {
        let ours = format!("{CLAUDE_MD_IMPORT_MARKER_COMMENT}\n@{AGENTMUX_MEMORY_FILENAME}");
        for theirs in [format!("mine\n\n{ours}.backup\n"), format!("mine\n\n{ours} and more")] {
            assert_eq!(without_import(&theirs), None, "{theirs}");
        }
        // Their longer line first and ours, as written, after it: only ours goes.
        let both = format!("{ours}.backup\n\n{ours}\n");
        assert_eq!(without_import(&both), Some(format!("{ours}.backup")));
    }

    #[test]
    fn a_removed_file_is_shown_to_git_again() {
        let dir = tempfile::tempdir().unwrap();
        let at = dir.path();
        std::fs::create_dir_all(at.join(".git/info")).unwrap();
        write_claude_md_respecting_ownership(at, "instructions").unwrap();
        let excluded = || std::fs::read_to_string(at.join(".git/info/exclude")).unwrap_or_default();
        let hidden = || excluded().lines().any(|line| line == "/CLAUDE.md");
        assert!(hidden(), "{}", excluded());

        remove_written(at);

        assert!(!hidden(), "{}", excluded());
    }

    #[test]
    fn a_skill_file_changed_since_it_was_written_stays() {
        let dir = tempfile::tempdir().unwrap();
        let at = dir.path();
        std::fs::create_dir_all(at.join(".claude/skills/tidy")).unwrap();
        let skill = at.join(".claude/skills/tidy/SKILL.md");
        std::fs::write(&skill, "skill, and my note").unwrap();
        std::fs::write(at.join(MANAGED_SKILL_FILES_MANIFEST), r#"[".claude/skills/tidy/SKILL.md"]"#).unwrap();
        let later = std::time::SystemTime::now() + std::time::Duration::from_secs(60);
        std::fs::File::options().write(true).open(&skill).unwrap().set_modified(later).unwrap();

        let (_, kept) = remove_written(at);

        assert_eq!(kept, vec![".claude/skills/tidy/SKILL.md".to_string()]);
        assert!(skill.exists());
    }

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
