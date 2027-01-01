// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
//! The agents' side of the Kanban (docs/specs/SPEC_WARDEN_KANBAN_2026_10_20.md
//! §6.5, §6.8, §6.12), beside the queue's own routes in `work_queue.rs`:
//!
//!   POST /agentmux/work/:id/update   — a progress note, a checklist, links
//!   POST /agentmux/work/:id/ask      — a question for the operator (blocked)
//!   POST /agentmux/work/:id/submit   — hand it in (review, or done)
//!   POST /agentmux/work/:id/hold     — put a waiting task on hold, or pause
//!                                      one's own (any agent)
//!   POST /agentmux/work/:id/unhold   — take a held task off hold (any agent)
//!
//! And what srv adds to every task an agent touches: its card (number,
//! repository, who asked), its history, the next task waiting for the agent
//! when it finishes one, and leases that a live holder keeps without calling
//! `heartbeat`.

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::Json;
use serde::Deserialize;
use serde_json::{json, Value};

use agentmux_common::time::now_ms;

use crate::backend::kanban::prs::{link_if_from, pr_in_text};
use crate::backend::storage::work_prs::{already_linked, gives_way};
use crate::backend::reactive::types::AgentRegistration;
use crate::backend::storage::store::Store;
use crate::backend::storage::work_done::{Answer, Judged};
use crate::backend::storage::work_board::{requested, BoardTask, CardUpdate, ChecklistItem, NewCard, WorkEvent};
use crate::backend::storage::work_queue::{work_state, ClaimFilter, WorkItem};
use crate::backend::work_facts::live_phrase;

use super::caller::Caller;
use super::AppState;

/// The lease a live holder's claim is kept at (`work_queue::DEFAULT_LEASE_MS`).
const LEASE_MS: i64 = 120_000;
/// The longest note, question or result kept on a card.
const MAX_TEXT: usize = 4_000;
/// The most checklist steps kept.
const MAX_CHECKLIST: usize = 50;

/// A task's id from what an agent or the operator typed: its id, or its
/// number (`12`, `#12`).
pub(super) fn resolve_id(state: &AppState, id: &str) -> String {
    let trimmed = id.trim();
    let looks_numeric = trimmed.trim_start_matches('#').chars().all(|c| c.is_ascii_digit()) && !trimmed.is_empty();
    // `12`, `#12` (the default board's) or `work#12`.
    if looks_numeric || crate::backend::storage::work_boards::parse_ref(trimmed).is_some() {
        if let Ok(Some(t)) = state.work_store.work_board_get(trimmed) {
            return t.item.id;
        }
    }
    trimmed.to_string()
}

/// The tasks a task starts after (§6.15), as given: ids or numbers (`12`,
/// `"#12"`), resolved to ids. The store checks the list when it writes it.
pub(super) fn resolve_after(state: &AppState, given: &[Value]) -> Result<Vec<String>, String> {
    let mut ids: Vec<String> = Vec::new();
    for v in given {
        let raw = match v {
            Value::String(s) => s.clone(),
            Value::Number(n) => n.to_string(),
            _ => return Err(format!("after: {v} is not a task id or number")),
        };
        let id = resolve_id(state, &raw);
        if !ids.contains(&id) {
            ids.push(id);
        }
    }
    Ok(ids)
}

/// Text kept on a card or in the history: sanitized, at most [`MAX_TEXT`]
/// characters.
pub(crate) fn clean(text: &str) -> String {
    let s = crate::backend::reactive::sanitize::sanitize_message(text.trim());
    match s.char_indices().nth(MAX_TEXT) {
        Some((cut, _)) => format!("{}…", &s[..cut]),
        None => s,
    }
}

/// The most characters a task's payload (the brief its holder is handed) holds.
pub(crate) const MAX_PAYLOAD: usize = 100_000;

/// Why a payload is refused when it is longer than [`MAX_PAYLOAD`]: said, never cut, because an agent handed
/// half a brief works from half.
pub(crate) fn payload_too_long(text: &str) -> Option<String> {
    let n = text.trim().chars().count();
    (n > MAX_PAYLOAD).then(|| format!("the payload is {n} characters and a task holds at most {MAX_PAYLOAD}: put the rest in a file and name its full path in the payload"))
}

/// Why a payload can't be filed: it is empty, or longer than [`MAX_PAYLOAD`].
pub(crate) fn payload_problem(text: &str) -> Option<String> {
    if text.trim().is_empty() {
        return Some("payload is required".into());
    }
    payload_too_long(text)
}

/// A payload as stored: sanitized and whole, or the reason it is refused.
pub(crate) fn payload_text(text: &str) -> Result<String, String> {
    match payload_too_long(text) {
        Some(why) => Err(why),
        None => Ok(crate::backend::reactive::sanitize::sanitize_text(text.trim())),
    }
}

/// Why agent text is refused when `clean` would cut it: a note, a question or a result longer than [`MAX_TEXT`]
/// is said so, not kept cut.
pub(crate) fn text_too_long(what: &str, text: &str) -> Option<String> {
    let n = crate::backend::reactive::sanitize::sanitize_text(text.trim()).chars().count();
    (n > MAX_TEXT).then(|| format!("the {what} is {n} characters and a card keeps at most {MAX_TEXT}: shorten it, or put the detail in a file and link it. Nothing was changed."))
}

/// One line of history; a failure to write it is logged, never the caller's.
pub(super) fn record(state: &AppState, work_id: &str, actor: &str, actor_kind: &str, kind: &str, from: &str, to: &str, body: &str) {
    // An agent's own action on a task starts the counts of its message exchanges again (`backend::exchange_limit`).
    if actor_kind == "agent" {
        super::jekt_exchange::task_action(state, actor);
    }
    let ev = WorkEvent {
        id: 0,
        work_id: work_id.to_string(),
        at: now_ms(),
        actor: actor.to_string(),
        actor_kind: actor_kind.to_string(),
        kind: kind.to_string(),
        from_state: from.to_string(),
        to_state: to.to_string(),
        body: clean(body),
    };
    if let Err(e) = state.work_store.work_event_add(&ev) {
        tracing::warn!(target: "workqueue", error = %e, work_id, kind, "history line not written");
    }
}

/// The calling agent's registration, by its token only: who asked for a task
/// must not be something the caller can claim (§6.5).
fn caller_reg(state: &AppState, caller: Option<&Caller>) -> Option<AgentRegistration> {
    let uid = caller?.uid()?;
    state.reactive_handler.list_agents().into_iter().find(|r| r.uid.as_deref() == Some(uid))
}

/// How far a pane's stored prompt may be from the start of the turn and still be what started it. The pane writes the
/// prompt as the message is sent and srv opens the turn right after, so the two differ by a moment; a prompt from an
/// earlier turn is minutes or more away.
const QUOTE_WINDOW_MS: u64 = 15_000;

/// The operator's own words for a card, or nothing when they can't be tied to the task. A task carries a quote only when
/// all of these hold, so a quote is never a guess:
/// - the turn's own first trigger is a message the operator typed (not a broadcast, a jekt, a schedule, or a message that
///   only joined the turn);
/// - the pane stored that message as its last prompt at the start of this turn (`prompt_at_ms`), not an earlier one, since
///   a pane keeps its last prompt that has a goal in it across turns and a nudge ("yes") does not replace it;
/// - no other task was filed by this agent since the turn started (`already_filed`): a second task of a turn is a
///   follow-up or a sweep, not what the message asked.
fn quote_for_turn(turn: &Value, prompt: &str, prompt_at_ms: Option<u64>, already_filed: bool) -> String {
    let own = turn.get("trigger").and_then(|t| t.get("kind")).and_then(Value::as_str) == Some("user");
    let started = turn.get("started_at_ms").and_then(Value::as_u64);
    let tied = matches!((started, prompt_at_ms), (Some(s), Some(p)) if s.abs_diff(p) <= QUOTE_WINDOW_MS);
    if own && tied && !already_filed {
        clean(prompt)
    } else {
        String::new()
    }
}

