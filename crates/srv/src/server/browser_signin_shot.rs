// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The picture a sign-in step leaves in the Vault's history (docs/specs/SPEC_AGENT_SIGN_IN_AUTONOMY_2026_12_12.md §4.4):
//! one masked screenshot of the pane, taken by AgentMux after the step an agent made, kept for the person, and named by
//! its hash in the row's references (`shot:<sha256>`). A capture that cannot be made or checked for secret fields leaves
//! the row without a picture and says why in a `noshot:` reference. The sign-in is never failed by it, and waits for it
//! at most [`SHOT_WAIT`].

use std::time::Duration;

use super::screenshot_redact::audit_shot;
use super::AppState;
use crate::backend::vault;

/// What a row's reference starts with when its step has no picture, followed by why.
pub(crate) const NO_SHOT: &str = "noshot:";

/// The longest a step waits for its picture. A capture usually takes well under this; the host's own limit for one is
/// far longer, and the agent's call and the record of the step wait behind this.
const SHOT_WAIT: Duration = Duration::from_secs(2);

/// The references of a row for a step on `pane`: its picture, or the reason there is none.
pub(crate) async fn refs_for(state: &AppState, pane: &str) -> Vec<String> {
    match tokio::time::timeout(SHOT_WAIT, audit_shot::take(state, pane)).await {
        Ok(Ok(shot)) => shot.refs(),
        Ok(Err(why)) => vec![format!("{NO_SHOT}{why}")],
        Err(_) => vec![format!("{NO_SHOT}no picture of the pane: it took longer than {} seconds", SHOT_WAIT.as_secs())],
    }
}

/// [`vault::record_line`] for a step an agent made on `pane`, with the pane's picture.
pub(crate) async fn record_with_shot(state: &AppState, pane: &str, line: vault::Line<'_>) {
    let refs = refs_for(state, pane).await;
    vault::record_line_with_refs(&state.identity_store, line, &refs);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A host that takes far longer than a step waits to answer a capture.
    async fn slow_host(state: &AppState) {
        let app = axum::Router::new().route(
            "/agentmux/browser/:route",
            axum::routing::post(|| async {
                tokio::time::sleep(Duration::from_secs(60)).await;
                axum::Json(serde_json::json!({ "ok": false, "error": "too late" }))
            }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        *state.host_ipc.lock().await = Some(crate::server::state::HostIpc { port, token: "host-token".into() });
    }

    #[tokio::test]
    async fn a_slow_picture_does_not_hold_the_step_up_and_the_row_says_why_it_has_none() {
        vault::seal::use_test_key();
        let state = crate::server::tests::test_state();
        slow_host(&state).await;
        let line = vault::Line { entry_id: "login-slow-shot", label: "Intranet", actor: "builder", action: vault::signins::SIGNED_IN, target: "https://a.example.com", outcome: "done", reason: "testing the sign-in page" };
        let started = std::time::Instant::now();
        record_with_shot(&state, "pane-1", line).await;
        assert!(started.elapsed() < Duration::from_secs(15), "waited {:?}", started.elapsed());
        let rows = state.identity_store.vault_activity_for_entry("login-slow-shot", &[vault::signins::SIGNED_IN], 0, 10).unwrap();
        assert_eq!(rows.len(), 1);
        assert!(rows[0].refs.contains("noshot:") && rows[0].refs.contains("longer than 2 seconds"), "{}", rows[0].refs);
    }

    #[test]
    fn a_missing_picture_is_a_noshot_reference_with_its_reason() {
        let reference = format!("{NO_SHOT}{}", "no picture of the pane: the host returned no image");
        assert!(reference.starts_with("noshot:no picture"));
        assert_eq!(audit_shot::AuditShot { sha256: "a".repeat(64), file: format!("{}.png", "a".repeat(64)), bytes: 1, at: 1 }.refs(), vec![format!("shot:{}", "a".repeat(64))]);
    }
}
