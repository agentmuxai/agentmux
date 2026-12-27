// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! `POST /api/v1/ui/browser/watch` and `/eval`: an agent looks inside the page of a pane it drives, to find what is wrong with it
//! (docs/specs/SPEC_BROWSER_PANE_SCRIPTS_TO_DEBUG_A_PAGE_2026_12_26.md). `watch` is AgentMux's own reading of what moves; `eval`
//! runs the agent's script in the browser's read-only mode. Neither can change the page, so neither asks. Here: who may look,
//! and the pane's Log. On which page, and how, is the host's (`browser_api::page_gate`, `watch`, `read_script`).

use std::time::Duration;

use axum::extract::State;
use axum::http::StatusCode;
use axum::response::Response;
use axum::Json;
use serde_json::{json, Value};

use agentmux_common::api_types::{UiAutomationAuth, UiBrowserEvalRequest};
use agentmux_common::browser_control_types::UiBrowserWatchRequest;

use crate::backend::obj::Block;
use crate::server::app_api::browser_profiles_list;
use crate::server::browser_actions::{note, Kind, Note};
use crate::server::caller::Caller;
use crate::server::ui_handlers::{banner_for, err_response, get_host_ipc, proxy_to_host_timeout, target_block_id, target_for, verified_block_id};
use crate::server::{browser_identity, AppState};

/// The longest script that is run; the host holds the same limit.
const MAX_SCRIPT: usize = 8_000;
/// How long a watch lasts when nothing is asked, for the host's time below.
const DEFAULT_SECONDS: f64 = 3.0;
/// The host's checks of a large page come before and after the look itself.
const CHECKS: Duration = Duration::from_secs(30);
/// How often a look that is on asks whether the agent may still drive the pane.
const ASK_AGAIN: Duration = Duration::from_millis(200);

pub(crate) async fn handle_ui_browser_watch(
    State(state): State<AppState>,
    caller: Option<axum::Extension<Caller>>,
    Json(req): Json<UiBrowserWatchRequest>,
) -> Response {
    let look = match Look::of(&state, caller.as_deref(), &req.auth, req.pane.as_deref()) {
        Ok(l) => l,
        Err((code, e)) => return err_response(code, e),
    };
    let seconds = req.seconds.unwrap_or(DEFAULT_SECONDS);
    let log = look.note(Kind::Watch).detail(&format!("{seconds} s"));
    if !(1.0..=10.0).contains(&seconds) {
        return log.fail(&state, StatusCode::BAD_REQUEST, "watch lasts 1 to 10 seconds".to_string());
    }
    let body = json!({ "block_id": look.block_id, "seconds": seconds });
    let answer = look.ask_host(&state, "watch", body, Duration::from_secs_f64(seconds) + CHECKS).await;
    log.outcome(&state, answer)
}

pub(crate) async fn handle_ui_browser_eval(
    State(state): State<AppState>,
    caller: Option<axum::Extension<Caller>>,
    Json(req): Json<UiBrowserEvalRequest>,
) -> Response {
    let look = match Look::of(&state, caller.as_deref(), &req.auth, req.pane.as_deref()) {
        Ok(l) => l,
        Err((code, e)) => return err_response(code, e),
    };
    let log = look.note(Kind::Eval).detail(&script_for_log(&req.script));
    if req.script.chars().count() > MAX_SCRIPT {
        return log.fail(&state, StatusCode::BAD_REQUEST, format!("the script is longer than {MAX_SCRIPT} characters"));
    }
    if let Err((code, why)) = look.apart_from_the_person(&state) {
        return log.fail(&state, code, why);
    }
    let body = json!({ "block_id": look.block_id, "script": req.script });
    let answer = look.ask_host(&state, "eval", body, CHECKS).await;
    log.outcome(&state, answer)
}

/// The script as the Log keeps it: on one line, without what looks like a credential.
fn script_for_log(script: &str) -> String {
    agentmux_common::redact::redact_secrets(script).split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Who looks at which pane.
struct Look {
    block_id: String,
    /// The agent's own pane, to ask again whether it may drive `pane`.
    own: String,
    agent: String,
    pane: Option<String>,
}

impl Look {
    fn of(state: &AppState, caller: Option<&Caller>, auth: &UiAutomationAuth, pane: Option<&str>) -> Result<Self, (StatusCode, String)> {
        let block_id = target_block_id(state, caller, auth, pane)?;
        let own = verified_block_id(state, caller, auth).map_err(|e| (StatusCode::UNAUTHORIZED, e))?;
        Ok(Self { block_id, own, agent: auth.agent_id.clone(), pane: pane.map(str::to_string) })
    }

    fn note(&self, kind: Kind) -> Note {
        note(&self.block_id, &self.agent, kind)
    }

    /// Lets a script into a pane that browses as an agent's own profile or Incognito (for a popup window, the pane that opened it
    /// does), and into no other: a page can hold what belongs to the sign-in, and the answer would carry it away.
    fn apart_from_the_person(&self, state: &AppState) -> Result<(), (StatusCode, String)> {
        let meta = match state.mstore.get::<Block>(&banner_for(&self.block_id).0) {
            Ok(Some(block)) => Some(block.meta),
            _ => None,
        };
        if meta.as_ref().is_some_and(|m| m.get("view").and_then(Value::as_str) != Some("browser")) {
            let why = "this isn't a browser pane: pass the pane that Browser open or list gave you";
            return Err((StatusCode::BAD_REQUEST, why.to_string()));
        }
        if !meta.is_some_and(|m| browser_identity::browses_apart_from_the_person(&m, browser_profiles_list())) {
            let why = "eval is available only in a pane of an agent's own profile or an Incognito one, not with the user's sign-ins: use \
                       it in a pane of your own profile (Browser open without profile opens one), or use Browser watch or snapshot here";
            return Err((StatusCode::FORBIDDEN, why.to_string()));
        }
        Ok(())
    }

    /// Ask the host, for as long as the agent may drive the pane: when the person pauses it, stops the agent or takes the pane
    /// over, the call to the host is dropped, which ends the look there, and the agent gets that as its answer.
    async fn ask_host(&self, state: &AppState, route: &str, body: Value, wait: Duration) -> Result<Value, (StatusCode, String)> {
        let host = get_host_ipc(state).await.map_err(|e| (StatusCode::SERVICE_UNAVAILABLE, e))?;
        let answer = tokio::select! {
            answer = proxy_to_host_timeout(state, &host, route, body, Some(wait)) => answer.map_err(|e| (StatusCode::BAD_GATEWAY, e))?,
            ended = self.until_refused(state) => return Err(ended),
        };
        // Also when the answer and the Pause came together.
        self.may_drive(state)?;
        if answer.get("ok").and_then(Value::as_bool) != Some(true) {
            let why = answer.get("error").and_then(Value::as_str).unwrap_or("unknown host error").to_string();
            return Err((StatusCode::BAD_REQUEST, why));
        }
        Ok(answer.get("data").cloned().unwrap_or_default())
    }

    fn may_drive(&self, state: &AppState) -> Result<(), (StatusCode, String)> {
        target_for(state, &self.own, &self.agent, self.pane.as_deref()).map(|_| ())
    }

    async fn until_refused(&self, state: &AppState) -> (StatusCode, String) {
        loop {
            tokio::time::sleep(ASK_AGAIN).await;
            if let Err(e) = self.may_drive(state) {
                return e;
            }
        }
    }
}

#[cfg(test)]
#[path = "browser_look_tests.rs"]
mod tests;