/// Who asked for what the agent is doing now: the operator, when a message of
/// theirs started or joined the agent's current turn (with their words, when
/// they are tied to this task: [`quote_for_turn`]); another agent, when its
/// message started it; else other. `unknown` when the call carried no token.
fn provenance(state: &AppState, reg: Option<&AgentRegistration>) -> (String, String, String) {
    let Some(reg) = reg else {
        return (String::new(), requested::UNKNOWN.into(), String::new());
    };
    let scope = format!("block:{}", reg.block_id);
    let turn = state
        .broker
        .read_event_history(crate::backend::mps::EVENT_AGENT_TURN, &scope, 1)
        .pop()
        .and_then(|e| e.data);
    let Some(turn) = turn else {
        return (String::new(), requested::OTHER.into(), String::new());
    };
    let kind_of = |t: &Value| t.get("kind").and_then(Value::as_str).unwrap_or("").to_string();
    let mut triggers: Vec<&Value> = turn.get("trigger").into_iter().collect();
    if let Some(abs) = turn.get("absorbed").and_then(Value::as_array) {
        triggers.extend(abs.iter());
    }
    if triggers.iter().any(|t| matches!(kind_of(t).as_str(), "user" | "broadcast")) {
        let meta = state.mstore.get::<crate::backend::obj::Block>(&reg.block_id).ok().flatten().map(|b| b.meta);
        let prompt = meta.as_ref().map(|m| crate::backend::obj::meta_get_string(m, "term:last_prompt", "")).unwrap_or_default();
        let prompt_at = meta.as_ref().and_then(|m| m.get("term:last_prompt_at")).and_then(Value::as_u64);
        let since = turn.get("started_at_ms").and_then(Value::as_u64).unwrap_or(0) as i64;
        // A failed look counts as "filed": no quote is better than a wrong one.
        let already_filed = state.work_store.work_card_filed_since(&reg.agent_id, since).unwrap_or(true);
        return ("operator".into(), requested::OPERATOR.into(), quote_for_turn(&turn, &prompt, prompt_at, already_filed));
    }
    let first = turn.get("trigger");
    if first.map(kind_of).as_deref() == Some("agent") {
        let from = first.and_then(|t| t.get("from")).and_then(Value::as_str).unwrap_or("").to_string();
        return (from, requested::AGENT.into(), String::new());
    }
    (String::new(), requested::OTHER.into(), String::new())
}

/// The repository the agent works in and the branch it is on, from its work
/// facts.
async fn repo_of(state: &AppState, reg: Option<&AgentRegistration>) -> (String, String) {
    let Some(reg) = reg.cloned() else { return Default::default() };
    let store = state.mstore.clone();
    let channel = crate::backend::work_facts::cross_channel::own_channel();
    let facts = tokio::task::spawn_blocking(move || crate::backend::work_facts::collect_local(&store, &[reg], &channel))
        .await
        .unwrap_or_default();
    facts
        .into_iter()
        .next()
        .map(|f| (f.repo_key().unwrap_or_default(), f.branch.unwrap_or_default()))
        .unwrap_or_default()
}

/// What an enqueue adds for the board: who asked, the repository.
pub(super) struct Filing {
    /// The id of the board it is filed on; empty means the default board.
    pub board: String,
    pub repo: Option<String>,
    pub review: Option<bool>,
}

/// The repository stored on a card. A filing that names none stores none: the filer's checkout is the
/// filer's, and in a fork it is the fork, so the task's own pull request would read as another repository's.
pub(super) fn stored_repo(named: Option<&str>) -> String {
    named.map(str::trim).filter(|r| !r.is_empty()).unwrap_or("").to_string()
}

/// The repository a privacy notice warns about. A named one, otherwise the filer's checkout when the
/// filing is local. That checkout is not stored on the card.
pub(super) fn notice_repo(stored: &str, remote: bool, filer_checkout: &str) -> String {
    let stored = stored.trim();
    if remote || !stored.is_empty() { stored.to_string() } else { filer_checkout.to_string() }
}

/// `notice_repo` for a card already built. The filer's checkout is read only when the card stored none.
pub(super) async fn repo_for_notice(state: &AppState, caller: Option<&Caller>, stored: &str, remote: bool) -> String {
    let checkout = if remote || !stored.is_empty() {
        String::new()
    } else {
        repo_of(state, caller_reg(state, caller).as_ref()).await.0
    };
    notice_repo(stored, remote, &checkout)
}

/// The card of a task about to be enqueued: who asked, the repository, the
/// filer. Worked out before the row exists, so nothing awaits between the
/// row and its card (`file_card`).
pub(super) fn prepare_card(state: &AppState, caller: Option<&Caller>, created_by: &str, f: Filing) -> NewCard {
    let reg = caller_reg(state, caller);
    let (requested_by, kind, request_text) = provenance(state, reg.as_ref());
    // Not the branch the filer is on: that is its current work's, not this
    // task's. The task's branch comes from the PR it opens (kanban::on_new_prs).
    // Not the filer's checkout either (`stored_repo`).
    let repo = stored_repo(f.repo.as_deref());
    let filer = reg.as_ref().map(|r| r.agent_id.clone()).unwrap_or_else(|| created_by.to_string());
    NewCard {
        board: f.board,
        repo,
        branch: String::new(),
        // What the operator asked for needs the operator's eyes; a handoff
        // between agents doesn't (D2).
        review_required: f.review.unwrap_or(kind == requested::OPERATOR),
        requested_by,
        requested_by_kind: kind,
        request_text,
        filed_by: filer,
    }
}

/// The card of a task an agent of another machine files: asked by that agent (`slug@machine`), never by
/// the operator, so it is not held for an Accept unless the request says so.
pub(super) fn remote_card(actor: &str, f: Filing) -> NewCard {
    NewCard {
        board: f.board,
        repo: f.repo.map(|r| r.trim().to_string()).unwrap_or_default(),
        branch: String::new(),
        review_required: f.review.unwrap_or(false),
        requested_by: actor.to_string(),
        requested_by_kind: requested::AGENT.to_string(),
        request_text: String::new(),
        filed_by: actor.to_string(),
    }
}

/// Give a just-enqueued task its card and first history line. Returns its
/// number. Synchronous: called right after the enqueue, with nothing awaited
/// between them; a claim or list that got in first made an empty card, which
/// this fills.
pub(super) fn file_card(state: &AppState, item: &WorkItem, card: &NewCard) -> Option<i64> {
    let now = now_ms();
    let filer = card.filed_by.clone();
    let num = match state.work_store.work_card_create(&item.id, card, now) {
        Ok(n) => Some(n),
        Err(e) => {
            tracing::warn!(target: "workqueue", error = %e, "card not created");
            None
        }
    };
    let for_itself = !item.target_agent.is_empty() && item.target_agent == filer;
    let state_now = if item.state == work_state::HELD { work_state::HELD } else { work_state::OPEN };
    record(state, &item.id, &filer, "agent", if for_itself { "filed_for_later" } else { "created" }, "", state_now, "");
    super::task_flow_notes::note(state, &item.id, crate::backend::task_flow::TaskFlowKind::Filed, &filer, &item.target_agent);
    num
}

/// The next task waiting for this agent, as the answer to finishing one
/// carries it (§6.5: it proceeds through its backlog).
pub(super) fn next_for(state: &AppState, agent_id: &str, uid: &str) -> Value {
    let waiting = state.work_store.work_board_waiting_for(agent_id, uid, 50, now_ms()).unwrap_or_default();
    match waiting.first() {
        Some(t) => json!({
            "next": task_brief(t),
            "waiting": waiting.len(),
        }),
        None => json!({ "next": null, "waiting": 0 }),
    }
}

