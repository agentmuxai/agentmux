// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A page's own dialogs (alert, confirm, prompt, "Leave site?") in a browser
//! pane an agent drives (docs/specs/SPEC_BROWSER_PANE_NATIVE_DIALOGS_2026_10_17.md).
//! The host parks each one and asks here (`/api/v1/host/browser_dialog`); this
//! decides by policy (§5), or asks the person in the pane and answers the host
//! later. The agent can never accept a confirm itself: only Auto-approve, for
//! the confirm that follows its own click, or the person.

use std::collections::{HashMap, VecDeque};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use axum::extract::State;
use axum::http::StatusCode;
use axum::response::IntoResponse;
use axum::Json;
use serde_json::{json, Value};

use crate::server::browser_attention::{self, Answer, Kind};
use crate::server::ui_handlers::{banner_for, err_response, from_host, get_host_ipc, proxy_ack, verified_block_id};
use crate::server::AppState;

/// How long after a committing click a confirm still counts as its own (§5.2).
const PAIR_WINDOW: Duration = Duration::from_secs(5);
/// How long the person has to answer. The host gives up a minute later.
const ASK_TIMEOUT: Duration = Duration::from_secs(10 * 60);
/// Dialog outcomes kept per agent until its next `Browser` call reads them.
const LOG_MAX: usize = 20;
/// The page's words kept and shown: no more than this.
const MESSAGE_MAX: usize = 300;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum How {
    /// Made under Auto-approve, without asking.
    Auto,
    /// The person approved it in the banner.
    Approved,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DialogKind {
    Alert,
    Confirm,
    Prompt,
    BeforeUnload,
}

impl DialogKind {
    fn parse(s: &str) -> Option<Self> {
        match s {
            "alert" => Some(Self::Alert),
            "confirm" => Some(Self::Confirm),
            "prompt" => Some(Self::Prompt),
            "beforeunload" => Some(Self::BeforeUnload),
            _ => None,
        }
    }

    fn as_str(self) -> &'static str {
        match self {
            Self::Alert => "alert",
            Self::Confirm => "confirm",
            Self::Prompt => "prompt",
            Self::BeforeUnload => "beforeunload",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Decision {
    Accept(String),
    Cancel(String),
    Ask(String),
}

struct Click {
    at: Instant,
    label: String,
    how: How,
    paired: bool,
}

fn clicks() -> std::sync::MutexGuard<'static, HashMap<String, Click>> {
    static C: OnceLock<Mutex<HashMap<String, Click>>> = OnceLock::new();
    C.get_or_init(Default::default).lock().unwrap_or_else(|p| p.into_inner())
}

/// Remember a committing click about to be made on `target` (a pane or popup
/// window), so the confirm it opens can be matched to it. Called before the
/// click is sent: the page shows its confirm while the click is still running.
pub(crate) fn note_click(target: &str, label: &str, how: How) {
    let mut c = clicks();
    c.retain(|_, k| k.at.elapsed() < PAIR_WINDOW);
    c.insert(target.to_string(), Click { at: Instant::now(), label: label.to_string(), how, paired: false });
}

/// [`note_click`] for a click the person approved in the banner; `ask` is the
/// approval it was shown as.
pub(crate) fn note_approved_click(target: &str, ask: &Value) {
    note_click(target, ask.get("what").and_then(|v| v.as_str()).unwrap_or(""), How::Approved);
}

/// The click a dialog on `target` belongs to: one made there within the
/// window and not matched to a dialog yet. One click, one confirm.
fn pair(target: &str) -> Option<(How, String)> {
    let mut c = clicks();
    let k = c.get_mut(target)?;
    if k.paired || k.at.elapsed() >= PAIR_WINDOW {
        return None;
    }
    k.paired = true;
    Some((k.how, k.label.clone()))
}

/// Words that mean a dialog is about a secret. Such a dialog is never
/// answered for the agent: it only ever turns an accept into a question (§5.3).
fn about_a_secret(message: &str) -> bool {
    let m = message.to_ascii_lowercase();
    let words: Vec<&str> = m.split(|c: char| !c.is_ascii_alphanumeric()).filter(|s| !s.is_empty()).collect();
    let word = |w: &str| words.contains(&w);
    ["password", "passcode", "passphrase", "pin", "otp", "cvv", "cvc", "2fa", "mfa"].iter().any(|w| word(w))
        || ["security code", "verification code", "one-time", "one time code", "secret"].iter().any(|p| m.contains(p))
}

/// Why a page's "Leave site?" never asks: leaving a page is not a question for the person.
const LEFT_ANYWAY: &str = "the page warned about unsaved changes; left anyway";

/// The policy (§5.1). `paired` is the click the dialog follows, if any;
/// `covered` says whether Auto-approve covers the site that showed it.
pub(crate) fn decide(kind: DialogKind, message: &str, paired: Option<(How, &str)>, covered: bool) -> Decision {
    match kind {
        DialogKind::Alert => Decision::Accept("it only informs".to_string()),
        DialogKind::Prompt => Decision::Cancel("it asks for typed text, which isn't answered for an agent".to_string()),
        DialogKind::BeforeUnload => Decision::Accept(LEFT_ANYWAY.to_string()),
        DialogKind::Confirm => match paired {
            None => Decision::Ask("the page asked on its own, not right after a click of yours".to_string()),
            Some((How::Approved, _)) => {
                Decision::Ask("the user approved your click, not the page's question that followed it".to_string())
            }
            Some((How::Auto, _)) if !covered => {
                Decision::Ask("it came from a site auto-approve doesn't cover".to_string())
            }
            Some((How::Auto, _)) if crate::server::browser_bypass::is_payment(message) => {
                Decision::Ask("it is about a payment".to_string())
            }
            Some((How::Auto, _)) if about_a_secret(message) => Decision::Ask("it is about a secret".to_string()),
            Some((How::Auto, label)) => Decision::Accept(format!("auto-approve, right after your click on {label:?}")),
        },
    }
}

fn log() -> std::sync::MutexGuard<'static, HashMap<String, VecDeque<Value>>> {
    static L: OnceLock<Mutex<HashMap<String, VecDeque<Value>>>> = OnceLock::new();
    L.get_or_init(Default::default).lock().unwrap_or_else(|p| p.into_inner())
}

pub(crate) fn record(agent: &str, target: &str, kind: &str, message: &str, decision: &str, reason: &str) {
    tracing::info!(agent_id = %agent, target = %target, kind = %kind, decision = %decision, reason = %reason, "[browser-dialog] page dialog");
    if agent.is_empty() {
        return;
    }
    let mut l = log();
    let q = l.entry(agent.to_string()).or_default();
    if q.len() >= LOG_MAX {
        q.pop_front();
    }
    q.push_back(json!({
        "pane": target, "kind": kind, "message": message, "decision": decision, "reason": reason,
        "at": chrono::Utc::now().timestamp_millis(),
    }));
}

/// Record a dialog the host already answered, and the decision to send back: a page's "Leave site?" it
/// answered Leave (`left`), or a dialog it cancelled as one of a flood.
fn record_host_answered(agent: &str, target: &str, kind: &str, message: &str, left: bool) -> &'static str {
    if left {
        record(agent, target, "beforeunload", "", "left anyway", LEFT_ANYWAY);
        return "accept";
    }
    record(agent, target, kind, message, "cancelled", "the page showed more than 5 dialogs in 10 seconds");
    "cancel"
}

