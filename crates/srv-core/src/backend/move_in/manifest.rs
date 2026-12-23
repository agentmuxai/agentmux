// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The undo manifest (§16): one record beside the plan naming everything Move in created so one click can
//! take back exactly that, and nothing else — the imported session files, the agents and folders, the tabs,
//! the seeded board and its cards, the Vault requests it opened (never the entries the person saved), and
//! the memory passes (reverted through their own undo).

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use super::{environment, ingest, plan, vault_store};

/// The manifest's format version.
pub const MANIFEST_VERSION: u32 = 1;
/// The file in a plan folder.
pub const MANIFEST_JSON: &str = "undo.json";

/// One imported session file in the store, named by its zone and path.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ManifestImport {
    pub tool: String,
    pub session_id: String,
    pub zone: String,
    pub name: String,
}

/// One agent Move in created.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ManifestAgent {
    pub proposed_id: String,
    pub definition_id: String,
    pub name: String,
    pub workspace: String,
    pub workspace_created: bool,
}

/// One tab Move in opened.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ManifestTab {
    pub proposed_id: String,
    pub workspace_id: String,
    pub tab_id: String,
    pub block_id: String,
}

/// The board and cards Move in seeded.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ManifestBoard {
    pub board_id: String,
    pub slug: String,
    pub name: String,
    pub task_ids: Vec<String>,
}

/// Everything Move in made for one plan.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Manifest {
    pub version: u32,
    pub plan_id: String,
    pub updated_ms: i64,
    /// Set once everything in the manifest has been taken back.
    pub undone_ms: Option<i64>,
    pub imported: Vec<ManifestImport>,
    pub agents: Vec<ManifestAgent>,
    pub tabs: Vec<ManifestTab>,
    pub board: Option<ManifestBoard>,
    /// The Vault request ids Move in opened.
    pub vault_requests: Vec<String>,
}

fn path_of(data_dir: &std::path::Path, plan_id: &str) -> PathBuf {
    plan::plan_dir(data_dir, plan_id).join(MANIFEST_JSON)
}

/// Write the manifest beside the plan.
pub fn write(data_dir: &std::path::Path, manifest: &Manifest) -> Result<(), String> {
    let dir = plan::plan_dir(data_dir, &manifest.plan_id);
    std::fs::create_dir_all(&dir).map_err(|e| format!("the undo manifest folder could not be made: {e}"))?;
    let bytes = serde_json::to_vec_pretty(manifest).map_err(|e| format!("the undo manifest could not be written: {e}"))?;
    plan::write_atomic(&dir.join(MANIFEST_JSON), &bytes).map_err(|e| format!("the undo manifest could not be written: {e}"))
}

#[derive(Deserialize)]
struct VersionCheck {
    version: u32,
}

/// Read the manifest, refusing one another version wrote.
pub fn read(data_dir: &std::path::Path, plan_id: &str) -> Result<Option<Manifest>, String> {
    let path = path_of(data_dir, plan_id);
    let text = match std::fs::read_to_string(&path) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("the undo manifest could not be read: {e}")),
    };
    let version: VersionCheck = serde_json::from_str(&text)
        .map_err(|e| format!("the undo manifest could not be read: {e}"))?;
    if version.version != MANIFEST_VERSION {
        return Err(format!(
            "the undo manifest was written by another version ({}); this build reads {MANIFEST_VERSION}",
            version.version
        ));
    }
    let manifest: Manifest = serde_json::from_str(&text).map_err(|e| format!("the undo manifest could not be read: {e}"))?;
    Ok(Some(manifest))
}