/// The few fields of a task an agent's answer names.
pub(super) fn task_brief(t: &BoardTask) -> Value {
    json!({
        "id": t.item.id,
        "num": t.card.num,
        "ref": t.card.task_ref,
        "board": t.card.board,
        "title": t.item.title,
        "requested_by": t.card.requested_by,
        "requested_by_kind": t.card.requested_by_kind,
        "created_at": t.item.created_at,
    })
}

/// Whether a live holder's lease on `item` is renewed (R5 of
/// docs/specs/SPEC_UNRESPONSIVE_AGENTS_2026_10_23.md). Always, except for a
/// holder that is out of quota or signed out on a task open to anyone or to a
/// group: after 30 minutes of it, and with its reset more than an hour away
/// (or not known), the lease lapses so someone else can take the task. A task
/// aimed at an agent stays with it and shows in Needs you. The rule is
/// `decide` with `Intent::Lease` (`backend/agent_status.rs`), with the numbers.
fn renews_lease(item: &WorkItem, unavailable: Option<&crate::backend::agent_state::Unavailable>, now_ms: i64) -> bool {
    use crate::backend::agent_availability::{of_unavailable, Availability};
    use crate::backend::agent_status::{decide, AgentStatus, Decision, Intent, Pane, Reach, Wanted};
    // Only the holder's availability matters to a lease: the rest of the status is what a live holder is.
    let status = AgentStatus {
        availability: unavailable.map_or(Availability::Unknown, of_unavailable),
        pane: Pane::Shown,
        wanted: Wanted::Running,
        api: Reach::NotTracked,
        controller: true,
    };
    let aimed_at_agent = !item.target_agent.is_empty() || !item.target_agent_uid.is_empty();
    let now_ms = u64::try_from(now_ms).unwrap_or(0);
    decide(&status, Intent::Lease { aimed_at_agent, now_ms }, || false) == Decision::Renew
}

/// Whether a holder still has its claims: its process runs, or its status line says it is waiting and the time it named
/// (`quiet_until`) has not ended. Waiting on long work is not dropping it.
fn holds_on(running: bool, quiet_until: Option<u64>, now_ms: i64) -> bool {
    running || quiet_until.is_some_and(|until| until > u64::try_from(now_ms).unwrap_or(0))
}

/// Keep the leases of claims whose holder is alive, so a long tool call or a
/// model that never calls `heartbeat` doesn't lose its task (§6.8). A holder
/// is alive while it is registered and its process runs or it said it is waiting ([`holds_on`]); one that is out of
/// quota or signed out is alive but may let go of a task nobody in particular
/// owns (`renews_lease`). Run before the reap.
pub(super) fn extend_live_leases(state: &AppState, now: i64) {
    let Ok(claimed) = state.work_store.work_claimed_all() else { return };
    if claimed.is_empty() {
        return;
    }
    let regs = state.reactive_handler.list_agents();
    for item in claimed {
        let holder = regs.iter().find(|r| {
            (!item.claimed_by_uid.is_empty() && r.uid.as_deref() == Some(item.claimed_by_uid.as_str()))
                || (item.claimed_by_uid.is_empty() && r.agent_id == item.claimed_by)
        });
        let alive = holder.is_some_and(|r| {
            let running = crate::backend::blockcontroller::get_block_controller_status(&r.block_id)
                .is_some_and(|s| s.shellprocstatus == crate::backend::blockcontroller::STATUS_RUNNING);
            let pane = state.mstore.get::<crate::backend::obj::Block>(&r.block_id).ok().flatten();
            holds_on(running, pane.and_then(|b| live_phrase::waiting_until(&b.meta)), now)
        });
        if alive {
            let unavailable = holder.and_then(|r| {
                crate::backend::agent_state::unavailable_of_block(&state.mstore, Some(&state.identity_store), &r.block_id, now as u64)
            });
            if renews_lease(&item, unavailable.as_ref(), now) {
                let _ = state.work_store.work_extend_lease(&item.id, item.attempts, now, LEASE_MS);
            }
        }
    }
}

/// How often each srv renews the leases of the holders it runs. Other instances on the computer can share the store;
/// they know nothing of these holders, and whichever of them claims next reaps a lease that has run out.
const RENEW_EVERY: std::time::Duration = std::time::Duration::from_secs(40);
/// How long every claim is kept when srv starts, while its agents are still being resumed one after another.
const START_GRACE_MS: i64 = 10 * 60 * 1000;

/// Keep claims alive on a timer, not only when a claim is about to reap. Called once, when srv starts.
pub(crate) fn keep_leases(state: &AppState) {
    hold_claims_over_a_start(state, now_ms());
    let state = state.clone();
    tokio::spawn(async move {
        let mut every = tokio::time::interval(RENEW_EVERY);
        loop {
            every.tick().await;
            let state = state.clone();
            let _ = tokio::task::spawn_blocking(move || extend_live_leases(&state, now_ms())).await;
        }
    });
}

/// Every claim, also one that ran out while nothing was running: its holder is not back yet.
fn hold_claims_over_a_start(state: &AppState, now: i64) {
    let Ok(claimed) = state.work_store.work_claimed_all() else { return };
    for item in claimed {
        let _ = state.work_store.work_extend_lease(&item.id, item.attempts, now, START_GRACE_MS);
    }
}

/// The claims about to be reaped: record them as expired after the reap.
pub(super) fn expiring(state: &AppState, now: i64) -> Vec<WorkItem> {
    state
        .work_store
        .work_claimed_all()
        .unwrap_or_default()
        .into_iter()
        .filter(|i| i.claim_expires.is_some_and(|e| e <= now))
        .collect()
}

#[derive(Debug, Deserialize)]
pub(super) struct UpdateRequest {
    pub agent_id: String,
    /// The attempt from the caller's claim. `update` without it is any agent leaving a note on a task nobody
    /// holds (`annotate`); `ask` and `submit` are only ever the holder's and need it (`attempt_of`).
    #[serde(default)]
    pub attempt: Option<i64>,
    #[serde(default)]
    pub note: Option<String>,
    #[serde(default)]
    pub checklist: Option<Vec<ChecklistItem>>,
    #[serde(default)]
    pub branch: Option<String>,
    #[serde(default)]
    pub pr_url: Option<String>,
    /// A pull request to take off the card (`links.unpr`): the holder's alone.
    #[serde(default)]
    pub unpr: Option<String>,
    /// The path of the document the task wrote (`links.doc`).
    #[serde(default)]
    pub doc: Option<String>,
    /// `ask`: the question; `submit`: the result.
    #[serde(default)]
    pub text: String,
    /// Files already uploaded (`POST /agentmux/work/media`) to attach to the task.
    #[serde(default)]
    pub media: Vec<super::work_media::MediaRef>,
    /// The task changes the UI (it then needs media to be handed in for review).
    #[serde(default)]
    pub ui_change: Option<bool>,
    /// Why it is handed in without media.
    #[serde(default)]
    pub no_media_reason: Option<String>,
    /// `submit`: how each "done means" point was met. Absent from a caller that knows nothing of points.
    #[serde(default)]
    pub done: Option<Vec<crate::backend::storage::work_done::Answer>>,
}

/// The attempt of a call only a holder can make (`ask`, `submit`).
fn attempt_of(req: &UpdateRequest) -> Result<i64, (StatusCode, Json<Value>)> {
    req.attempt.ok_or_else(|| (StatusCode::BAD_REQUEST, Json(json!({ "error": "attempt is required: the one from the claim" }))))
}

impl UpdateRequest {
    fn media_call(&self) -> super::work_media::MediaCall {
        super::work_media::MediaCall {
            media: self.media.clone(),
            ui_change: self.ui_change,
            no_media_reason: self.no_media_reason.clone(),
        }
    }
}