/// One Audit row for a download the host saved into an agent's workspace without a dialog, or refused: the
/// site (the pane's page), the file and its size, as the host worded them in `message`. The agent is
/// `standing` for it: the person's setting allowed it, nothing was asked. Nothing was opened or run.
fn audit_download(state: &AppState, agent: &str, pane: &str, saved: bool, message: &str) {
    if agent.is_empty() {
        return;
    }
    let url = state
        .mstore
        .get::<crate::backend::obj::Block>(pane)
        .ok()
        .flatten()
        .and_then(|b| b.meta.get("url").and_then(Value::as_str).map(str::to_string))
        .unwrap_or_default();
    let site = agentmux_common::allowed_origins::target_origin(&url).unwrap_or_else(|| "a page".to_string());
    let summary = format!("{site} sent a download to the pane {agent} is driving");
    let (answer, error) = if saved {
        (format!("saved {message}; not opened"), None)
    } else {
        (format!("not saved: {message}"), Some(message))
    };
    state.reactive_handler.log_sensitive_op_audit(
        Some(agent),
        agent,
        "browser_download",
        saved,
        error,
        &uuid::Uuid::new_v4().to_string(),
        Some(&summary),
        Some(&summary),
        Some(&answer),
        Some("low"),
        true,
    );
}

