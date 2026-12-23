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

/// The scheme, as srv's parser takes it.
const SCHEME: &str = "agentmux://";

/// `raw` as a link to hand over: `agentmux://`, at most [`MAX_LINK`] bytes, no control characters. A scheme is
/// case-insensitive (RFC 3986), so `AGENTMUX://` is the same link, given to srv in lower case.
pub(crate) fn link_of(raw: &str) -> Option<String> {
    let raw = raw.trim();
    let rest = raw.get(..SCHEME.len()).filter(|s| s.eq_ignore_ascii_case(SCHEME)).map(|_| &raw[SCHEME.len()..])?;
    (raw.len() <= MAX_LINK && !raw.chars().any(char::is_control)).then(|| format!("{SCHEME}{rest}"))
}

/// Moves the link the launcher started this host with out of its environment, before it starts anything, so no
/// process it starts (a pane's shell, an agent) inherits it. Called first thing in `run`.
pub fn stash_launch_link() {
    agentmux_common::secret_env::stash(&[OPEN_LINK_ENV]);
}

/// Registers this host with srv (`host_ipc.Register`), then hands over the deep link the launcher started it with,
/// if any: srv checks a link's sender by the token just registered. Off the UI thread.
pub fn register_with_srv(app_state: &Arc<AppState>, runtime: &tokio::runtime::Runtime, ipc_port: u16) {
    let web_endpoint = app_state.backend_endpoints.lock().web_endpoint.clone();
    let auth_key = app_state.auth_key.lock().clone();
    let host_reg_secret = app_state.host_reg_secret.lock().clone();
    let state = app_state.clone();
    runtime.spawn_blocking(move || {
        let window_key = crate::client::register_ipc_with_backend(&web_endpoint, &auth_key, ipc_port, &state.ipc_token, &host_reg_secret);
        crate::dev_authfile::keep_window_key(&state, window_key);
        hand_over_launch_link(&state);
    });
}

/// How long a link waits for a window that is starting to tell srv who it is.
const WINDOW_START_WAIT: std::time::Duration = std::time::Duration::from_secs(30);

/// `open_link {link}`, from a launcher the operating system started with a link while AgentMux was running. Answers at
/// once (that launcher waits for the answer to exit) and hands the link over in the background. With no window open
/// (the app runs in the tray), it opens one and gives the link to it once it has started.
pub fn open_link(state: &Arc<AppState>, args: &serde_json::Value) -> Result<serde_json::Value, String> {
    let link = args.get("link").and_then(|v| v.as_str()).and_then(link_of).ok_or("open_link takes an agentmux:// link")?;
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
fn hand_over_launch_link(state: &Arc<AppState>) {
    if let Some(link) = agentmux_common::secret_env::take(OPEN_LINK_ENV).as_deref().and_then(link_of) {
        hand_over(state, &link, started_window(state).as_deref());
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
    if outcome == "refused" {
        return say_refused(state, &answer, window);
    }
    if !matches!(outcome, "opened" | "reused") {
        return;
    }
    if let Some(label) = answer.get("window_id").and_then(|v| v.as_str()).and_then(|w| label_of_window(state, w)) {
        crate::ui_tasks::focus::focus_window_blocking(state, &label);
    }
}

/// A refused link opens nothing: the person is brought to AgentMux, and its window says why.
fn say_refused(state: &Arc<AppState>, answer: &serde_json::Value, window: Option<&str>) {
    let label = window.and_then(|w| label_of_window(state, w)).or_else(|| {
        let ids = state.shadow_backend_window_ids.lock();
        ids.contains_key("main").then(|| "main".to_string()).or_else(|| ids.keys().next().cloned())
    });
    let Some(label) = label else { return };
    crate::ui_tasks::focus::focus_window_blocking(state, &label);
    crate::events::emit_event_to_window(state, &label, "deeplink-refused", &refusal_of(answer));
}

/// What the window is told of a refused link: srv's reason and what would work, and nothing of the link.
fn refusal_of(answer: &serde_json::Value) -> serde_json::Value {
    serde_json::json!({ "reason": answer.get("reason"), "remedy": answer.get("remedy") })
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
        assert_eq!(link_of("agentmux://settings/recording").as_deref(), Some("agentmux://settings/recording"));
        assert_eq!(link_of("  AgentMux://help \n").as_deref(), Some("agentmux://help"));
        assert_eq!(link_of("AGENTMUX://Task/12").as_deref(), Some("agentmux://Task/12"), "only the scheme is lowered");
        for raw in ["https://example.com", "agentmux:/settings", "agentmux", "", "--background", "agentmux://a\u{7}b"] {
            assert_eq!(link_of(raw), None, "{raw:?}");
        }
    }

    #[test]
    fn a_window_is_told_why_a_link_was_refused_and_nothing_of_the_link() {
        let answer = serde_json::json!({ "outcome": "refused", "label": "agentmux://task/9", "reason": "No such view.", "remedy": "Update AgentMux." });
        assert_eq!(refusal_of(&answer), serde_json::json!({ "reason": "No such view.", "remedy": "Update AgentMux." }));
    }

    #[test]
    fn a_link_longer_than_any_the_registry_makes_is_not() {
        let long = format!("agentmux://help#{}", "a".repeat(MAX_LINK));
        assert_eq!(link_of(&long), None);
        assert!(link_of(&long[..MAX_LINK]).is_some());
    }
}