/// Why a handed-in document path can't be kept, if it can't. The card's Open
/// button gives the path to the Editor as it is, and srv has no way to tell
/// which clone a relative path meant, so only an absolute (or `~/`) path will do.
fn doc_problem(req: &UpdateRequest) -> Option<String> {
    let path = req.doc.as_deref().map(str::trim).filter(|p| !p.is_empty())?;
    let bytes = path.as_bytes();
    let absolute = path.starts_with('/')
        || path.starts_with('\\')
        || path.starts_with("~/")
        || path.starts_with("~\\")
        || (bytes.len() >= 3 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' && matches!(bytes[2], b'/' | b'\\'));
    (!absolute).then(|| format!("links.doc \"{path}\" is a relative path: give the document's full path, e.g. C:/Users/you/work/repo/docs/specs/SPEC_X.md"))
}

fn card_update(req: &UpdateRequest) -> CardUpdate {
    let one = |s: &Option<String>| s.as_deref().map(str::trim).filter(|s| !s.is_empty()).map(clean);
    CardUpdate {
        note: one(&req.note),
        checklist: req.checklist.as_ref().map(|c| {
            c.iter()
                .take(MAX_CHECKLIST)
                .map(|i| ChecklistItem { text: clean(&i.text), status: i.status.trim().to_string() })
                .collect()
        }),
        branch: one(&req.branch),
        pr_url: one(&req.pr_url),
        pr_source: None,
        pr_by: None,
        pr_by_keep: false,
        doc: one(&req.doc),
    }
}

fn holder_uid(caller: Option<&Caller>) -> &str {
    caller.and_then(Caller::uid).unwrap_or("")
}

fn conflict() -> (StatusCode, Json<Value>) {
    (
        StatusCode::CONFLICT,
        Json(json!({
            "ok": false,
            "error": "not the current holder, or this claim has been superseded — re-claim before continuing"
        })),
    )
}

fn failed(e: impl std::fmt::Display) -> (StatusCode, Json<Value>) {
    (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({ "error": e.to_string() })))
}

/// Whether the caller holds this claim now: the same rule as the queue's
/// holder transitions (UID when both are known, else the name), and the fence.
fn holds(item: &WorkItem, agent_id: &str, uid: &str, attempt: i64) -> bool {
    let who = if !item.claimed_by_uid.is_empty() && !uid.is_empty() {
        item.claimed_by_uid == uid
    } else {
        item.claimed_by == agent_id
    };
    who && item.attempts == attempt && matches!(item.state.as_str(), work_state::CLAIMED | work_state::BLOCKED)
}

/// The agent last held this task when its lease expired (nobody else has claimed it since): it may
/// complete or submit with the old attempt number from the state the expiry left it in.
fn owns_expired(state: &AppState, id: &str, agent_id: &str, uid: &str, attempt: i64) -> bool {
    state
        .work_store
        .work_expired_holder_match(id, agent_id, uid, attempt)
        .unwrap_or(false)
}

fn card_repo_of(state: &AppState, id: &str) -> String {
    state.work_store.work_board_get(id).ok().flatten().map(|t| t.card.repo).unwrap_or_default()
}

/// The caller's checkout, read only for a bare number on a card that names no repository.
async fn checkout_for_bare(state: &AppState, caller: Option<&Caller>, card_repo: &str, bare: bool) -> String {
    if !bare || !card_repo.trim().is_empty() {
        return String::new();
    }
    repo_of(state, caller_reg(state, caller).as_ref()).await.0
}

/// A bare `links.pr` on a card that stores no repository becomes an address in the caller's checkout.
/// That checkout is not written on the card. A bare number that names no GitHub repository is refused,
/// and nothing is written.
async fn rewrite_pr(
    state: &AppState,
    caller: Option<&Caller>,
    id: &str,
    u: &mut CardUpdate,
) -> Result<(), (StatusCode, Json<Value>)> {
    let Some(pr) = u.pr_url.clone() else { return Ok(()) };
    let card_repo = card_repo_of(state, id);
    let bare = crate::backend::storage::work_card_prs::bare_pr_number(&pr);
    let checkout = checkout_for_bare(state, caller, &card_repo, bare).await;
    match crate::backend::storage::work_card_prs::address_for_card(&pr, &card_repo, &checkout) {
        Ok(addr) => {
            u.pr_url = Some(addr);
            Ok(())
        }
        Err(()) => {
            Err((StatusCode::BAD_REQUEST, Json(json!({ "error": "links.pr is not a pull request address" }))))
        }
    }
}

/// `links.unpr` as a pull request. A bare number is read in the card's repository, or in the caller's
/// checkout when the card names none.
async fn resolve_unpr(
    state: &AppState,
    caller: Option<&Caller>,
    id: &str,
    addr: &str,
) -> Result<(String, u64), (StatusCode, Json<Value>)> {
    let card_repo = card_repo_of(state, id);
    let bare = crate::backend::storage::work_card_prs::bare_pr_number(addr);
    let checkout = checkout_for_bare(state, caller, &card_repo, bare).await;
    crate::backend::storage::work_card_prs::parse_pr_for_card(addr, &card_repo, &checkout).ok_or_else(|| {
        (StatusCode::BAD_REQUEST, Json(json!({ "error": "links.unpr is not a pull request address" })))
    })
}

/// `POST /agentmux/work/:id/update`: a progress note, a checklist, links. Also
/// a heartbeat.
pub(super) async fn handle_work_update(
    State(state): State<AppState>,
    Path(id): Path<String>,
    caller: Option<axum::Extension<Caller>>,
    Json(req): Json<UpdateRequest>,
) -> (StatusCode, Json<Value>) {
    let caller = caller.as_deref();
    if let Some(why) = req.note.as_deref().and_then(|n| text_too_long("note", n)) {
        return (StatusCode::BAD_REQUEST, Json(json!({ "error": why })));
    }
    let id = resolve_id(&state, &id);
    let Some(attempt) = req.attempt else { return annotate(&state, caller, &id, &req).await };
    let Ok(Some(item)) = state.work_store.work_queue_get(&id) else { return conflict() };
    if !holds(&item, &req.agent_id, holder_uid(caller), attempt) {
        return conflict();
    }
    if let Some(why) = doc_problem(&req) {
        return (StatusCode::BAD_REQUEST, Json(json!({ "error": why })));
    }
    // The addresses are checked before anything is written, so a bad one leaves the card as it was.
    let mut u = card_update(&req);
    if let Err(refused) = rewrite_pr(&state, caller, &id, &mut u).await {
        return refused;
    }
    if u.pr_url.is_some() {
        u.pr_by = Some(holder_uid(caller).to_string());
        u.pr_by_keep = false;
    }
    let unpr = match req.unpr.as_deref().map(str::trim).filter(|p| !p.is_empty()) {
        None => None,
        Some(addr) => match resolve_unpr(&state, caller, &id, addr).await {
            Ok(found) => Some(found),
            Err(refused) => return refused,
        },
    };
    let now = now_ms();
    let _ = state.work_store.work_card_ensure(&id, now);
    let attached = match super::work_media::apply(&state, &item, &req.agent_id, holder_uid(caller), &req.media_call()) {
        Ok(rows) => rows,
        Err(refused) => return refused,
    };
    if let Err(e) = state.work_store.work_card_update(&id, &u, now) {
        return failed(e);
    }
    let _ = state.work_store.work_extend_lease(&id, item.attempts, now, LEASE_MS);
    let mut body = u.note.clone().unwrap_or_default();
    if let Some(c) = &u.checklist {
        let done = c.iter().filter(|i| i.status == "completed").count();
        body = format!("{body}{}checklist {done}/{}", if body.is_empty() { "" } else { " · " }, c.len());
    }
    record(&state, &id, &req.agent_id, "agent", "updated", &item.state, &item.state, &body);
    if u.pr_url.is_some() || u.branch.is_some() || u.doc.is_some() {
        let link = [u.pr_url.as_deref(), u.branch.as_deref(), u.doc.as_deref()]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
            .join(" ");
        record(&state, &id, &req.agent_id, "agent", "linked", &item.state, &item.state, &link);
    }
    if let Some((repo, number)) = unpr {
        if state.work_store.work_card_pr_unlink(&id, &repo, number, now).unwrap_or(false) {
            record(&state, &id, &req.agent_id, "agent", "pr_unlinked", &item.state, &item.state, &crate::backend::storage::work_card_prs::pr_url(&repo, number));
        }
    }
    let mut answer = json!({ "ok": true });
    if !attached.is_empty() {
        let names = attached.iter().map(|m| m.name.as_str()).collect::<Vec<_>>().join(", ");
        record(&state, &id, &req.agent_id, "agent", "media", &item.state, &item.state, &format!("attached {names}"));
        answer["attached"] = super::work_media::attached_json(&attached);
    }
    if u.pr_url.is_some() {
        if let Some(reminder) = super::work_media::pr_reminder(&state, &id, item.attempts) {
            answer["reminder"] = json!(reminder);
        }
    }
    super::work_queue::publish_changed(&state);
    (StatusCode::OK, Json(answer))
}

