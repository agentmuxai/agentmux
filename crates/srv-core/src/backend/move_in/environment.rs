// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The ready environment a plan created (§14.1): the tabs opened per approved agent, the seeded "Move in"
//! board and its cards, and what undo has to take back. Kept in `environment.json` beside the plan, written
//! through a temporary file and a rename so a crash leaves no half record.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::plan;
use super::threads::ThreadSource;

/// The ready environment record's format.
pub const ENV_VERSION: u32 = 1;
/// The file in a plan folder.
pub const ENVIRONMENT_JSON: &str = "environment.json";
/// The board Move in seeds.
pub const BOARD_NAME: &str = "Move in";

/// A tab Move in opened for one approved agent, with the stopped pane in it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OpenedTab {
    pub proposed_id: String,
    pub definition_id: String,
    pub agent_name: String,
    pub workspace_id: String,
    pub tab_id: String,
    pub block_id: String,
    pub created_ms: i64,
}

/// One card Move in seeded on the board, with the session thread or Vault item it cites.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SeededTask {
    pub work_id: String,
    pub number: Option<i64>,
    pub title: String,
    /// `thread` or `vault`.
    pub kind: String,
    /// The session line a thread card came from; absent for a Vault card.
    pub source: Option<ThreadSource>,
    /// The approved agent the card is aimed at, if one matches its domain.
    pub proposed_id: Option<String>,
}

/// The "Move in" board and the cards this plan seeded.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SeededBoard {
    pub board_id: String,
    pub slug: String,
    pub name: String,
    pub created_ms: i64,
    pub tasks: Vec<SeededTask>,
}

/// What the ready step arranged for a plan.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Environment {
    pub version: u32,
    pub plan_id: String,
    pub created_ms: i64,
    pub tabs: Vec<OpenedTab>,
    pub board: Option<SeededBoard>,
}

#[derive(Deserialize)]
struct VersionCheck {
    version: u32,
}

pub fn new_environment(plan_id: &str, now_ms: i64) -> Environment {
    Environment { version: ENV_VERSION, plan_id: plan_id.to_string(), created_ms: now_ms, tabs: Vec::new(), board: None }
}

/// Whether a tab for this proposal is already in the record.
pub fn has_tab(env: &Environment, proposed_id: &str) -> bool {
    env.tabs.iter().any(|t| t.proposed_id == proposed_id)
}

/// Add a tab to the record (a second click on the same proposal keeps the first).
pub fn record_tab(env: &mut Environment, tab: OpenedTab) {
    if !has_tab(env, &tab.proposed_id) {
        env.tabs.push(tab);
    }
}

pub fn path_of(data_dir: &Path, plan_id: &str) -> PathBuf {
    plan::plan_dir(data_dir, plan_id).join(ENVIRONMENT_JSON)
}

/// Write the record beside the plan.
pub fn write(data_dir: &Path, env: &Environment) -> std::io::Result<()> {
    let dir = plan::plan_dir(data_dir, &env.plan_id);
    std::fs::create_dir_all(&dir)?;
    let bytes = serde_json::to_vec_pretty(env).map_err(std::io::Error::other)?;
    plan::write_atomic(&dir.join(ENVIRONMENT_JSON), &bytes)
}

/// Read the record, refusing one another version wrote.
pub fn read(data_dir: &Path, plan_id: &str) -> Result<Option<Environment>, String> {
    let path = path_of(data_dir, plan_id);
    let text = match std::fs::read_to_string(&path) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("the ready environment record could not be read: {e}")),
    };
    let version: VersionCheck = serde_json::from_str(&text)
        .map_err(|e| format!("the ready environment record could not be read: {e}"))?;
    if version.version != ENV_VERSION {
        return Err(format!(
            "the ready environment record was written by another version ({}); this build reads {ENV_VERSION}",
            version.version
        ));
    }
    let env: Environment = serde_json::from_str(&text).map_err(|e| format!("the ready environment record could not be read: {e}"))?;
    Ok(Some(env))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::move_in::threads::ThreadSource;

    fn tab(id: &str) -> OpenedTab {
        OpenedTab {
            proposed_id: id.into(),
            definition_id: "def-1".into(),
            agent_name: "Webby".into(),
            workspace_id: "ws-1".into(),
            tab_id: "tab-1".into(),
            block_id: "blk-1".into(),
            created_ms: 1,
        }
    }

    #[test]
    fn an_environment_round_trips_with_its_tab_and_board() {
        let dir = tempfile::tempdir().unwrap();
        let mut env = new_environment("p1", 5);
        record_tab(&mut env, tab("a-1"));
        record_tab(&mut env, tab("a-1"));
        assert_eq!(env.tabs.len(), 1, "a proposal gets one tab");
        env.board = Some(SeededBoard {
            board_id: "b1".into(),
            slug: "move-in".into(),
            name: BOARD_NAME.into(),
            created_ms: 5,
            tasks: vec![SeededTask {
                work_id: "w1".into(),
                number: Some(1),
                title: "TODO: add tests".into(),
                kind: "thread".into(),
                source: Some(ThreadSource { tool: "claude_code".into(), session_id: "s1".into(), line: 4, quote: "TODO: add tests".into() }),
                proposed_id: Some("a-1".into()),
            }],
        });
        write(dir.path(), &env).unwrap();
        assert_eq!(read(dir.path(), "p1").unwrap(), Some(env));
        assert_eq!(read(dir.path(), "p2").unwrap(), None);
    }

    #[test]
    fn another_version_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(plan::plan_dir(dir.path(), "p1")).unwrap();
        std::fs::write(path_of(dir.path(), "p1"), r#"{"version": 99}"#).unwrap();
        assert!(read(dir.path(), "p1").unwrap_err().contains("another version"));
    }
}
