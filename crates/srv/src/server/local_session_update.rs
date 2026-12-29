// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! `POST /auth/update`: what `agentmux update` asks of a running Headless server
//! (docs/specs/SPEC_HEADLESS_UPGRADES_ITSELF_2026_12_03.md sections 5 and 7.2).
//!
//! The request proves the key the way `open` does, so a program that is not this server's own gets nothing. Reading the plan
//! and the progress changes nothing. Starting an upgrade, or cancelling one, is the person's own act only from a process shown to
//! be the person's (the check the browser's confirm uses, `confirm_peer`); so is `rollback`, which goes back to the version
//! folder that was current before the last switch. From an agent's process, or an agent's terminal, it is not: nothing starts, and
//! the request an agent's `App upgrade` files (for a rollback, the request that says it is one) is filed in the agent's name
//! instead. A process that cannot be found or placed, or a request that came through a proxy, starts nothing, and files nothing
//! for lack of an agent to name.

use axum::body::Bytes;
use axum::extract::{ConnectInfo, State};
use axum::http::HeaderMap;
use axum::response::Response;
use serde::{Deserialize, Serialize};
use serde_json::json;

use super::confirm_peer::{classify, is_forwarded, Conn};
use super::local_session::ConfirmHow;
use super::local_session_routes::{channel_gate, proved, refuse, Reason};
use super::AppState;
use crate::backend::upgrade_request::{self, Outcome};

const ROUTE: &str = "/auth/update";
const STATUS_ROUTE: &str = "/auth/update-status";

/// `POST /auth/update-status`: the App update-status answer for the Headless tray helper, over the
/// signed local-proof channel (the same proof the helper uses for `/auth/health`). Reads what srv
/// knows; it never asks GitHub.
pub(super) async fn handle_update_status(headers: HeaderMap, body: Bytes) -> Response {
    let admitted = match channel_gate(&headers, STATUS_ROUTE, &body).await {
        Ok(a) => a,
        Err(r) => return r,
    };
    // The key this is proved with is not the person's alone, and the tray shows no list of what a restart stops.
    let status = crate::backend::update::restart::for_an_agent(crate::backend::update::check::current_status()).await;
    match serde_json::to_value(status) {
        Ok(status) => proved(&admitted, status),
        Err(_) => refuse(STATUS_ROUTE, Reason::Code).await,
    }
}

#[derive(Deserialize)]
struct UpdateBody {
    /// `plan` (asks GitHub), `status` (the plan as it stands), `upgrade`, `rollback` or `cancel`.
    action: String,
    /// `upgrade`: the release asked for; only the latest can be installed.
    #[serde(default)]
    version: Option<String>,
    /// `upgrade`, `rollback`: do not wait for agents to finish their turns.
    #[serde(default)]
    now: bool,
}

/// What an `upgrade` or `cancel` came to.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "result", rename_all = "snake_case")]
pub(crate) enum UpdateAnswer {
    /// The upgrade is under way; `stopping` is what the restart stops.
    Started { version: String, stopping: Vec<String> },
    /// The upgrade was asked for in the name of the agent that ran the command, as a sensitive request.
    Requested { version: String },
    /// The rollback is under way: the server goes back to `version` once agents have finished their turns.
    RollbackStarted { version: String },
    /// The rollback to `version` was asked for in the name of the agent that ran the command, as a sensitive request.
    RollbackRequested { version: String },
    /// The upgrade that was waiting for agents is cancelled.
    Cancelled,
    UpToDate { current: String },
    /// Nothing started, and why.
    Unavailable { message: String },
    /// The caller is not the person's own run, and no request could be filed for it.
    NotPerson { message: String },
}

impl From<Outcome> for UpdateAnswer {
    fn from(outcome: Outcome) -> Self {
        match outcome {
            Outcome::Started { version, stopping } => UpdateAnswer::Started { version, stopping },
            Outcome::UpToDate { current } => UpdateAnswer::UpToDate { current },
            Outcome::Unavailable { message, .. } => UpdateAnswer::Unavailable { message },
            Outcome::Requested { version, .. } => UpdateAnswer::Requested { version },
        }
    }
}