/// Dialogs the host said ended (navigation, close) while srv was asking or
/// about to ask about them: their question's outcome isn't the person's
/// answer, and the host has nothing left to answer. Bounded: an id stays
/// only until its question notices, or until it is old.
fn ended() -> std::sync::MutexGuard<'static, VecDeque<String>> {
    static E: OnceLock<Mutex<VecDeque<String>>> = OnceLock::new();
    E.get_or_init(Default::default).lock().unwrap_or_else(|p| p.into_inner())
}

fn mark_ended(id: &str) {
    let mut e = ended();
    if e.len() >= 64 {
        e.pop_front();
    }
    e.push_back(id.to_string());
}

/// Whether dialog `id` ended; forgets it once asked.
fn take_ended(id: &str) -> bool {
    let mut e = ended();
    let Some(i) = e.iter().position(|x| x == id) else { return false };
    e.remove(i);
    true
}

/// The dialogs `agent`'s panes showed since it last asked, oldest first.
pub(crate) fn drain(agent: &str) -> Vec<Value> {
    log().remove(agent).map(Vec::from).unwrap_or_default()
}

fn clip(s: &str) -> String {
    let s = s.trim();
    if s.chars().count() <= MESSAGE_MAX {
        return s.to_string();
    }
    let mut out: String = s.chars().take(MESSAGE_MAX).collect();
    out.push('…');
    out
}

/// Tell the host how a parked dialog was answered.
async fn answer_host(state: &AppState, id: &str, accept: bool) {
    let Ok(host) = get_host_ipc(state).await else { return };
    if proxy_ack(state, &host, "dialog_answer", json!({ "id": id, "accept": accept })).await.is_err() {
        tracing::warn!(id = %id, "[browser-dialog] couldn't answer the host; its own timer will cancel the dialog");
    }
}

/// What the agent reads about a file chooser the page opened: what it asked for, and its title.
fn chooser_message(ask: &str, title: &str) -> String {
    if title.is_empty() {
        format!("the page asked to {ask}")
    } else {
        format!("the page asked to {ask}: {title}")
    }
}

/// Why the chooser was cancelled, and what to do. Only a file the agent puts in an input with `set_files`
/// goes up; a folder has no such door from a pane the agent drives. (A Save As is never cancelled: a download opens it.)
fn chooser_reason(ask: &str) -> String {
    if ask == "choose a file" || ask == "choose several files" {
        "AgentMux doesn't open the system file chooser in a pane you drive. Use Browser set_files with the page's file input to attach files from your workspace".to_string()
    } else {
        format!("AgentMux doesn't open the system file chooser in a pane you drive, and a page can't {ask} from one")
    }
}

/// A page's own file chooser: kept for the agent when its grant has the uploads power, else cancelled
/// by the host, and the agent is told what to do instead. Answers the host's `decision`.
fn chooser_decision(state: &AppState, agent: &str, target: &str, banner_at: &str, ask: &str, title: &str, origin: &str) -> &'static str {
    let said = chooser_message(ask, title);
    if crate::server::browser_chooser::holds(state, target, agent, origin, ask) {
        record(agent, target, "file_chooser", &said, "held", &crate::server::browser_chooser::held_reason());
        return "hold";
    }
    record(agent, target, "file_chooser", &said, "cancelled", &chooser_reason(ask));
    crate::server::browser_chooser::tell_person(state, banner_at, ask);
    "cancel"
}

