// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The loop that answers connected assistants: it lists the connections (AgentMux Cloud is the source of truth for who is
//! connected and with which scopes), makes each active one's board, pulls the tool calls waiting for this computer with the
//! person's own sign-in, runs each through the gate and posts the answer. Cloud wakes it when a call is waiting
//! (`muxbus::assistant_wake`); a timer covers a missed wake, fast while a connection is active and slow while none is.
//! A computer with no connection does one small request every two minutes.

use std::time::{Duration, Instant};

use serde_json::{json, Value};

use super::entry::{parse_list, read_list, Entry};
use super::gate::{ensure_board, run, seed_first_task, Answer};
use crate::server::AppState;

/// The audit entry's action for a call an assistant made.
pub(super) const AUDIT_CALL: &str = "assistant.call";

/// How often the connections are listed again.
const LIST_EVERY: Duration = Duration::from_secs(60);
/// The wait between pulls while a connection is active, and while none is.
const ACTIVE_EVERY: Duration = Duration::from_secs(10);
const IDLE_EVERY: Duration = Duration::from_secs(120);
/// A request to Cloud gives up after this.
const HTTP_TIMEOUT: Duration = Duration::from_secs(15);

/// Start the loop. It does nothing until the person is signed in to AgentMux Cloud.
pub(crate) fn start(state: AppState) {
    let wake = crate::muxbus::assistant_wake::notifier();
    tokio::spawn(async move {
        let mut entries: Vec<Entry> = Vec::new();
        let mut listed_at: Option<Instant> = None;
        loop {
            tick(&state, &mut entries, &mut listed_at).await;
            let wait = if entries.iter().any(Entry::active) { ACTIVE_EVERY } else { IDLE_EVERY };
            tokio::select! {
                _ = tokio::time::sleep(wait) => {}
                // A wake means a call is waiting, so a connection made since the last list may be the one: list again.
                _ = wake.notified() => listed_at = None,
            }
        }
    });
}

/// The name this computer gives Cloud for the calls it takes: letters, digits and a few separators, at most 80.
pub(super) fn instance_name() -> String {
    let label = crate::backend::reactive::registry::local_host_label();
    let clean: String = label.chars().map(|c| if c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | ':' | '-') { c } else { '-' }).take(80).collect();
    if clean.is_empty() { "local".to_string() } else { clean }
}

/// Where the calls waiting for this computer are pulled: the name it answers them under, and which install it is.
fn calls_url(base: &str, instance: &str, install: Option<&str>) -> String {
    let install = install.map(|id| format!("&install={id}")).unwrap_or_default();
    format!("{base}/api/assistant/v1/calls?instance={instance}{install}")
}

async fn tick(state: &AppState, entries: &mut Vec<Entry>, listed_at: &mut Option<Instant>) {
    let Some(scheduler) = crate::broker::get_global() else { return };
    let Some(token) = crate::muxbus::cloud_subscriber::load_valid_token(&state.id_store, &scheduler).await else { return };
    let base = crate::muxbus::gateway::rest_base_url();

    if listed_at.map_or(true, |t| t.elapsed() >= LIST_EVERY) {
        let Some(body) = get_text(state, &format!("{base}/api/assistant/v1/connections"), &token).await else { return };
        *entries = parse_list(&body);
        super::roster::remember(entries);
        *listed_at = Some(Instant::now());
        // One ended in Cloud or from another computer never reaches this computer's revoke: its tasks go back here.
        if let Some(list) = read_list(&body) {
            super::released::give_back_gone(state, &crate::muxbus::pkce::token_sub(&token), &list);
        }
        // A connection another computer answers gets no board here; a board this one already has is left as it is.
        let install = crate::backend::fleet_source::install_id();
        for entry in entries.iter().filter(|e| e.active() && !e.answered_elsewhere(install.as_deref())) {
            match ensure_board(state, entry) {
                Ok(true) => {
                    if let Err(why) = seed_first_task(state, entry) {
                        tracing::warn!(connection = %entry.id, error = %why, "assistant: a new board's first task could not be made");
                    }
                }
                Ok(false) => {}
                Err(why) => tracing::warn!(connection = %entry.id, error = %why, "assistant: a connection's board could not be made"),
            }
        }
    }
    if !entries.iter().any(Entry::active) {
        return;
    }
    answer_waiting(state, &base, &token, entries, listed_at).await;
}