/// Build the manifest from the plan's own records, keeping an existing `undone_ms`.
pub fn build(data_dir: &std::path::Path, plan_id: &str, now_ms: i64) -> Manifest {
    let previous = read(data_dir, plan_id).ok().flatten();
    let checkpoint = ingest::read_checkpoint(data_dir, plan_id).unwrap_or_default();
    let imported = checkpoint
        .stored()
        .map(|entry| ManifestImport {
            tool: entry.tool.clone(),
            session_id: if entry.source_session_id.is_empty() { entry.session_id.clone() } else { entry.source_session_id.clone() },
            zone: entry.zone.clone(),
            name: entry.name.clone(),
        })
        .collect();
    let ready = plan::read_ready(data_dir, plan_id).ok().flatten();
    let agents = ready
        .map(|state| {
            state
                .agents
                .into_iter()
                .map(|agent| ManifestAgent {
                    proposed_id: agent.proposed_id,
                    definition_id: agent.definition_id,
                    name: agent.name,
                    workspace: agent.workspace,
                    workspace_created: agent.workspace_created,
                })
                .collect()
        })
        .unwrap_or_default();
    let environment = environment::read(data_dir, plan_id).ok().flatten();
    let (tabs, board) = match &environment {
        Some(env) => (
            env.tabs
                .iter()
                .map(|tab| ManifestTab {
                    proposed_id: tab.proposed_id.clone(),
                    workspace_id: tab.workspace_id.clone(),
                    tab_id: tab.tab_id.clone(),
                    block_id: tab.block_id.clone(),
                })
                .collect(),
            env.board.as_ref().map(|board| ManifestBoard {
                board_id: board.board_id.clone(),
                slug: board.slug.clone(),
                name: board.name.clone(),
                task_ids: board.tasks.iter().map(|task| task.work_id.clone()).collect(),
            }),
        ),
        None => (Vec::new(), None),
    };
    let vault_requests = vault_store::read_requests(data_dir, plan_id)
        .map(|file| file.requests.into_iter().map(|record| record.id).collect())
        .unwrap_or_default();
    Manifest {
        version: MANIFEST_VERSION,
        plan_id: plan_id.to_string(),
        updated_ms: now_ms,
        undone_ms: previous.and_then(|m| m.undone_ms),
        imported,
        agents,
        tabs,
        board,
        vault_requests,
    }
}

/// Rebuild and write the manifest from the plan's records.
pub fn refresh(data_dir: &std::path::Path, plan_id: &str, now_ms: i64) -> Result<Manifest, String> {
    let manifest = build(data_dir, plan_id, now_ms);
    write(data_dir, &manifest)?;
    Ok(manifest)
}

/// Keep everything an earlier manifest named that the plan's current records no longer hold (a retry after a
/// partial undo, or a record lost from disk), without duplicating what was just rebuilt.
pub fn merge_missing(built: &mut Manifest, old: Manifest) {
    if built.board.is_none() {
        built.board = old.board.clone();
    } else if let (Some(board), Some(old_board)) = (built.board.as_mut(), old.board) {
        for id in old_board.task_ids {
            if !board.task_ids.contains(&id) {
                board.task_ids.push(id);
            }
        }
    }
    for item in old.imported {
        if !built.imported.iter().any(|i| i.zone == item.zone && i.name == item.name) {
            built.imported.push(item);
        }
    }
    for item in old.agents {
        if !built.agents.iter().any(|a| a.definition_id == item.definition_id) {
            built.agents.push(item);
        }
    }
    for item in old.tabs {
        if !built.tabs.iter().any(|t| t.tab_id == item.tab_id) {
            built.tabs.push(item);
        }
    }
    for id in old.vault_requests {
        if !built.vault_requests.contains(&id) {
            built.vault_requests.push(id);
        }
    }
}

