// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What the person chooses for a mirrored window reaches its mirror, or says it could not.

use super::tmux_mirrors::window;
use crate::backend::rpc_types::TmuxWindowReq;

fn req(window: &str, action: &str) -> TmuxWindowReq {
    TmuxWindowReq {
        connection: "local".into(),
        session: "no-such-session".into(),
        window: window.into(),
        action: action.into(),
    }
}

#[test]
fn a_choice_for_a_session_that_is_not_mirrored_is_not_sent() {
    assert!(!window(req("@2", "hide")).unwrap().sent);
    assert!(!window(req("@2", "kill")).unwrap().sent);
}

#[test]
fn a_window_that_is_not_an_id_and_an_action_that_is_not_a_choice_are_refused() {
    assert!(window(req("work", "hide")).unwrap_err().contains("not a tmux window id"));
    assert!(window(req("@2", "close")).unwrap_err().contains("hide or kill"));
}