/// Pulls the calls waiting for this computer, runs each through the gate and posts its answer.
pub(super) async fn answer_waiting(state: &AppState, base: &str, token: &str, entries: &[Entry], listed_at: &mut Option<Instant>) {
    let url = calls_url(base, &instance_name(), crate::backend::fleet_source::install_id().as_deref());
    let Some(body) = get_text(state, &url, token).await else { return };
    let Ok(pulled) = serde_json::from_str::<Value>(&body) else { return };
    for call in pulled.get("calls").and_then(Value::as_array).into_iter().flatten() {
        let Some(call_id) = call.get("id").and_then(Value::as_str) else { continue };
        let connection_id = call.pointer("/connection/id").and_then(Value::as_str).unwrap_or("");
        let tool = call.get("tool").and_then(Value::as_str).unwrap_or("");
        let args = call.get("arguments").cloned().unwrap_or(Value::Null);
        let entry = entries.iter().find(|e| e.id == connection_id).cloned().map(|e| e.with_scopes_of(call));
        let answer = match &entry {
            Some(entry) => run(state, entry, tool, &args).await,
            None => {
                // Not in the list this computer holds: list again at the next pull, and answer nothing was done.
                *listed_at = None;
                Answer::refused("this computer does not know this connection (yet); try again")
            }
        };
        audit(state, entry.as_ref(), connection_id, tool, &args, &answer);
        let accepted = post_answer(state, base, token, call_id, &answer).await;
        if let Some(handed) = &answer.handed {
            super::mail::after_post(handed, accepted);
        }
    }
}

/// What the audit keeps of a word the assistant wrote: letters, digits and a few separators, at most 40.
pub(super) fn clip(word: &str) -> String {
    word.chars().filter(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.' | ':')).take(40).collect()
}

fn audit(state: &AppState, entry: Option<&Entry>, connection_id: &str, tool: &str, args: &Value, answer: &Answer) {
    let actor = entry.map(Entry::actor).unwrap_or_else(|| format!("assistant:{}", clip(connection_id)));
    let action = args.get("action").and_then(Value::as_str).unwrap_or("");
    let object = args.get("id").and_then(Value::as_str).unwrap_or("");
    // The call and its outcome, never its content.
    let reason = format!("{actor}: {} {} {}", clip(tool), clip(action), clip(object)).trim().to_string();
    let request_id = uuid::Uuid::new_v4().to_string();
    let error = answer.is_error.then_some("refused");
    state.reactive_handler.log_fleet_action_audit(Some(&actor), &clip(tool), "", AUDIT_CALL, !answer.is_error, error, &request_id, Some(&reason));
}

async fn get_text(state: &AppState, url: &str, token: &str) -> Option<String> {
    let res = state.http_client.get(url).bearer_auth(token).timeout(HTTP_TIMEOUT).send().await.ok()?;
    if !res.status().is_success() {
        tracing::debug!(status = res.status().as_u16(), "assistant: Cloud did not answer a pull");
        return None;
    }
    res.text().await.ok()
}

/// Posts the answer; true when it was accepted.
async fn post_answer(state: &AppState, base: &str, token: &str, call_id: &str, answer: &Answer) -> bool {
    // The answer names the computer that took the call: Cloud accepts it from that one only.
    let url = format!("{base}/api/assistant/v1/calls/{call_id}/result?instance={}", instance_name());
    let mut body = json!({ "content": [{ "type": "text", "text": answer.text }] });
    if answer.is_error {
        body["isError"] = json!(true);
    }
    let sent = state.http_client.post(&url).bearer_auth(token).timeout(HTTP_TIMEOUT).json(&body).send().await;
    let accepted = matches!(&sent, Ok(r) if r.status().is_success());
    if !accepted {
        tracing::warn!("assistant: an answer could not be posted to Cloud");
    }
    accepted
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_connection_is_answered_elsewhere_only_when_its_home_is_another_install() {
        let listed = |home: &str| parse_list(&format!(r#"{{"connections":[{{"id":"conn_x","name":"Claude"{home}}}]}}"#)).remove(0);
        let homed = listed(r#","home":{"install":"abc234","name":"desk"}"#);
        assert!(homed.answered_elsewhere(Some("xyz567")) && homed.answered_elsewhere(None));
        assert!(!homed.answered_elsewhere(Some("abc234")));
        assert!(!listed("").answered_elsewhere(Some("xyz567")), "with no home yet, any computer may answer");
        // No `home` at all is not the same as a `home` that is null.
        assert_eq!(listed("").home, None);
        assert_eq!(listed(r#","home":null"#).home, Some(None));
    }

    #[test]
    fn a_pull_names_this_computer_and_its_install() {
        assert_eq!(calls_url("https://c", "desk", Some("abc234")), "https://c/api/assistant/v1/calls?instance=desk&install=abc234");
        assert_eq!(calls_url("https://c", "desk", None), "https://c/api/assistant/v1/calls?instance=desk");
    }
}