/// `update` without an attempt: any agent leaves a note, and links, on a task nobody holds (waiting, or on
/// hold), as any agent can already hold, move or edit one. It is not a claim: no attempt is used and no lease
/// is touched. The note is written as "<agent>: <note>" so the card says who wrote it, and the history line
/// carries the same agent. A claimed task's note, checklist and files stay its holder's.
async fn annotate(state: &AppState, caller: Option<&Caller>, id: &str, req: &UpdateRequest) -> (StatusCode, Json<Value>) {
    let who = req.agent_id.trim();
    if who.is_empty() {
        return (StatusCode::BAD_REQUEST, Json(json!({ "error": "agent_id is required" })));
    }
    let Ok(Some(item)) = state.work_store.work_queue_get(id) else {
        return (StatusCode::NOT_FOUND, Json(json!({ "error": format!("no task {id}") })));
    };
    if !sees_task(state, caller, id) {
        return (StatusCode::NOT_FOUND, Json(json!({ "error": format!("no task {id}") })));
    }
    let name = name_of(state, id);
    match item.state.as_str() {
        work_state::OPEN | work_state::HELD => {}
        work_state::CLAIMED | work_state::BLOCKED => {
            let holder = if item.claimed_by.is_empty() { "its holder".to_string() } else { item.claimed_by.clone() };
            return refused(format!(
                "{name} is being worked on by {holder}: its note, checklist and files are the holder's to write (with the attempt from its claim). To tell them something, message {holder}"
            ));
        }
        other => {
            return refused(format!("{name} is {other}: a note can be left on a task that is waiting or on hold, not on one that is finished or in review"));
        }
    }
    if req.checklist.is_some() || !req.media.is_empty() || req.ui_change.is_some() || req.no_media_reason.is_some() {
        return refused(format!(
            "{name} is not claimed by you: you can leave a note and links on it, but its checklist and files are its holder's"
        ));
    }
    if let Some(why) = doc_problem(req) {
        return (StatusCode::BAD_REQUEST, Json(json!({ "error": why })));
    }
    let mut u = card_update(req);
    if req.unpr.is_some() {
        return (StatusCode::BAD_REQUEST, Json(json!({ "error": "links.unpr is the holder's: only the task's holder takes a pull request off its card" })));
    }
    if u.note.is_none() && u.branch.is_none() && u.pr_url.is_none() && u.doc.is_none() {
        return (StatusCode::BAD_REQUEST, Json(json!({ "error": "nothing to write: give a note or links (pr, branch, doc)" })));
    }
    u.note = u.note.map(|n| format!("{who}: {n}"));
    if let Some(why) = u.note.as_deref().and_then(|n| text_too_long("note", n)) {
        return (StatusCode::BAD_REQUEST, Json(json!({ "error": why })));
    }
    if let Err(refused) = rewrite_pr(state, caller, id, &mut u).await {
        return refused;
    }
    if u.pr_url.is_some() {
        u.pr_by = Some(holder_uid(caller).to_string());
        u.pr_by_keep = true;
    }
    let now = now_ms();
    let _ = state.work_store.work_card_ensure(id, now);
    if let Err(e) = state.work_store.work_card_update(id, &u, now) {
        return failed(e);
    }
    if let Some(note) = &u.note {
        record(state, id, who, "agent", "updated", &item.state, &item.state, note);
    }
    if u.pr_url.is_some() || u.branch.is_some() || u.doc.is_some() {
        let link = [u.pr_url.as_deref(), u.branch.as_deref(), u.doc.as_deref()].into_iter().flatten().collect::<Vec<_>>().join(" ");
        record(state, id, who, "agent", "linked", &item.state, &item.state, &link);
    }
    super::work_queue::publish_changed(state);
    (StatusCode::OK, Json(json!({ "ok": true, "claimed": false })))
}

/// `POST /agentmux/work/:id/ask`: the holder needs the operator. The task
/// goes to Needs you; the holder keeps it, its lease paused.
pub(super) async fn handle_work_ask(
    State(state): State<AppState>,
    Path(id): Path<String>,
    caller: Option<axum::Extension<Caller>>,
    Json(req): Json<UpdateRequest>,
) -> (StatusCode, Json<Value>) {
    let caller = caller.as_deref();
    if let Some(why) = text_too_long("question", &req.text) {
        return (StatusCode::BAD_REQUEST, Json(json!({ "error": why })));
    }
    let question = clean(&req.text);
    if question.is_empty() {
        return (StatusCode::BAD_REQUEST, Json(json!({ "error": "the question is required" })));
    }
    let attempt = match attempt_of(&req) {
        Ok(a) => a,
        Err(refused) => return refused,
    };
    let id = resolve_id(&state, &id);
    let now = now_ms();
    match state.work_store.work_ask(&id, &req.agent_id, holder_uid(caller), attempt, now) {
        Ok(Some(_)) => {
            let _ = state.work_store.work_card_ensure(&id, now);
            let _ = state.work_store.work_card_set_question(&id, &question, now);
            record(&state, &id, &req.agent_id, "agent", "asked", work_state::CLAIMED, work_state::BLOCKED, &question);
            super::work_queue::publish_changed(&state);
            (StatusCode::OK, Json(json!({ "ok": true, "state": work_state::BLOCKED })))
        }
        Ok(None) => conflict(),
        Err(e) => failed(e),
    }
}

/// `POST /agentmux/work/:id/submit`: the holder hands it in. A task that
/// needs review waits in Review for the operator; one that doesn't is done.
/// The answer names the next task waiting for the agent.
pub(super) async fn handle_work_submit(
    State(state): State<AppState>,
    Path(id): Path<String>,
    caller: Option<axum::Extension<Caller>>,
    Json(req): Json<UpdateRequest>,
) -> (StatusCode, Json<Value>) {
    let caller = caller.as_deref();
    if let Some(why) = text_too_long("result", &req.text) {
        return (StatusCode::BAD_REQUEST, Json(json!({ "error": why })));
    }
    let result = clean(&req.text);
    if result.is_empty() {
        return (StatusCode::BAD_REQUEST, Json(json!({ "error": "result is required: what was done, with links" })));
    }
    if let Some(why) = doc_problem(&req) {
        return (StatusCode::BAD_REQUEST, Json(json!({ "error": why })));
    }
    let attempt = match attempt_of(&req) {
        Ok(a) => a,
        Err(refused) => return refused,
    };
    let id = resolve_id(&state, &id);
    let Ok(Some(item)) = state.work_store.work_queue_get(&id) else { return conflict() };
    if !holds(&item, &req.agent_id, holder_uid(caller), attempt)
        && !owns_expired(&state, &id, &req.agent_id, holder_uid(caller), attempt)
    {
        return conflict();
    }
    // A bare pull-request number is resolved before anything is written.
    let mut update = card_update(&req);
    if let Err(refused) = rewrite_pr(&state, caller, &id, &mut update).await {
        return refused;
    }
    // The files first, so the check below sees them; a bad file fails the call before anything changes.
    let attached = match super::work_media::apply(&state, &item, &req.agent_id, holder_uid(caller), &req.media_call()) {
        Ok(rows) => rows,
        Err(refused) => return refused,
    };
    if !attached.is_empty() {
        let names = attached.iter().map(|m| m.name.as_str()).collect::<Vec<_>>().join(", ");
        record(&state, &id, &req.agent_id, "agent", "media", &item.state, &item.state, &format!("attached {names}"));
    }
    let (status, Json(mut body)) = finish(&state, caller, &id, &req.agent_id, attempt, &result, Some(update), req.done.clone()).await;
    if !attached.is_empty() {
        body["attached"] = super::work_media::attached_json(&attached);
    }
    (status, Json(body))
}

