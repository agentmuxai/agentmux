// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Taking back what AgentMux wrote into an agent's working folder, for an agent that is being removed again (Move
//! in's undo). Only files AgentMux wrote and nobody has changed since go; what a person wrote or added stays.

use std::collections::BTreeSet;
use std::path::Path;

use super::edited_startup_file::{find_edit, Found};
use super::managed_skill_files::{cleanup_stale_managed_skill_files, MANAGED_SKILL_FILES_MANIFEST};
use super::{CLAUDE_MD_MANAGED_MARKER, STARTUP_INSTRUCTIONS_MANAGED_MARKER};
use crate::backend::workdir_fs::Workdir;

/// The startup-instructions files AgentMux writes, with the marker each carries.
const WRITTEN_FILES: [(&str, &str); 5] = [
    ("CLAUDE.md", CLAUDE_MD_MANAGED_MARKER),
    ("AGENTS.md", STARTUP_INSTRUCTIONS_MANAGED_MARKER),
    ("GEMINI.md", STARTUP_INSTRUCTIONS_MANAGED_MARKER),
    ("QWEN.md", STARTUP_INSTRUCTIONS_MANAGED_MARKER),
    (".pi/APPEND_SYSTEM.md", STARTUP_INSTRUCTIONS_MANAGED_MARKER),
];

/// What was removed from a folder, and what was left because it holds a person's changes.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Taken {
    pub removed: Vec<String>,
    pub kept: Vec<String>,
}

pub fn remove_written(base_path: &Path) -> Taken {
    let mut taken = Taken::default();
    let Ok(wd) = Workdir::open(base_path) else { return taken };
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
            taken.kept.push(filename.to_string());
        } else if wd.remove_file(filename).is_ok() {
            taken.removed.push(filename.to_string());
            let _ = wd.remove_file(&format!(".claude/.agentmux-written-{}", filename.replace('/', "-")));
        }
    }
    if wd.resolve(MANAGED_SKILL_FILES_MANIFEST).is_ok() && base_path.join(MANAGED_SKILL_FILES_MANIFEST).is_file() {
        cleanup_stale_managed_skill_files(base_path, &BTreeSet::new());
        if wd.remove_file(MANAGED_SKILL_FILES_MANIFEST).is_ok() {
            taken.removed.push("its skill files".to_string());
        }
    }
    // Folders that are now empty; one with anything in it stays.
    for dir in [".claude/skills", ".claude/commands", ".claude", ".pi"] {
        let _ = wd.remove_dir(dir);
    }
    taken
}

#[cfg(test)]
mod tests {
    use super::super::write_claude_md_respecting_ownership;
    use super::*;

    #[test]
    fn what_agentmux_wrote_goes_and_the_persons_own_files_stay() {
        let dir = tempfile::tempdir().unwrap();
        let at = dir.path();
        std::fs::write(at.join("main.rs"), "fn main() {}").unwrap();
        write_claude_md_respecting_ownership(at, "instructions").unwrap();
        std::fs::create_dir_all(at.join(".claude/skills/tidy")).unwrap();
        std::fs::write(at.join(".claude/skills/tidy/SKILL.md"), "skill").unwrap();
        std::fs::write(at.join(MANAGED_SKILL_FILES_MANIFEST), r#"[".claude/skills/tidy/SKILL.md"]"#).unwrap();

        let taken = remove_written(at);

        assert!(taken.kept.is_empty(), "{taken:?}");
        assert!(!at.join("CLAUDE.md").exists(), "{taken:?}");
        assert!(!at.join(".claude").exists(), "{taken:?}");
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

        let taken = remove_written(at);

        assert_eq!(taken.kept, vec!["CLAUDE.md".to_string()]);
        assert!(at.join("CLAUDE.md").exists());
        assert!(at.join("AGENTS.md").exists());
    }
}
