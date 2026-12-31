// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use std::path::Path;

use serde_json::json;

use super::*;
use crate::backend::storage::store::AgentContent;

const MARKER: &str = "<!-- agentmux:managed-startup-instructions -->";

/// The agent's own instructions, which every harness is given whatever its privacy level.
fn set_text(store: &Store, agent: &str, text: &str) {
    let content = AgentContent { agent_id: agent.to_string(), content_type: "soul".to_string(), content: text.to_string(), updated_at: 0 };
    store.agent_content_set(&content).unwrap();
}

/// The one Global Memory entry, marked for no limited provider.
fn set_rule(store: &Store, text: &str) {
    let bundle = json!({ "id": "g-rules", "name": "Rules", "is_global": true, "instructions": text });
    store.bundle_upsert(&serde_json::from_value(bundle).unwrap()).unwrap();
}

/// The files AgentMux keeps in `.claude/` when it replaces or removes one.
fn kept(dir: &Path) -> Vec<String> {
    let files = std::fs::read_dir(dir.join(".claude")).into_iter().flatten().flatten().map(|e| e.path());
    files.filter(|p| p.extension().is_some_and(|x| x == "bak")).map(|p| std::fs::read_to_string(p).unwrap()).collect()
}

fn add_agent(store: &Store, id: &str, provider: &str, runs: &str) {
    let mut def = crate::backend::storage::agents::test_agent_def(id, id, provider, runs, 1, "");
    store.agent_def_insert(&mut def).unwrap();
}

/// One agent `a1` of `provider` with the instructions "text one".
fn store_with(provider: &str, runs: &str) -> Store {
    let store = Store::open_in_memory().unwrap();
    add_agent(&store, "a1", provider, runs);
    set_text(&store, "a1", "text one");
    store
}

/// Starts `agent` in `dir`, as a controller start does.
fn start(store: &Store, agent: &str, runs: &str, dir: &Path) -> Result<bool, String> {
    let meta = [("agentId", json!(agent)), ("agentMode", json!(runs)), ("cmd:cwd", json!(dir.to_string_lossy()))];
    renew(store, store, store, &meta.into_iter().map(|(k, v)| (k.to_string(), v)).collect())
}

fn read(dir: &Path, name: &str) -> String {
    std::fs::read_to_string(dir.join(name)).unwrap_or_default()
}

/// Runs `f` in an empty agent folder, with a data folder of its own.
fn in_folder(f: impl FnOnce(&Path)) {
    let (data, folder) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    mcp_config_file::with_data_home(data.path(), || f(folder.path()));
}

/// Taken from the registry, so a harness added later is covered too.
#[test]
fn every_harness_but_claude_starts_with_the_text_of_today() {
    let mut tried = 0;
    for provider in providers::all_providers().filter(|p| p.id != "claude") {
        let Some(file) = provider.startup_instructions_filename else { continue };
        for runs in ["host", "container"] {
            in_folder(|dir| {
                let store = store_with(provider.id, runs);
                assert_eq!(start(&store, "a1", runs, dir), Ok(true), "{}", provider.id);
                assert!(read(dir, file).contains("text one"), "{}: a missing file is written", provider.id);

                set_text(&store, "a1", "text two");
                assert_eq!(start(&store, "a1", runs, dir), Ok(true), "{}", provider.id);
                let now = read(dir, file);
                assert!(now.contains("text two") && !now.contains("text one"), "{} {runs}: {now}", provider.id);
                tried += 1;
            });
        }
    }
    assert!(tried > 2, "the registry names other harnesses");
}

#[test]
fn a_changed_global_memory_rule_arrives_at_the_next_start() {
    in_folder(|dir| {
        let store = store_with("codex", "host");
        for rule in ["rule one", "rule two"] {
            set_rule(&store, rule);
            start(&store, "a1", "host", dir).unwrap();
        }
        let now = read(dir, "AGENTS.md");
        assert!(now.contains("rule two") && !now.contains("rule one"), "{now}");
    });
}

/// A file from before AgentMux recorded what it wrote: a line a person added can't be told from ours.
#[test]
fn an_old_file_is_kept_beside_the_new_one_once() {
    in_folder(|dir| {
        let store = store_with("opencode", "host");
        let old = format!("{MARKER}\n\n# Memory\nan old rule\n\nUse tabs.\n");
        std::fs::write(dir.join("AGENTS.md"), &old).unwrap();
        for text in ["text two", "text three"] {
            set_text(&store, "a1", text);
            start(&store, "a1", "host", dir).unwrap();
            assert!(read(dir, "AGENTS.md").contains(text));
        }
        assert_eq!(kept(dir), [old], "one copy, of the old file");
    });
}

/// A file stands where the copy's folder goes, so the copy fails.
#[test]
fn an_old_file_that_cannot_be_kept_is_not_replaced() {
    in_folder(|dir| {
        let store = store_with("opencode", "host");
        let old = format!("{MARKER}\n\nan old rule\n\nUse tabs.\n");
        std::fs::write(dir.join("AGENTS.md"), &old).unwrap();
        std::fs::write(dir.join(".claude"), "in the way").unwrap();
        let _ = start(&store, "a1", "host", dir);
        assert_eq!(read(dir, "AGENTS.md"), old);
    });
}