/// What the agent reads about a refusal the host reports, and what to do about it. `shown` is only a scheme or a host.
fn notice_words(notice: &str, shown: &str) -> (String, &'static str) {
    match notice {
        "external_protocol" => (
            format!("a navigation to a {shown}: address was refused"),
            "AgentMux only loads web pages in a pane, and never hands an address to a program on the computer (mailto:, zoommtg: and the like) or opens a local file by address. If the task needs one, tell the person; don't look for another way in",
        ),
        "certificate_error" => (
            format!("{shown} has a certificate that isn't trusted"),
            "AgentMux doesn't continue past a certificate warning, and nothing the agent can do clicks through it. Tell the person which site and why you need it",
        ),
        // `shown` is the host's own words: `<name> (<size>) to <path>`, or why nothing was saved.
        "download_saved" => (
            format!("saved {shown}"),
            "AgentMux saved it into your workspace's downloads folder without a dialog; it was not opened and nothing was made executable",
        ),
        "download_refused" => (
            format!("a download was not saved: {shown}"),
            "nothing was written to disk; if the file is needed, tell the person",
        ),
        "auth_expired" => (
            format!("the sign-in prompt for {shown} timed out after 5 minutes without an answer"),
            "The person is asked for a username and password in the app; nothing the agent can do answers it. Load the page again to ask again, or tell the person you need it",
        ),
        // A sign-in prompt (HTTP Basic or Digest) the site raised. `shown` is the site and the realm's name, never a value.
        "auth_required" => (
            format!("{shown} asks for a sign-in and the page waits for it, blank until it is answered"),
            "No saved sign-in answered it. If Vault list shows a login for this site and realm, ask for it with Vault share (the entry and a reason) from a tab of your own profile, then load the page again. Otherwise the person can type it into the prompt shown in the pane, or save one in Vault; nothing the agent can do types it. The prompt gives up after 5 minutes. Tell the person which site you need",
        ),
        "auth_waiting_approval" => (
            format!("{shown} asks for a sign-in; this profile has a saved one, and the person is asked to approve using it"),
            "The browser types it itself and you never see it. The page stays blank until the person answers (it gives up after 5 minutes); you are told what happens next. Tell the person if it is urgent",
        ),
        "auth_answered" => (
            format!("{shown}: the saved sign-in was used"),
            "The page loads if the site accepts it. If the site refuses it you are told, and nothing else is tried",
        ),
        "auth_refused" => (
            format!("{shown} refused the saved sign-in (refused by the site)"),
            "The saved password is probably out of date. The Vault marks that sign-in as refused and does not offer it again, so the person is not asked about it again; nothing was deleted and the page shows the site's own 401. Do not load the page again with it: tell the person to save a new password for that sign-in in Vault",
        ),
        "auth_denied" => (
            format!("the person did not approve using the saved sign-in for {shown}"),
            "The page shows the site's own 401. Don't ask again unless the person says to",
        ),
        _ => (format!("the host refused something: {shown}"), "the host refused it"),
    }
}

/// For `auth_required`: why no saved sign-in answered the prompt, when the host said which prompt it was (its origin, realm
/// and whether it is a proxy's). Words only, never a user name or a value; `None` leaves the general text.
fn auth_required_reason(state: &AppState, notice: &str, target: &str, body: &Value) -> Option<String> {
    if notice != "auth_required" {
        return None;
    }
    let origin = body.get("origin").and_then(|v| v.as_str()).filter(|o| !o.is_empty())?;
    let realm = body.get("realm").and_then(|v| v.as_str()).unwrap_or("");
    let proxy = body.get("proxy").and_then(|v| v.as_bool()) == Some(true);
    let why = crate::server::vault_prompt_share::why_not(state, target, origin, realm, proxy)?;
    Some(format!("{why} The person can type it into the prompt shown in the pane, or save one in Vault; nothing the agent can do types it. The prompt gives up after 5 minutes. Tell the person which site you need"))
}

