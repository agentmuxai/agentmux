// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A deep link the operating system opened AgentMux with (docs/specs/SPEC_DEEP_LINKS_ONE_FRAMEWORK_2026_11_20.md R18,
//! G4e; build 4). The launcher hands it over: `open_link` from a second launcher when the app was already running, or
//! [`OPEN_LINK_ENV`] in the environment of the first host when the link started the app. The host passes it to srv as
//! itself (`POST /api/v1/host/deeplink_open`), whose guard decides what it may show and which window takes it (the one
//! the person used last), then raises that window.

use std::sync::Arc;

use crate::state::AppState;

/// The environment variable a launcher started by a link hands it to the first host in.
pub(crate) const OPEN_LINK_ENV: &str = "AGENTMUX_OPEN_LINK";

/// Longer than any link the registry makes; srv's parser refuses what isn't a link.
const MAX_LINK: usize = 4096;

/// `raw` as a link to hand over: `agentmux://`, at most [`MAX_LINK`] bytes, no control characters.
pub(crate) fn link_of(raw: &str) -> Option<&str> {
    let raw = raw.trim();
    let scheme = raw.get(..11).is_some_and(|s| s.eq_ignore_ascii_case("agentmux://"));
    (scheme && raw.len() <= MAX_LINK && !raw.chars().any(char::is_control)).then_some(raw)
}

/// How long a link waits for a window that is starting to tell srv who it is.
const WINDOW_START_WAIT: std::time::Duration = std::time::Duration::from_secs(30);

/// `open_link {link}`, from a launcher the operating system started with a link while AgentMux was running. Answers at
/// once (that launcher waits for the answer to exit) and hands the link over in the background. With no window open
/// (the app runs in the tray), it opens one and gives the link to it once it has started.
pub fn open_link(state: &Arc<AppState>, args: &serde_json::Value) -> Result<serde_json::Value, String> {
    let link = args.get("link").and_then(|v| v.as_str()).and_then(link_of).ok_or("open_link takes an agentmux:// link")?.to_string();
    let starting = state.shadow_backend_window_ids.lock().is_empty();
    if starting {
        crate::commands::window::open_new_window(state, &serde_json::Value::Null)?;
    }
    let state = state.clone();
    std::thread::spawn(move || {
        // A window that is starting is named outright: srv's own choice goes by focus, which it may not have yet.
        let window = if starting { started_window(&state) } else { None };
        hand_over(&state, &link, window.as_deref());
    });
    Ok(serde_json::json!(true))
}

/// The link the launcher started this host with, if any: handed over once srv holds this host's registration (its
/// guard checks the host's token), to the first window once it has started. Blocking.
pub(crate) fn hand_over_launch_link(state: &Arc<AppState>) {
    if let Some(link) = std::env::var(OPEN_LINK_ENV).ok().as_deref().and_then(link_of) {
        hand_over(state, link, started_window(state).as_deref());
    }
}

/// srv's id of the first window to start, once it has told srv who it is: "main" when it is there. None after
/// [`WINDOW_START_WAIT`], when srv picks.
fn started_window(state: &AppState) -> Option<String> {
    let until = std::time::Instant::now() + WINDOW_START_WAIT;
    loop {
        {
            let ids = state.shadow_backend_window_ids.lock();
            if let Some(id) = ids.get("main").or_else(|| ids.values().next()) {
                return Some(id.clone());
            }
        }
        if std::time::Instant::now() >= until {
            return None;
        }
        std::thread::sleep(std::time::Duration::from_millis(250));
    }
}

/// Gives srv `link` (in `window` when given) and raises the window it opened in. The link itself is not logged: it can
/// name a private place.
fn hand_over(state: &Arc<AppState>, link: &str, window: Option<&str>) {
    let web_endpoint = state.backend_endpoints.lock().web_endpoint.clone();
    let auth_key = state.auth_key.lock().clone();
    let answer = match crate::client::backend_deeplink_open(&web_endpoint, &auth_key, &state.ipc_token, link, window) {
        Ok(a) => a,
        Err(e) => return tracing::warn!("[deeplink] srv did not take a link from another program: {e}"),
    };
    let outcome = answer.get("outcome").and_then(|v| v.as_str()).unwrap_or("");
    tracing::info!(outcome, "[deeplink] a link from another program");
    if !matches!(outcome, "opened" | "reused") {
        return;
    }
    if let Some(label) = answer.get("window_id").and_then(|v| v.as_str()).and_then(|w| label_of_window(state, w)) {
        crate::ui_tasks::focus::focus_window_blocking(state, &label);
    }
}

/// The host's label of the window srv knows as `window_id`.
fn label_of_window(state: &AppState, window_id: &str) -> Option<String> {
    state.shadow_backend_window_ids.lock().iter().find(|(_, w)| w.as_str() == window_id).map(|(label, _)| label.clone())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_an_agentmux_link_is_handed_over() {
        assert_eq!(link_of("agentmux://settings/recording"), Some("agentmux://settings/recording"));
        assert_eq!(link_of("  AgentMux://help \n"), Some("AgentMux://help"));
        for raw in ["https://example.com", "agentmux:/settings", "agentmux", "", "--background", "agentmux://a\u{7}b"] {
            assert_eq!(link_of(raw), None, "{raw:?}");
        }
    }

    #[test]
    fn a_link_longer_than_any_the_registry_makes_is_not() {
        let long = format!("agentmux://help#{}", "a".repeat(MAX_LINK));
        assert_eq!(link_of(&long), None);
        assert!(link_of(&long[..MAX_LINK]).is_some());
    }
}