/// Said to a caller that is not the person's own run and has no agent to file for.
const NOT_FOUND_TEXT: &str = concat!(
    "this could not be tied to the person's own terminal on this machine, so nothing was started: the person runs `agentmux update` in ",
    super::confirm_peer::persons_terminal!(),
    ", or presses Upgrade in the page",
    super::confirm_peer::on_this_mac!()
);

/// Added on Linux and macOS for an upgrade by a run that nothing shows to be the person's, as a scheduled job's is.
const SCHEDULED_TEXT: &str = "A scheduled job cannot start an upgrade, and need not: with automatic updates on (update:auto, update:autodownload and update:autoapply, all on by default) a server installed with the install command installs a new release by itself";

pub(super) async fn handle_update(State(state): State<AppState>, conn: Option<ConnectInfo<Conn>>, headers: HeaderMap, body: Bytes) -> Response {
    let admitted = match channel_gate(&headers, ROUTE, &body).await {
        Ok(a) => a,
        Err(r) => return r,
    };
    let Ok(req) = serde_json::from_slice::<UpdateBody>(&body) else { return refuse(ROUTE, Reason::Code).await };
    let answer = match req.action.as_str() {
        "plan" | "status" => {
            let mut plan = crate::backend::update::plan::plan(req.action == "plan").await;
            // A person's own command lines are told to the person's own run alone.
            if !plan.stopping.is_empty() && !how_sent(&state, conn, &headers).await.is_taken() {
                plan.stopping = crate::backend::update::restart::stopping_of_agents_now().await;
            }
            return proved(&admitted, json!({ "plan": plan }));
        }
        "upgrade" | "rollback" | "cancel" => {
            let how = how_sent(&state, conn, &headers).await;
            match req.action.as_str() {
                "cancel" => cancel(&how),
                "rollback" => rollback(&state, &how, req.now).await,
                _ => upgrade(&state, &how, req.version.as_deref(), req.now).await,
            }
        }
        _ => return refuse(ROUTE, Reason::Code).await,
    };
    proved(&admitted, json!({ "answer": answer }))
}

/// Who sent the request: the person's own run, an agent, or nobody who can be told.
async fn how_sent(state: &AppState, conn: Option<ConnectInfo<Conn>>, headers: &HeaderMap) -> ConfirmHow {
    match conn {
        Some(ConnectInfo(conn)) => classify(state, conn, is_forwarded(headers)).await,
        None => ConfirmHow::Unknown,
    }
}

fn cancel(how: &ConfirmHow) -> UpdateAnswer {
    if !how.is_taken() {
        tracing::warn!(how = %how.label(), "update: a cancel that is not the person's own run was not taken");
        let message = match how {
            ConfirmHow::SshFromHere => super::confirm_peer::SSH_FROM_HERE_TEXT,
            _ => "only the person's own run can cancel an upgrade",
        };
        return UpdateAnswer::NotPerson { message: message.into() };
    }
    match crate::backend::update::restart::cancel() {
        Ok(_) => UpdateAnswer::Cancelled,
        Err(e) => UpdateAnswer::Unavailable { message: e },
    }
}

async fn upgrade(state: &AppState, how: &ConfirmHow, wanted: Option<&str>, now: bool) -> UpdateAnswer {
    let cached = crate::backend::update::check::current_status();
    // The tray's Restart to update names the staged release it was just shown as ready. That release is
    // already verified and on offer in the cached status, so start it without asking GitHub again: the
    // check can outlast the tray's loopback request limit and a slow or offline network would otherwise
    // clear the tray's updating state while the server goes on to start the upgrade.
    if let Some(status) = cached_ready_status(&cached, wanted) {
        return decide(state, how, &status, wanted, now).await;
    }
    // Ask GitHub first: nothing checks on its own.
    let status = crate::backend::update::check::check_now().await.unwrap_or(cached);
    decide(state, how, &status, wanted, now).await
}

/// The cached status when it already holds `wanted` as a staged, ready release that may be installed.
fn cached_ready_status(
    status: &crate::backend::update::check::AppUpdateStatus,
    wanted: Option<&str>,
) -> Option<crate::backend::update::check::AppUpdateStatus> {
    let wanted = wanted?;
    let version = wanted.trim().trim_start_matches('v');
    let download = status.download.as_ref()?;
    if download.state != "ready" || download.version != version {
        return None;
    }
    upgrade_request::installable(status, Some(version)).ok()?;
    Some(status.clone())
}