/// What the log says became of a notice: saved or answered are not refusals, and waiting is not either.
fn notice_decision(notice: &str) -> &'static str {
    match notice {
        "download_saved" => "saved",
        "auth_answered" => "answered",
        "auth_waiting_approval" => "waiting",
        _ => "blocked",
    }
}

/// `POST /api/v1/host/browser_dialog` — the host parked a page's dialog in an
/// agent-driven pane and asks what to do (dialogs spec §4.2). Body
/// `{id, target, kind, message, origin}`; answers `accept`, `cancel`, or
/// `parked` (the person is asked; the answer goes to the host's
/// `dialog_answer` later). `{id, target, ended: true}`: the dialog ended on
/// its own (navigation, close), so a question about it comes down. `suppressed`:
/// the host cancelled it as one of a flood, and only reports it. Host only.
pub(crate) async fn handle_host_browser_dialog(
    State(state): State<AppState>,
    headers: axum::http::HeaderMap,
    Json(body): Json<Value>,
) -> impl IntoResponse {
    if !from_host(&state, &headers).await {
        return err_response(StatusCode::FORBIDDEN, "only the AgentMux host can report a page's dialog".to_string());
    }
    let s = |k: &str| body.get(k).and_then(|v| v.as_str()).unwrap_or("").trim().to_string();
    let flag = |k: &str| body.get(k).and_then(|v| v.as_bool()) == Some(true);
    let (id, target) = (s("id"), s("target"));
    let (banner_at, window) = banner_for(&target);
    let agent = crate::server::browser_owner::owner_of(&banner_at).unwrap_or_default();
    let answered = |decision: &str| (StatusCode::OK, Json(json!({ "ok": true, "data": { "decision": decision } }))).into_response();
    let message = clip(&s("message"));
    let kind_str = s("kind");
    if flag("ended") {
        mark_ended(&id);
        browser_attention::cancel_kind_for(&banner_at, Kind::Dialog);
        // The host doesn't keep which kind it was.
        record(&agent, &target, "dialog", &message, "ended", "the page navigated or closed before it was answered");
        return answered("ok");
    }
    if let Some(ask) = body.get("chooser").and_then(|v| v.as_str()) {
        return answered(chooser_decision(&state, &agent, &target, &banner_at, ask, &message, &s("origin")));
    }
    if let Some(notice) = body.get("notice").and_then(|v| v.as_str()) {
        // Something the host refused in the pane (a link to a program, an untrusted certificate): the agent is told.
        let (what, reason) = notice_words(notice, &message);
        let saved = notice == "download_saved";
        // A sign-in prompt nothing could answer: the reason is the actual one (no login for the site, none shared with
        // this profile, several, another realm...), not one sentence for every case.
        let reason = auth_required_reason(&state, notice, &target, &body).unwrap_or_else(|| reason.to_string());
        record(&agent, &target, notice, &what, notice_decision(notice), &reason);
        if notice.starts_with("download_") {
            audit_download(&state, &agent, &banner_at, saved, &message);
            // A download is also an action in the pane's log, with the person's header.
            let how = if saved { crate::server::browser_actions::How::Allowed } else { crate::server::browser_actions::How::Refused(message.clone()) };
            crate::server::browser_actions::note(&banner_at, &agent, crate::server::browser_actions::Kind::Download).detail(&message).how(how).record(&state);
        }
        return answered("cancel");
    }
    if flag("left") || flag("suppressed") {
        return answered(record_host_answered(&agent, &target, &kind_str, &message, flag("left")));
    }
    let Some(kind) = DialogKind::parse(&kind_str) else {
        return answered("cancel");
    };
    let origin = s("origin");
    let paired = pair(&target);
    let covered = crate::server::browser_bypass::active_for(&banner_at, &agent).is_some_and(|g| g.covers(&origin));
    let reason = match decide(kind, &message, paired.as_ref().map(|(h, l)| (*h, l.as_str())), covered) {
        Decision::Accept(why) => {
            record(&agent, &target, kind.as_str(), &message, "accepted", &why);
            return answered("accept");
        }
        Decision::Cancel(why) => {
            record(&agent, &target, kind.as_str(), &message, "cancelled", &why);
            return answered("cancel");
        }
        Decision::Ask(why) => why,
    };
    record(&agent, &target, kind.as_str(), &message, "asking the user", &reason);
    let st = state.clone();
    let site = agentmux_common::allowed_origins::target_origin(&origin).unwrap_or(origin);
    tokio::spawn(async move {
        if take_ended(&id) {
            return;
        }
        let asked = browser_attention::ask(
            &st,
            &banner_at,
            &agent,
            Kind::Dialog,
            json!({
                "what": "answer a question from the page",
                "message": message, "origin": site, "dialogKind": kind.as_str(), "window": window,
            }),
            ASK_TIMEOUT,
        )
        .await;
        // Ended under the question: it was recorded as such, and the host
        // has dropped it.
        if take_ended(&id) {
            return;
        }
        let (accept, decision, why) = match &asked {
            Ok((Answer::Yes | Answer::YesAlways | Answer::YesAsking, _)) => (true, "accepted", "the user answered OK".to_string()),
            Ok((Answer::Cancelled, _)) => (false, "cancelled", "the user answered Cancel, or took the pane over".to_string()),
            Ok((Answer::TimedOut, _)) => (false, "cancelled", "the user didn't answer within 10 minutes".to_string()),
            Err(e) => (false, "cancelled", format!("couldn't ask the user: {e}")),
        };
        answer_host(&st, &id, accept).await;
        record(&agent, &target, kind.as_str(), &message, decision, &why);
        // The pane stays paused until the host has the answer.
        drop(asked);
    });
    answered("parked")
}

