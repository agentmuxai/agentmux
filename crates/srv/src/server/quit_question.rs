// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What the launcher asks before the tray's Quit, and the host before macOS's Quit: which agents a quit stops,
//! how many files it would lose unsaved edits of, and whether to ask.
//!
//! Quitting stops every agent. A window's close warns first when it stops agents in the middle of
//! a turn (`frontend/app/window/window-close.ts`). The tray's Quit never passes a page, and it is
//! most often used with no window open, when the agents running are the ones nobody is looking at.
//! So the launcher asks here (`GET /agentmux/quit-question`), and puts the question in a dialog
//! of its own (`crates/launcher/src/quit_ask.rs`).

use axum::extract::State;
use axum::response::Json;
use serde_json::{json, Value};

use super::AppState;
use crate::backend::obj::{Client, Window};
use crate::backend::storage::store::Store;

/// The close warning's setting. Its "Don't ask again" turns this question off too.
const CONFIRM_SETTING: &str = "window:confirmcloseworking";

/// What each window records of its Editor files with unsaved edits (`editor-unsaved-publish.ts`): the text lives
/// only in the window's page, so a quit loses it.
const UNSAVED_META: &str = "window:unsavedfiles";

/// The files with unsaved edits in the open windows.
fn unsaved_files(store: &Store) -> u64 {
    let open = store.get_all::<Client>().unwrap_or_default().into_iter().flat_map(|client| client.windowids);
    open.filter_map(|id| store.get::<Window>(&id).ok().flatten())
        .filter_map(|window| window.meta.get(UNSAVED_META).and_then(Value::as_u64))
        .sum()
}

/// The answer, from each running agent's `(name, mid-turn)` and the unsaved files: `ask` (an agent is mid-turn and
/// the warning is on, or a file is unsaved, which is asked about either way), `working` (their names, sorted),
/// `agents` (how many agents the quit stops) and `unsaved`.
pub(crate) fn question(agents: &[(String, bool)], confirm: bool, unsaved: u64) -> Value {
    let mut working: Vec<&str> = agents.iter().filter(|(_, working)| *working).map(|(name, _)| name.as_str()).collect();
    working.sort_unstable();
    let ask = (confirm && !working.is_empty()) || unsaved > 0;
    json!({ "ask": ask, "working": working, "agents": agents.len(), "unsaved": unsaved })
}

pub(super) async fn handle_quit_question(State(state): State<AppState>) -> Json<Value> {
    let agents: Vec<(String, bool)> = crate::backend::blockcontroller::get_all_controllers()
        .keys()
        .filter_map(|block_id| super::service::session_closed::agent_of(&state.mstore, block_id))
        .collect();
    let confirm = state.config_watcher.get_full_config().settings.extra.get(CONFIRM_SETTING) != Some(&Value::Bool(false));
    Json(question(&agents, confirm, unsaved_files(&state.mstore)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn agents(list: &[(&str, bool)]) -> Vec<(String, bool)> {
        list.iter().map(|(name, working)| (name.to_string(), *working)).collect()
    }

    #[test]
    fn it_asks_only_when_an_agent_is_mid_turn_and_names_those() {
        let q = question(&agents(&[("Loap", true), ("Korp", true), ("Camper", false)]), true, 0);
        assert_eq!(q, json!({ "ask": true, "working": ["Korp", "Loap"], "agents": 3, "unsaved": 0 }));
        let idle = question(&agents(&[("Camper", false)]), true, 0);
        assert_eq!(idle, json!({ "ask": false, "working": [], "agents": 1, "unsaved": 0 }));
        assert_eq!(question(&[], true, 0), json!({ "ask": false, "working": [], "agents": 0, "unsaved": 0 }));
    }

    #[test]
    fn it_asks_about_unsaved_files_with_nobody_working_and_the_warning_off() {
        let q = question(&agents(&[("Camper", false)]), false, 2);
        assert_eq!(q, json!({ "ask": true, "working": [], "agents": 1, "unsaved": 2 }));
    }

    #[test]
    fn dont_ask_again_turns_the_question_off_and_still_says_who_is_working() {
        let q = question(&agents(&[("Korp", true)]), false, 0);
        assert_eq!(q, json!({ "ask": false, "working": ["Korp"], "agents": 1, "unsaved": 0 }));
    }
}