/// What the run comes to, given the release status. The same rule decides what may be installed (only the latest release, newer
/// than this one, above the floor) whoever asks; who asks decides whether it starts or is asked for.
pub(crate) async fn decide(state: &AppState, how: &ConfirmHow, status: &crate::backend::update::check::AppUpdateStatus, wanted: Option<&str>, now: bool) -> UpdateAnswer {
    let version = match upgrade_request::installable(status, wanted) {
        Ok(v) => v,
        Err(outcome) => return outcome.into(),
    };
    match how {
        ConfirmHow::Outside(_) => {
            tracing::info!(version = %version, now, how = %how.label(), "update: the person's own run started the upgrade");
            super::app_api::app_update::begin_upgrade(state, version, Vec::new(), now).await.into()
        }
        ConfirmHow::Refused(who) => match who.strip_prefix("agent:") {
            Some(agent) => file_for_agent(state, agent, version).await,
            None => UpdateAnswer::NotPerson { message: NOT_FOUND_TEXT.into() },
        },
        ConfirmHow::SshFromHere => UpdateAnswer::NotPerson { message: super::confirm_peer::SSH_FROM_HERE_TEXT.into() },
        ConfirmHow::Unknown | ConfirmHow::Forwarded => {
            tracing::warn!(how = %how.label(), "update: a run that could not be tied to the person's terminal started nothing");
            let scheduled = cfg!(any(target_os = "linux", target_os = "macos")) && *how == ConfirmHow::Unknown;
            UpdateAnswer::NotPerson { message: if scheduled { format!("{NOT_FOUND_TEXT}. {SCHEDULED_TEXT}") } else { NOT_FOUND_TEXT.into() } }
        }
    }
}

/// `--rollback`: back to the version folder that was current before the last switch. Whoever asks, only what the install can go
/// back to; the person's own run goes at once, an agent's is asked for as its own kind of request, which says it is a rollback.
async fn rollback(state: &AppState, how: &ConfirmHow, now: bool) -> UpdateAnswer {
    let version = match crate::backend::update::rollback::available() {
        Ok(v) => v,
        Err(message) => return UpdateAnswer::Unavailable { message },
    };
    match how {
        ConfirmHow::Outside(_) => {
            tracing::info!(version = %version, now, how = %how.label(), "update: the person's own run started a rollback");
            match crate::backend::update::rollback::start(now) {
                Ok(started) => UpdateAnswer::RollbackStarted { version: started.version },
                Err(message) => UpdateAnswer::Unavailable { message },
            }
        }
        ConfirmHow::Refused(who) => match who.strip_prefix("agent:") {
            Some(agent) => match file_for(state, agent, "rollback", &version, "ran `agentmux update --rollback` in its terminal").await {
                Ok(()) => UpdateAnswer::RollbackRequested { version },
                Err(answer) => answer,
            },
            None => UpdateAnswer::NotPerson { message: NOT_FOUND_TEXT.into() },
        },
        ConfirmHow::SshFromHere => UpdateAnswer::NotPerson { message: super::confirm_peer::SSH_FROM_HERE_TEXT.into() },
        ConfirmHow::Unknown | ConfirmHow::Forwarded => {
            tracing::warn!(how = %how.label(), "update: a rollback that could not be tied to the person's terminal started nothing");
            UpdateAnswer::NotPerson { message: NOT_FOUND_TEXT.into() }
        }
    }
}

/// An agent ran the command in its terminal: it is not the person's act, so the same sensitive request an agent's `App upgrade`
/// files is filed in that agent's name. The person approves it in the page or runs the command in their own terminal.
async fn file_for_agent(state: &AppState, agent: &str, version: String) -> UpdateAnswer {
    match file_for(state, agent, "upgrade", &version, "ran `agentmux update` in its terminal").await {
        Ok(()) => UpdateAnswer::Requested { version },
        Err(answer) => answer,
    }
}