/// `POST /api/v1/ui/browser/dialogs` — the page dialogs the calling agent's
/// panes showed since it last asked, and what became of each. Its `Browser`
/// tool reads it after every action, so the agent hears of each one; it works
/// while a pane is paused, which is when it matters.
pub(crate) async fn handle_ui_browser_dialogs(
    State(state): State<AppState>,
    caller: Option<axum::Extension<crate::server::caller::Caller>>,
    Json(req): Json<agentmux_common::api_types::UiBrowserDialogsRequest>,
) -> impl IntoResponse {
    if let Err(e) = verified_block_id(&state, caller.as_deref(), &req.auth) {
        return err_response(StatusCode::UNAUTHORIZED, e);
    }
    (StatusCode::OK, Json(json!({ "ok": true, "data": { "dialogs": drain(&req.auth.agent_id), "zooms": crate::server::browser_zoom::notes(&state, &req.auth.agent_id).await } }))).into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn alerts_are_accepted_and_prompts_cancelled() {
        assert!(matches!(decide(DialogKind::Alert, "Saved", None, false), Decision::Accept(_)));
        assert!(matches!(decide(DialogKind::Prompt, "Name?", Some((How::Auto, "Go")), true), Decision::Cancel(_)));
    }

    #[test]
    fn a_confirm_is_accepted_only_after_an_auto_approved_click_on_a_covered_site() {
        let auto = Some((How::Auto, "Delete"));
        assert!(matches!(decide(DialogKind::Confirm, "Are you sure?", auto, true), Decision::Accept(_)));
        // On its own, after a person-approved click, or off the granted sites: asks.
        assert!(matches!(decide(DialogKind::Confirm, "Are you sure?", None, true), Decision::Ask(_)));
        assert!(matches!(decide(DialogKind::Confirm, "Are you sure?", Some((How::Approved, "Delete")), true), Decision::Ask(_)));
        assert!(matches!(decide(DialogKind::Confirm, "Are you sure?", auto, false), Decision::Ask(_)));
    }

    #[test]
    fn a_leave_site_box_never_asks_whatever_came_before_it() {
        for (paired, covered) in [(None, false), (Some((How::Approved, "Go")), false), (Some((How::Auto, "Go")), true)] {
            for message in ["", "Pay $40 now?", "Your password will be lost"] {
                assert_eq!(
                    decide(DialogKind::BeforeUnload, message, paired, covered),
                    Decision::Accept(LEFT_ANYWAY.to_string())
                );
            }
        }
    }

    #[test]
    fn a_left_page_is_told_to_the_agent_in_one_line() {
        record("agent-leave-test", "pane-leave", "beforeunload", "", "left anyway", LEFT_ANYWAY);
        let got = drain("agent-leave-test");
        assert_eq!(got.len(), 1);
        assert_eq!(got[0]["kind"], "beforeunload");
        assert_eq!(got[0]["decision"], "left anyway");
        assert_eq!(got[0]["reason"], "the page warned about unsaved changes; left anyway");
    }

    #[test]
    fn money_and_secrets_always_ask() {
        let auto = Some((How::Auto, "Confirm"));
        assert!(matches!(decide(DialogKind::Confirm, "Pay $40 now?", auto, true), Decision::Ask(_)));
        assert!(matches!(decide(DialogKind::Confirm, "Send your password to support?", auto, true), Decision::Ask(_)));
        assert!(matches!(decide(DialogKind::Confirm, "Enter the verification code we sent", auto, true), Decision::Ask(_)));
        // "pin" as a word only: "shipping" isn't about a secret.
        assert!(matches!(decide(DialogKind::Confirm, "Delete this shipping address?", auto, true), Decision::Accept(_)));
    }

    #[test]
    fn one_click_pairs_with_one_dialog() {
        note_click("dlg-test-pane-1", "Click \"Delete\"", How::Auto);
        assert_eq!(pair("dlg-test-pane-1"), Some((How::Auto, "Click \"Delete\"".to_string())));
        assert_eq!(pair("dlg-test-pane-1"), None, "a second confirm isn't the click's");
        assert_eq!(pair("dlg-test-pane-2"), None, "another pane's click doesn't count");
    }

    #[test]
    fn a_click_too_long_ago_doesnt_pair() {
        note_click("dlg-test-pane-3", "Delete", How::Auto);
        clicks().get_mut("dlg-test-pane-3").unwrap().at -= PAIR_WINDOW;
        assert_eq!(pair("dlg-test-pane-3"), None);
    }

    #[test]
    fn the_log_is_drained_per_agent_and_bounded() {
        for i in 0..(LOG_MAX + 3) {
            record("dlg-test-agent", "p", "alert", &format!("m{i}"), "accepted", "it only informs");
        }
        record("dlg-test-other", "p", "alert", "x", "accepted", "it only informs");
        let got = drain("dlg-test-agent");
        assert_eq!(got.len(), LOG_MAX);
        assert_eq!(got[0]["message"], "m3", "the oldest go first");
        assert!(drain("dlg-test-agent").is_empty());
        assert_eq!(drain("dlg-test-other").len(), 1);
    }

    #[test]
    fn an_ended_dialog_is_noticed_once() {
        mark_ended("dlg-test-ended-1");
        assert!(take_ended("dlg-test-ended-1"));
        assert!(!take_ended("dlg-test-ended-1"));
        assert!(!take_ended("dlg-test-never"));
    }

    #[tokio::test]
    async fn a_download_is_one_audit_row_with_the_site_the_file_and_its_size() {
        let state = crate::server::tests::test_state();
        let agent = format!("dl-agent-{}", uuid::Uuid::new_v4().simple());
        audit_download(&state, &agent, "no-such-pane", true, "report.pdf (13 bytes) to /w/downloads/report.pdf");
        audit_download(&state, &agent, "no-such-pane", false, "big.iso is 900 MB, over the 500 MB limit");
        audit_download(&state, "", "no-such-pane", true, "ignored (1 byte) to /x");
        let mut mine: Vec<_> = state.reactive_handler.get_audit_log(200).into_iter().filter(|r| r.target_agent == agent).collect();
        mine.sort_by_key(|r| !r.success);
        assert_eq!(mine.len(), 2, "one row per download, none for a pane with no agent");
        let saved = &mine[0];
        assert_eq!(saved.standing, Some(true));
        assert_eq!(saved.level.as_deref(), Some("low"));
        let answer = saved.answer.as_deref().unwrap();
        assert!(answer.contains("report.pdf (13 bytes)") && answer.ends_with("not opened"), "{answer}");
        assert!(saved.prompt.as_deref().unwrap().contains("sent a download"));
        assert!(!mine[1].success && mine[1].answer.as_deref().unwrap().contains("over the 500 MB limit"));
    }

    #[test]
    fn a_saved_or_refused_download_is_told_to_the_agent_in_the_host_s_words() {
        let (what, why) = notice_words("download_saved", "report.pdf (13 bytes) to /w/downloads/report.pdf");
        assert_eq!(what, "saved report.pdf (13 bytes) to /w/downloads/report.pdf");
        assert!(why.contains("without a dialog") && why.contains("not opened"), "{why}");
        let (what, why) = notice_words("download_refused", "report.pdf is 900 MB, over the 500 MB limit");
        assert!(what.contains("not saved") && what.contains("over the 500 MB limit") && why.contains("tell the person"), "{what} / {why}");
    }

    #[test]
    fn a_refused_link_or_certificate_tells_the_agent_what_to_do_instead() {
        let (what, why) = notice_words("external_protocol", "mailto");
        assert!(what.contains("mailto:") && why.contains("tell the person") && !what.contains("program"), "{what} / {why}");
        let (what, why) = notice_words("certificate_error", "expired.example");
        assert!(what.contains("expired.example") && why.contains("certificate warning"), "{what} / {why}");
        let (what, why) = notice_words("auth_expired", "intranet.example:8080");
        assert!(what.contains("intranet.example:8080") && what.contains("5 minutes") && why.contains("Load the page again"), "{what} / {why}");
    }

    #[test]
    fn a_sign_in_prompt_tells_the_agent_which_site_and_what_happened_to_it() {
        let site = "intranet.example:8080 (realm \"staff\")";
        let (what, why) = notice_words("auth_required", site);
        assert!(what.contains(site) && what.contains("blank") && why.contains("Vault") && why.contains("nothing the agent can do"), "{what} / {why}");
        let (what, why) = notice_words("auth_waiting_approval", site);
        assert!(what.contains(site) && what.contains("approve") && why.contains("never see"), "{what} / {why}");
        assert!(notice_words("auth_answered", site).0.contains("saved sign-in was used"));
        let (what, why) = notice_words("auth_refused", site);
        assert!(what.contains("refused") && why.contains("out of date") && why.contains("marks that sign-in as refused") && why.contains("nothing was deleted"), "{what} / {why}");
        assert!(notice_words("auth_denied", site).0.contains("did not approve"));
        assert_eq!(notice_decision("auth_answered"), "answered");
        assert_eq!(notice_decision("auth_waiting_approval"), "waiting");
        assert_eq!(notice_decision("auth_refused"), "blocked");
        assert_eq!(notice_decision("download_saved"), "saved");
    }

    #[test]
    fn a_cancelled_file_chooser_tells_the_agent_what_to_do_instead() {
        assert_eq!(chooser_message("choose a file", ""), "the page asked to choose a file");
        assert_eq!(chooser_message("choose several files", "Upload photos"), "the page asked to choose several files: Upload photos");
        assert!(chooser_reason("choose a file").contains("Browser set_files"));
        assert!(chooser_reason("choose several files").contains("Browser set_files"));
        let folder = chooser_reason("choose a folder");
        assert!(!folder.contains("set_files") && folder.contains("can't choose a folder"), "{folder}");
    }

    #[test]
    fn long_page_text_is_clipped() {
        let long = "x".repeat(MESSAGE_MAX + 50);
        assert_eq!(clip(&long).chars().count(), MESSAGE_MAX + 1);
        assert_eq!(clip("  short  "), "short");
    }
}