#[derive(Debug, Deserialize)]
pub(super) struct HoldRequest {
    pub agent_id: String,
    /// `hold` on a task the caller is working on: the attempt from its claim.
    #[serde(default)]
    pub attempt: Option<i64>,
    #[serde(default)]
    pub reason: String,
}

/// A task as an agent's answer names it: `#12`, else its id.
fn name_of(state: &AppState, id: &str) -> String {
    match state.work_store.work_card_ensure(id, now_ms()) {
        Ok(n) => ref_of(state, id).map(|(r, _)| r).unwrap_or_else(|| format!("#{n}")),
        Err(_) => id.to_string(),
    }
}

/// How a task is written (`#12` on the default board, else `work#12`) and its board's slug.
pub(super) fn ref_of(state: &AppState, work_id: &str) -> Option<(String, String)> {
    let (board, num) = state.work_store.work_task_board(work_id).ok().flatten()?;
    Some((board.task_ref(num), board.slug))
}

/// The agent a call comes from, by its token, for which boards it sees: its id and UID. `None`
/// when the call carries no token, which sees every board.
pub(super) fn viewer(state: &AppState, caller: Option<&Caller>) -> Option<(String, String)> {
    let reg = caller_reg(state, caller)?;
    Some((reg.agent_id.clone(), reg.uid.clone().unwrap_or_default()))
}

/// The task's "done means" points as numbered lines, on the answer to `get` and `claim`.
pub(super) fn with_done_when(store: &Store, id: &str, body: &mut Value) {
    if let Ok(lines) = store.work_done_lines(id) {
        if !lines.is_empty() {
            body["done_when"] = json!(lines);
        }
    }
}

/// The most history lines `GET /agentmux/work/:id` returns.
const GET_HISTORY: usize = 30;

/// `GET /agentmux/work/:id` (`Tasks` `get`): one task whole, for any agent that sees its board: the instruction
/// it was filed with, who it is for and who holds it, its card (links, note, question, checklist, what it
/// starts after) and its last history lines. A task on a board the caller can't see is refused like one that
/// doesn't exist.
pub(super) async fn handle_work_get(
    State(state): State<AppState>,
    Path(id): Path<String>,
    caller: Option<axum::Extension<Caller>>,
) -> (StatusCode, Json<Value>) {
    let none = || (StatusCode::NOT_FOUND, Json(json!({ "error": "no such task" })));
    let who = viewer(&state, caller.as_deref());
    if let Some(num) = crate::backend::storage::work_epics::epic_num(&id) {
        return super::work_epics::get(&state, num, &super::work_epics::asker(&state, caller.as_deref()));
    }
    let id = resolve_id(&state, &id);
    if !sees_task(&state, caller.as_deref(), &id) {
        return none();
    }
    // A card is made only for a task that exists: `work_card_ensure` takes the next number on the board.
    if !matches!(state.work_store.work_queue_get(&id), Ok(Some(_))) {
        return none();
    }
    let _ = state.work_store.work_card_ensure(&id, now_ms());
    let Ok(Some(task)) = state.work_store.work_board_get(&id) else { return none() };
    let mut v = serde_json::to_value(&task).unwrap_or_default();
    with_done_when(state.work_store.as_ref(), &task.item.id, &mut v);
    super::work_epics::add_line(&state, &task.item.id, &super::work_epics::asker(&state, caller.as_deref()), &mut v);
    let history = state.work_store.work_events(&task.item.id, GET_HISTORY).unwrap_or_default();
    v["history"] = serde_json::to_value(history).unwrap_or_default();
    // The one line of the task's tokens (`Tasks get` shows it; the detail is `Tasks tokens`).
    if let Ok(Some(detail)) = state.work_store.work_tokens_detail(&task.item.id) {
        v["token_line"] = json!(detail.line());
    }
    (StatusCode::OK, Json(v))
}

/// `GET /agentmux/work/:id/tokens` (`Tasks` `tokens`): a task's tally and where it went, as counts, for any agent that
/// sees its board. Never part of the answers an agent gets anyway: it costs nothing unless it asks.
pub(super) async fn handle_work_tokens(
    State(state): State<AppState>,
    Path(id): Path<String>,
    caller: Option<axum::Extension<Caller>>,
) -> (StatusCode, Json<Value>) {
    let none = || (StatusCode::NOT_FOUND, Json(json!({ "error": "no such task" })));
    let id = resolve_id(&state, &id);
    if !sees_task(&state, caller.as_deref(), &id) {
        return none();
    }
    match state.work_store.work_tokens_detail(&id) {
        Ok(Some(detail)) => {
            let name = state.work_store.work_board_get(&id).ok().flatten().map(|t| format!("task {}", t.card.name())).unwrap_or_else(|| format!("work item {id}"));
            (StatusCode::OK, Json(json!({ "text": detail.text(&name), "detail": detail })))
        }
        Ok(None) => none(),
        Err(e) => failed(e),
    }
}

/// Whether the caller may see the board a task is on (a call with no token sees every board). A task
/// on a board whose agent list leaves the caller out is refused like one that doesn't exist.
pub(super) fn sees_task(state: &AppState, caller: Option<&Caller>, work_id: &str) -> bool {
    let Some((id, uid)) = viewer(state, caller) else { return true };
    match state.work_store.work_task_board(work_id) {
        Ok(Some((board, _))) => board.visible_to(&id, &uid),
        _ => true,
    }
}

/// The board a call names (none: the default board), if the caller sees it. A board it can't see is
/// refused like one that doesn't exist; `filing` also refuses an archived board, which takes no new
/// tasks.
pub(super) fn pick_board(
    state: &AppState,
    key: Option<&str>,
    who: Option<(&str, &str)>,
    filing: bool,
) -> Result<crate::backend::storage::work_boards::Board, String> {
    let key = key.map(str::trim).filter(|k| !k.is_empty());
    let board = state.work_store.work_board_resolve(key, now_ms()).map_err(|e| e.to_string())?;
    if who.is_some_and(|(id, uid)| !board.visible_to(id, uid)) {
        return Err(match key {
            Some(k) => format!("no board named \"{k}\""),
            None => format!("the default board ({}) isn't open to you; name a board", board.slug),
        });
    }
    if filing && board.archived {
        return Err(format!("board {} is archived and takes no new tasks; unarchive it first", board.slug));
    }
    Ok(board)
}

/// Where the agent a task is aimed at stands, as words after its name: its state when it runs here, else
/// that it is not running (stopped, parked or gone), which no claim of its own will end.
fn target_state_words(state: &AppState, item: &WorkItem) -> String {
    if item.target_agent.is_empty() && item.target_agent_uid.is_empty() {
        return String::new();
    }
    let regs = state.reactive_handler.list_agents();
    let reg = regs.iter().find(|r| {
        if item.target_agent_uid.is_empty() {
            r.agent_id.eq_ignore_ascii_case(&item.target_agent)
        } else {
            r.uid.as_deref() == Some(item.target_agent_uid.as_str())
        }
    });
    match reg {
        Some(r) => match crate::backend::agent_state::shown_state(&state.mstore, &r.block_id) {
            Some(s) => format!(" ({})", s.as_str()),
            None => " (running)".to_string(),
        },
        None => " (not running: stopped, parked or gone)".to_string(),
    }
}