/// File the sensitive request `op` for `version` in the name of `agent`; the answer to give when it could not be filed.
async fn file_for(state: &AppState, agent: &str, op: &str, version: &str, reason: &str) -> Result<(), UpdateAnswer> {
    let Some(uid) = crate::backend::reactive::get_global_handler().get_agent(agent).and_then(|r| r.uid).filter(|u| !u.is_empty()) else {
        return Err(UpdateAnswer::NotPerson { message: NOT_FOUND_TEXT.into() });
    };
    let facts = std::collections::BTreeMap::from([("version".to_string(), version.to_string())]);
    tracing::info!(agent, version, op, "update: run from an agent's tree; asking as a sensitive request");
    match super::sensitive_handlers::file_request(state, &uid, agent, op, &facts, reason).await {
        Ok(_) => Ok(()),
        Err(e) => Err(UpdateAnswer::Unavailable { message: e }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_outcome_that_started_nothing_keeps_its_words() {
        let answer: UpdateAnswer = Outcome::Unavailable { message: "no".into(), url: Some("https://x".into()) }.into();
        assert_eq!(answer, UpdateAnswer::Unavailable { message: "no".into() });
        let answer: UpdateAnswer = Outcome::UpToDate { current: "0.60.54".into() }.into();
        assert_eq!(answer, UpdateAnswer::UpToDate { current: "0.60.54".into() });
    }

    #[test]
    fn a_cancel_from_anything_but_the_persons_own_run_is_not_taken() {
        for how in [ConfirmHow::Unknown, ConfirmHow::Forwarded, ConfirmHow::Refused("agent:lazo".into())] {
            assert!(matches!(cancel(&how), UpdateAnswer::NotPerson { .. }), "{how:?}");
        }
    }

    #[test]
    fn the_answers_are_tagged_for_the_command() {
        let v = serde_json::to_value(UpdateAnswer::Requested { version: "0.60.55".into() }).unwrap();
        assert_eq!(v, json!({ "result": "requested", "version": "0.60.55" }));
    }

    fn staged_status(current: &str, latest: &str, download_state: &str) -> crate::backend::update::check::AppUpdateStatus {
        use crate::backend::update::check::{AppUpdateStatus, DownloadStatus};
        AppUpdateStatus {
            state: if current == latest { "up-to-date".into() } else { "available".into() },
            current: current.into(),
            latest: Some(latest.into()),
            url: None,
            notes: None,
            published_at: None,
            checked_ms: 0,
            install: "headless-user".into(),
            asset: None,
            can_download: true,
            download_blocked: None,
            download: Some(DownloadStatus {
                version: latest.into(),
                state: download_state.into(),
                received: 1,
                total: 1,
                error: None,
                folder: None,
                installer: None,
                waiting_for: 0,
                waiting_on: Vec::new(),
                stopping: Vec::new(),
                not_confirmed_at: None,
                not_confirmed: None,
                ready_at: None,
            }),
            install_first: None,
            behind: Vec::new(),
            upgrade_notice: None,
            rev: 0,
        }
    }

    #[test]
    fn a_staged_ready_release_uses_the_cached_status_without_asking_again() {
        let ready = staged_status("0.60.88", "0.60.89", "ready");
        for wanted in ["0.60.89", "v0.60.89"] {
            let got = cached_ready_status(&ready, Some(wanted)).expect("staged ready release");
            assert_eq!(got.latest.as_deref(), Some("0.60.89"));
            assert_eq!(got.download.as_ref().map(|d| d.state.as_str()), Some("ready"));
        }
        assert!(cached_ready_status(&ready, None).is_none(), "no named release");
        assert!(cached_ready_status(&ready, Some("0.60.90")).is_none(), "another release");
        assert!(cached_ready_status(&staged_status("0.60.88", "0.60.89", "downloading"), Some("0.60.89")).is_none());
        assert!(cached_ready_status(&staged_status("0.60.88", "0.60.89", "waiting"), Some("0.60.89")).is_none());
        assert!(cached_ready_status(&staged_status("0.60.88", "0.60.89", "failed"), Some("0.60.89")).is_none());
        let mut blocked = ready.clone();
        blocked.can_download = false;
        assert!(cached_ready_status(&blocked, Some("0.60.89")).is_none(), "cannot install here");
        let up_to_date = staged_status("0.60.89", "0.60.89", "ready");
        assert!(cached_ready_status(&up_to_date, Some("0.60.89")).is_none(), "not newer");
    }
}
