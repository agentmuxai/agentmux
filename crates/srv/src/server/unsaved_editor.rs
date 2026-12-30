// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! An agent never drops a person's unsaved text: Editor text, or text typed in another pane. It lives only in the page of
//! the window that shows the pane, and each window records which of its panes hold some (`editor-unsaved-publish.ts`). An
//! agent's move of such a pane out of its window, and its close of one, are refused; a window that has not said is taken
//! to hold some. Closing a window tab is run by the page, which refuses it there (`keymodel-dispatch.ts`).

use axum::http::StatusCode;

use super::AppState;
use crate::backend::obj::{Block, Window};

const UNSAVED_PANES_META: &str = "window:unsavedpanes";
/// The views besides the Editor whose panes can hold typed text: where a window has not said, it is taken to.
const TYPING_VIEWS: [&str; 5] = ["atlas", "drone", "kanban", "memory", "swarm"];

/// What the agent asked to do with the pane.
#[derive(Clone, Copy)]
pub(crate) enum Act {
    /// Dock or float it: the window that takes it builds the pane again from what is saved.
    Move,
    Close,
}

/// Why an agent may not `act` on the pane `block_id`, or none.
pub(crate) async fn refusal(state: &AppState, block_id: &str, act: Act) -> Option<(StatusCode, String)> {
    let block = state.mstore.get::<Block>(block_id).ok().flatten()?;
    let view = crate::backend::obj::meta_get_string(&block.meta, "view", "");
    let editor = view == "editor";
    let window = match super::pane_place::window_of(state, block_id).await {
        // No window shows it, so no page holds text for it: closing it loses nothing.
        None if matches!(act, Act::Close) => return None,
        id => id.and_then(|id| state.mstore.get::<Window>(&id).ok().flatten()),
    };
    let text = match window.as_ref().and_then(|w| w.meta.get(UNSAVED_PANES_META)).and_then(|v| v.as_array()) {
        None if editor || (window.is_some() && TYPING_VIEWS.contains(&view.as_str())) => format!("UNSAVED_UNKNOWN: no window has said whether {block_id} holds unsaved text, so it stays. Try again"),
        Some(panes) if panes.iter().any(|p| p.as_str() == Some(block_id)) => {
            let doing = match act {
                Act::Move => "moving",
                Act::Close => "closing",
            };
            format!("UNSAVED: {block_id} holds text that is not saved, and {doing} it would drop that text. Ask the person to save or discard it, then try again")
        }
        _ => return None,
    };
    Some((StatusCode::CONFLICT, text))
}

#[cfg(test)]
#[path = "unsaved_editor_tests.rs"]
mod tests;