#[test]
fn a_persons_own_file_is_left_byte_for_byte() {
    in_folder(|dir| {
        let store = store_with("codex", "host");
        let theirs = "# My project\r\n\r\nUse tabs.\r\n";
        std::fs::write(dir.join("AGENTS.md"), theirs).unwrap();
        start(&store, "a1", "host", dir).unwrap();
        assert_eq!(read(dir, "AGENTS.md"), theirs);
    });
}

#[test]
fn a_persons_lines_in_our_file_stay_under_the_new_text() {
    in_folder(|dir| {
        let store = store_with("opencode", "host");
        start(&store, "a1", "host", dir).unwrap();
        let ours = read(dir, "AGENTS.md");
        std::fs::write(dir.join("AGENTS.md"), format!("{ours}\n\nUse tabs.\n")).unwrap();
        set_text(&store, "a1", "text two");
        start(&store, "a1", "host", dir).unwrap();
        let now = read(dir, "AGENTS.md");
        assert!(now.contains("text two") && now.ends_with("Use tabs.\n"), "{now}");
    });
}

#[test]
fn a_claude_agent_and_another_in_one_folder_each_keep_their_own_file() {
    in_folder(|dir| {
        let store = store_with("opencode", "host");
        add_agent(&store, "c1", "claude", "host");
        let claude = "<!-- agentmux:managed-claude-md -->\n\nClaude's text\n";
        std::fs::write(dir.join("CLAUDE.md"), claude).unwrap();
        assert_eq!(start(&store, "c1", "host", dir), Ok(false));
        assert!(!dir.join("AGENTS.md").exists(), "a Claude agent's start writes neither");
        assert_eq!(start(&store, "a1", "host", dir), Ok(true));
        assert_eq!(read(dir, "CLAUDE.md"), claude);
        assert!(read(dir, "AGENTS.md").contains("text one"));
    });
}

/// opencode is on a limited provider, and the entry is not marked for it.
#[test]
fn a_limited_agent_gets_no_unmarked_entry_and_its_old_one_goes() {
    in_folder(|dir| {
        let store = store_with("opencode", "host");
        set_rule(&store, "rule two");
        std::fs::write(dir.join("AGENTS.md"), format!("{MARKER}\n\n# Memory\nrule one\n")).unwrap();
        start(&store, "a1", "host", dir).unwrap();
        let now = read(dir, "AGENTS.md");
        assert!(now.contains("text one") && !now.contains("rule one") && !now.contains("rule two"), "{now}");
    });
}

/// Edited, and the copy to compare it with is gone: other agents' files are left then, a limited one's is not.
#[test]
fn a_limited_agents_edited_file_is_saved_and_written_anew() {
    in_folder(|dir| {
        let store = store_with("opencode", "host");
        start(&store, "a1", "host", dir).unwrap();
        let edited = read(dir, "AGENTS.md").replace("text one", "text one, and mine");
        std::fs::write(dir.join("AGENTS.md"), &edited).unwrap();
        std::fs::remove_file(dir.join(".claude/.agentmux-written-AGENTS.md")).unwrap();
        set_text(&store, "a1", "text two");
        start(&store, "a1", "host", dir).unwrap();
        let now = read(dir, "AGENTS.md");
        assert!(now.contains("text two") && !now.contains("text one"), "{now}");
        assert_eq!(kept(dir), [edited]);
    });
}

/// pi reads `CLAUDE.md` beside its own `AGENTS.md`.
#[test]
fn an_earlier_file_of_ours_that_a_limited_harness_reads_is_taken_away() {
    let ours = "<!-- agentmux:managed-claude-md -->\n\nrule one\n";
    for (claude_md, stays) in [(ours, false), ("# My project\n", true)] {
        in_folder(|dir| {
            let store = store_with("pi", "host");
            std::fs::write(dir.join("CLAUDE.md"), claude_md).unwrap();
            start(&store, "a1", "host", dir).unwrap();
            assert_eq!(dir.join("CLAUDE.md").exists(), stays, "{claude_md}");
            assert_eq!(kept(dir).len(), usize::from(!stays));
        });
    }
}

#[test]
fn a_file_of_the_folders_other_agent_is_not_taken_away() {
    in_folder(|dir| {
        let store = store_with("pi", "host");
        add_agent(&store, "c1", "claude", "host");
        let meta = [("agentId", json!("c1")), ("cmd:cwd", json!(dir.to_string_lossy()))];
        let mut pane = Block {
            oid: "5d0e7a21-3b64-4c9f-9a18-6e2f7c1b8d03".to_string(),
            parentoref: String::new(),
            version: 0,
            runtimeopts: None,
            stickers: None,
            meta: meta.into_iter().map(|(k, v)| (k.to_string(), v)).collect(),
            subblockids: None,
        };
        store.insert(&mut pane).unwrap();
        std::fs::write(dir.join("CLAUDE.md"), "<!-- agentmux:managed-claude-md -->\n\nrule one\n").unwrap();
        start(&store, "a1", "host", dir).unwrap();
        assert!(dir.join("CLAUDE.md").exists());
    });
}