/// Who a waiting task is for, as an answer says it.
fn waiting_for(item: &WorkItem) -> String {
    if !item.target_agent.is_empty() {
        item.target_agent.clone()
    } else if !item.target_group.is_empty() {
        format!("group {}", item.target_group)
    } else {
        "anyone".into()
    }
}

/// A hold's reason shows on the shared Kanban: one that looks like a
/// credential or a destructive command is refused, before anything moves.
fn sensitive_reason(reason: &str) -> Option<(StatusCode, Json<Value>)> {
    crate::backend::reactive::sanitize::is_sensitive_message(reason).then(|| {
        (
            StatusCode::BAD_REQUEST,
            Json(json!({ "ok": false, "error": "the reason looks like it holds a credential or a destructive command; leave that out of it" })),
        )
    })
}

fn refused(text: String) -> (StatusCode, Json<Value>) {
    (StatusCode::CONFLICT, Json(json!({ "ok": false, "error": text })))
}

fn moved(state: &AppState, id: &str, to: &str, changed: bool) -> (StatusCode, Json<Value>) {
    let item = state.work_store.work_queue_get(id).ok().flatten();
    (
        StatusCode::OK,
        Json(json!({
            "ok": true,
            "state": to,
            "changed": changed,
            "name": name_of(state, id),
            "for": item.as_ref().map(waiting_for).unwrap_or_default(),
        })),
    )
}

/// `POST /agentmux/work/:id/hold`: any agent puts a waiting task on hold, so
/// no one takes it until it is taken off hold; the holder of a claimed task
/// pauses it, with its `attempt`
/// (SPEC_KANBAN_AGENTS_HOLD_AND_UNHOLD_2026_10_22.md §3.1, §3.2).
pub(super) async fn handle_work_hold(
    State(state): State<AppState>,
    Path(id): Path<String>,
    caller: Option<axum::Extension<Caller>>,
    Json(req): Json<HoldRequest>,
) -> (StatusCode, Json<Value>) {
    let caller = caller.as_deref();
    if req.agent_id.trim().is_empty() {
        return (StatusCode::BAD_REQUEST, Json(json!({ "error": "agent_id is required" })));
    }
    let id = resolve_id(&state, &id);
    let Ok(Some(item)) = state.work_store.work_queue_get(&id) else {
        return (StatusCode::NOT_FOUND, Json(json!({ "error": format!("no task {id}") })));
    };
    if !sees_task(&state, caller, &id) {
        return (StatusCode::NOT_FOUND, Json(json!({ "error": format!("no task {id}") })));
    }
    let reason = clean(&req.reason);
    if let Some(r) = sensitive_reason(&reason) {
        return r;
    }
    let now = now_ms();
    let name = name_of(&state, &id);
    match item.state.as_str() {
        work_state::HELD => moved(&state, &id, work_state::HELD, false),
        work_state::OPEN => match state.work_store.work_hold(&id, now) {
            Ok(Some(m)) => {
                record(&state, &id, &req.agent_id, "agent", "held", &m.from, &m.to, &reason);
                super::work_queue::publish_changed(&state);
                moved(&state, &id, work_state::HELD, true)
            }
            Ok(None) => refused(format!("{name} moved meanwhile; look at it again with Tasks list")),
            Err(e) => failed(e),
        },
        work_state::CLAIMED => {
            let uid = holder_uid(caller);
            let Some(attempt) = req.attempt.filter(|&a| holds(&item, &req.agent_id, uid, a)) else {
                let who = if item.claimed_by.is_empty() { "another agent".to_string() } else { item.claimed_by.clone() };
                return refused(format!(
                    "{name} is being worked on by {who}: only its holder can put it on hold (with its attempt); message them"
                ));
            };
            match state.work_store.work_hold_own(&id, &req.agent_id, uid, attempt, now) {
                Ok(Some(_)) => {
                    record(&state, &id, &req.agent_id, "agent", "held", work_state::CLAIMED, work_state::HELD, &reason);
                    super::work_queue::publish_changed(&state);
                    moved(&state, &id, work_state::HELD, true)
                }
                Ok(None) => conflict(),
                Err(e) => failed(e),
            }
        }
        work_state::BLOCKED => refused(format!(
            "{name} waits on the operator's answer to its question; that is already its pause"
        )),
        other => refused(format!(
            "{name} is {other}: only a waiting task, or one you are working on, can be put on hold"
        )),
    }
}

/// `POST /agentmux/work/:id/unhold`: any agent takes a held task off hold; it
/// waits again for whoever it is for (§3.1).
pub(super) async fn handle_work_unhold(
    State(state): State<AppState>,
    Path(id): Path<String>,
    caller: Option<axum::Extension<Caller>>,
    Json(req): Json<HoldRequest>,
) -> (StatusCode, Json<Value>) {
    if req.agent_id.trim().is_empty() {
        return (StatusCode::BAD_REQUEST, Json(json!({ "error": "agent_id is required" })));
    }
    let id = resolve_id(&state, &id);
    let Ok(Some(item)) = state.work_store.work_queue_get(&id) else {
        return (StatusCode::NOT_FOUND, Json(json!({ "error": format!("no task {id}") })));
    };
    if !sees_task(&state, caller.as_deref(), &id) {
        return (StatusCode::NOT_FOUND, Json(json!({ "error": format!("no task {id}") })));
    }
    let reason = clean(&req.reason);
    if let Some(r) = sensitive_reason(&reason) {
        return r;
    }
    let name = name_of(&state, &id);
    match item.state.as_str() {
        work_state::OPEN => moved(&state, &id, work_state::OPEN, false),
        work_state::HELD => match state.work_store.work_unhold(&id, now_ms()) {
            Ok(Some(m)) => {
                record(&state, &id, &req.agent_id, "agent", "unheld", &m.from, &m.to, &reason);
                super::work_queue::publish_changed(&state);
                moved(&state, &id, work_state::OPEN, true)
            }
            Ok(None) => refused(format!("{name} moved meanwhile; look at it again with Tasks list")),
            Err(e) => failed(e),
        },
        other => refused(format!("{name} is {other}, not on hold")),
    }
}

/// Why a named claim (`claim` with `id`) took nothing: the first rule the task
/// fails, in words the agent can act on.
pub(super) fn why_not_claimed(state: &AppState, id: &str, filter: &ClaimFilter, now: i64) -> String {
    let (agent_id, agent_uid, groups) = (filter.agent_id.as_str(), filter.agent_uid.as_str(), &filter.groups);
    let Ok(Some(item)) = state.work_store.work_queue_get(id) else {
        return format!("there is no task {id}");
    };
    let name = name_of(state, id);
    if item.state != work_state::OPEN && item.state != work_state::HELD {
        let who = if item.claimed_by.is_empty() { String::new() } else { format!(" (by {})", item.claimed_by) };
        return format!("{name} is {}{who}, not waiting", item.state);
    }
    let mine = if !item.target_agent_uid.is_empty() {
        item.target_agent_uid == agent_uid
    } else {
        item.target_agent.is_empty() || item.target_agent == agent_id
    };
    if !mine {
        return format!(
            "{name} is for {}{}, not you. A task aimed at someone is theirs to claim; to take it yourself, move it to you first (Tasks move with id and target_agent set to your own id), or ask its filer or a leader. One aimed at an agent that is not working waits until someone moves it.",
            waiting_for(&item),
            target_state_words(state, &item)
        );
    }
    if !item.target_group.is_empty() && !groups.contains(&item.target_group) {
        return format!("{name} is for group {}, which you aren't in", item.target_group);
    }
    if let Ok(Some((stage, reason))) = state.work_store.work_hold_of(id) {
        return format!("{name} is on stage {stage}, which is held: {reason}");
    }
    if let Some(kind) = filter.kind.as_deref().filter(|k| !k.is_empty() && *k != item.kind) {
        return format!("{name} is not of kind {kind}");
    }
    if let Some(after) = state.work_store.work_deps_of(id).unwrap_or_default().into_iter().find(|a| !a.finished()) {
        return format!("{name} starts after {} \"{}\", which is {}", after.label(), after.title, after.state);
    }
    if item.attempts >= item.max_attempts {
        return format!("{name} has used all {} of its attempts", item.max_attempts);
    }
    if item.not_before.is_some_and(|t| t > now) {
        return format!("{name} can't be taken yet: its start time hasn't come");
    }
    format!("{name} moved meanwhile; look at it again with Tasks list")
}