/// Whether the manifest names anything to undo.
pub fn has_items(manifest: &Manifest) -> bool {
    !manifest.imported.is_empty()
        || !manifest.agents.is_empty()
        || !manifest.tabs.is_empty()
        || manifest.board.is_some()
        || !manifest.vault_requests.is_empty()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::move_in::create::{self, CreatedAgent};

    #[test]
    fn a_manifest_names_the_imported_sessions_agents_tabs_board_and_vault_requests() {
        let dir = tempfile::tempdir().unwrap();
        let data = dir.path();
        // Imported checkpoint entries.
        let book = ingest::CheckpointBook {
            version: 1,
            plan_id: "p1".into(),
            entries: vec![ingest::Entry {
                tool: "claude_code".into(),
                session_id: "s1".into(),
                content_hash: "hash".into(),
                zone: "move-in:claude_code".into(),
                name: "import/s1/hash/transcript.jsonl".into(),
                bytes: 10,
                source_session_id: "s1".into(),
                source_hash: String::new(),
            }],
            replaced: Vec::new(),
        };
        std::fs::create_dir_all(plan::plan_dir(data, "p1")).unwrap();
        std::fs::write(plan::plan_dir(data, "p1").join(ingest::CHECKPOINT), serde_json::to_vec(&book).unwrap()).unwrap();
        // A created agent.
        let mut ready = create::new_ready("p1", 5);
        create::record(
            &mut ready,
            CreatedAgent {
                proposed_id: "a-1".into(),
                domain_id: "d-1".into(),
                domain_name: "Site".into(),
                definition_id: "def-1".into(),
                slug: "webby".into(),
                name: "Webby".into(),
                provider: "claude".into(),
                workspace: "/w/site".into(),
                workspace_created: true,
                instance_stub_id: None,
                sessions: Vec::new(),
                created_ms: 5,
            },
        );
        plan::write_ready(data, &ready).unwrap();
        // A tab and board.
        let mut env = environment::new_environment("p1", 5);
        environment::record_tab(
            &mut env,
            environment::OpenedTab {
                proposed_id: "a-1".into(),
                definition_id: "def-1".into(),
                agent_name: "Webby".into(),
                workspace_id: "ws-1".into(),
                tab_id: "tab-1".into(),
                block_id: "blk-1".into(),
                created_ms: 5,
            },
        );
        environment::write(data, &env).unwrap();
        let manifest = refresh(data, "p1", 10).unwrap();
        assert_eq!(manifest.imported.len(), 1);
        assert_eq!(manifest.imported[0].name, "import/s1/hash/transcript.jsonl");
        assert_eq!(manifest.agents.len(), 1);
        assert_eq!(manifest.agents[0].workspace, "/w/site");
        assert_eq!(manifest.tabs.len(), 1);
        assert_eq!(manifest.tabs[0].tab_id, "tab-1");
        assert!(has_items(&manifest));
        assert_eq!(read(data, "p1").unwrap().unwrap().updated_ms, 10);
    }

    #[test]
    fn a_retry_keeps_the_items_an_earlier_manifest_named_after_a_partial_undo() {
        let dir = tempfile::tempdir().unwrap();
        let old = Manifest {
            version: MANIFEST_VERSION,
            plan_id: "p1".into(),
            updated_ms: 1,
            undone_ms: None,
            imported: vec![ManifestImport {
                tool: "claude_code".into(),
                session_id: "s1".into(),
                zone: "move-in:claude_code".into(),
                name: "import/s1/h/transcript.jsonl".into(),
            }],
            agents: vec![ManifestAgent {
                proposed_id: "a-1".into(),
                definition_id: "def-1".into(),
                name: "Webby".into(),
                workspace: "/w".into(),
                workspace_created: true,
            }],
            tabs: vec![ManifestTab { proposed_id: "a-1".into(), workspace_id: "w".into(), tab_id: "t".into(), block_id: "b".into() }],
            board: Some(ManifestBoard { board_id: "b1".into(), slug: "move-in".into(), name: "Move in".into(), task_ids: vec!["w1".into()] }),
            vault_requests: vec!["move-in:p1:s1".into()],
        };
        write(dir.path(), &old).unwrap();
        let mut built = build(dir.path(), "p1", 2);
        assert!(built.imported.is_empty(), "the checkpoint was cleared by the partial undo");
        merge_missing(&mut built, old);
        assert_eq!(built.imported.len(), 1);
        assert_eq!(built.agents.len(), 1);
        assert_eq!(built.tabs.len(), 1);
        assert_eq!(built.board.unwrap().task_ids, vec!["w1"]);
        assert_eq!(built.vault_requests, vec!["move-in:p1:s1"]);
    }

    #[test]
    fn another_version_is_refused_and_an_empty_plan_has_nothing_to_undo() {
        let dir = tempfile::tempdir().unwrap();
        let data = dir.path();
        assert!(!has_items(&build(data, "p1", 1)));
        std::fs::create_dir_all(plan::plan_dir(data, "p1")).unwrap();
        std::fs::write(path_of(data, "p1"), r#"{"version": 99}"#).unwrap();
        assert!(read(data, "p1").unwrap_err().contains("another version"));
    }
}