/// Finish a claimed task, for `complete` and `submit`: to Review when it needs
/// review (the agent can't accept its own work), else done. Answers with the
/// resulting state and the agent's next waiting task.
#[allow(clippy::too_many_arguments)]
pub(super) async fn finish(
    state: &AppState,
    caller: Option<&Caller>,
    id: &str,
    agent_id: &str,
    attempt: i64,
    result: &str,
    update: Option<CardUpdate>,
    done: Option<Vec<Answer>>,
) -> (StatusCode, Json<Value>) {
    let out = finish_task(state, caller, id, agent_id, attempt, result, update, done).await;
    // A finished task is a boundary: the caller's next work may start fresh
    // (SPEC_AGENT_SELF_COMPACTION_2026_10_23.md §3.5).
    if out.0.is_success() {
        if let Some(block) = super::actor::own_pane_by_token(&state.mstore, caller, agent_id) {
            crate::backend::context_reading::note_task_boundary(&block);
        }
        // The title the claim put on the agent's status line goes with the task, however it was handed in.
        super::agent_status_handlers::task_ended(state, agent_id, holder_uid(caller), id);
    }
    out
}

#[allow(clippy::too_many_arguments)]
async fn finish_task(
    state: &AppState,
    caller: Option<&Caller>,
    id: &str,
    agent_id: &str,
    attempt: i64,
    result: &str,
    update: Option<CardUpdate>,
    done: Option<Vec<Answer>>,
) -> (StatusCode, Json<Value>) {
    let now = now_ms();
    let uid = holder_uid(caller);
    let mut update = update;
    if let Some(u) = update.as_mut() {
        if u.pr_url.is_some() {
            u.pr_by = Some(uid.to_string());
            u.pr_by_keep = false;
        }
    }
    // A UI task that waits for the operator is handed in with media (submit and complete alike); the
    // holder's own call only, so a stale or foreign one still gets the usual conflict.
    if let Ok(Some(item)) = state.work_store.work_queue_get(id) {
        if holds(&item, agent_id, uid, attempt) || owns_expired(state, id, agent_id, uid, attempt) {
            if let Some(why) = super::work_media::submit_refusal(&state.work_store, id, item.attempts) {
                return (StatusCode::BAD_REQUEST, Json(json!({ "ok": false, "error": why })));
            }
            link_handed_in_pr(state, id, update.as_ref(), now);
        }
    }
    // What the card's "done means" points make of this hand-in; a refusal is the holder's to hear.
    let judged = match state.work_store.work_done_judge(id, super::work_done::cleaned(done).as_deref()) {
        Ok(j) => j,
        Err(e) => return failed(e),
    };
    if let (Judged::Refused(why), Ok(Some(item))) = (&judged, state.work_store.work_queue_get(id)) {
        if holds(&item, agent_id, uid, attempt) || owns_expired(state, id, agent_id, uid, attempt) {
            return (StatusCode::BAD_REQUEST, Json(json!({ "ok": false, "error": why })));
        }
    }
    let task = state.work_store.work_board_get(id).ok().flatten();
    let waits = matches!(judged, Judged::Accept { wait: true, .. });
    // A reopened task goes back to Review: only an accept closes it again.
    let reopened = state.work_store.work_reopened(id).unwrap_or(false);
    let review = reopened || waits || judged == Judged::Unanswered || task.as_ref().is_some_and(|t| t.card.review_required);
    let before = state.work_store.work_queue_get(id).ok().flatten().map(|i| i.state).unwrap_or_default();
    let matched = if review {
        state.work_store.work_submit(id, agent_id, uid, attempt, result, now)
    } else {
        state.work_store.work_queue_complete(id, agent_id, uid, attempt, result, now)
    };
    match matched {
        Ok(Some(_)) => {
            if let Some(t) = &task {
                super::work_done::handed_in(state, t, &judged, agent_id, now);
            }
            if let Some(u) = update {
                let _ = state.work_store.work_card_ensure(id, now);
                let _ = state.work_store.work_card_update(id, &u, now);
            }
            // A result naming one PR links it, so the card shows it and its
            // merge can close the task, once GitHub says it is from the
            // branch the agent is on (kanban::prs).
            link_named_pr(state, caller, id, result).await;
            let _ = state.work_store.work_card_set_question(id, "", now);
            let to = if review { work_state::REVIEW } else { work_state::DONE };
            record(state, id, agent_id, "agent", if review { "submitted" } else { "completed" }, &before, to, result);
            if to == work_state::DONE {
                // A spec done: its build's agent hears it can start.
                crate::backend::kanban::notify_unlocked(&state.work_store, &state.mstore, id);
            }
            super::work_queue::publish_changed(state);
            let holder_uid = state.work_store.work_queue_get(id).ok().flatten().map(|i| i.claimed_by_uid).unwrap_or_default();
            let next_uid = if uid.is_empty() { holder_uid } else { uid.to_string() };
            let mut body = json!({ "ok": true, "state": to });
            if waits {
                body["waiting_for_check"] = json!(true);
            }
            // An agent the operator switched off going on (`kanban:continue`)
            // is told of no next task.
            let goes_on = caller_reg(state, caller).is_none_or(|r| crate::backend::kanban::continues(&state.mstore, &r.block_id));
            if let (true, Some(obj), Value::Object(next)) = (goes_on, body.as_object_mut(), next_for(state, agent_id, &next_uid)) {
                obj.extend(next);
            }
            (StatusCode::OK, Json(body))
        }
        Ok(None) => conflict(),
        Err(e) => failed(e),
    }
}

/// A result naming one pull request links it, once GitHub says it is from the branch the agent is on.
/// A bare number is read against the card's repository, or the filer's checkout when the card names none.
/// The checkout is not written onto the card. A link already there stays unless the new one is the task's own.
/// Naming the one already there still records who handed the task in, after that same branch check.
async fn link_named_pr(state: &AppState, caller: Option<&Caller>, id: &str, result: &str) {
    let Ok(Some(t)) = state.work_store.work_board_get(id) else { return };
    let own = if t.card.repo.is_empty() {
        Some(repo_of(state, caller_reg(state, caller).as_ref()).await)
    } else {
        None
    };
    let against = own.as_ref().map(|(repo, _)| repo.as_str()).unwrap_or(t.card.repo.as_str());
    let Some(pr) = pr_in_text(result, against) else { return };
    let replaces = t.card.pr_url.is_empty() || gives_way(&t.card.repo, &t.card.pr_url, &pr.repo);
    if !replaces && !already_linked(&t, &pr.repo, pr.number) {
        return;
    }
    let (repo, branch) = match own {
        Some(pair) => pair,
        None => repo_of(state, caller_reg(state, caller).as_ref()).await,
    };
    link_if_from(id.to_string(), pr, repo, branch, holder_uid(caller).to_string());
}

/// A pull request named in the hand-in's own links counts for its points.
fn link_handed_in_pr(state: &AppState, id: &str, update: Option<&CardUpdate>, now: i64) {
    let Some(u) = update else { return };
    let Some(pr_url) = u.pr_url.clone() else { return };
    if !state.work_store.work_done_points(id).is_ok_and(|p| !p.is_empty()) {
        return;
    }
    let _ = state.work_store.work_card_ensure(id, now);
    let _ = state.work_store.work_card_update(
        id,
        &CardUpdate { pr_url: Some(pr_url), pr_by: u.pr_by.clone(), pr_by_keep: u.pr_by_keep, ..Default::default() },
        now,
    );
}

#[cfg(test)]
#[path = "work_tasks_tests.rs"]
mod tests;
