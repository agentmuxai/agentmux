// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! `Agents context` and `Agents compact`
//! (`docs/specs/SPEC_AGENT_SELF_COMPACTION_2026_10_23.md` §3.3): an agent reads
//! how full its own context is, and compacts itself when its turn ends.
//!
//! Both act on the caller's own pane only, resolved from its agent token's UID
//! (`actor::own_pane_by_token`), never from a name: there is no target.

use std::time::Duration;

use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use serde::Deserialize;
use serde_json::json;

use crate::backend::context_reading;
use crate::server::agent_handlers::AgentTurnDeps;
use crate::server::caller::Caller;
use crate::server::state::AppState;

/// The longest a self-compaction waits for the caller's turn to end.
const TURN_END_WAIT: Duration = Duration::from_secs(30 * 60);
const TURN_END_POLL: Duration = Duration::from_millis(250);
/// How long a compaction waits for an ACP or Muse agent's session to open between tries.
const SESSION_WAIT: Duration = Duration::from_secs(2);
/// The most focus text sent with `/compact`.
pub(crate) const FOCUS_MAX_CHARS: usize = 2_000;

#[derive(Debug, Deserialize)]
pub(crate) struct SelfContextRequest {
    /// The caller's slug, which its token must name.
    agent: String,
    /// `compact`: what to keep, for the summary.
    #[serde(default)]
    focus: Option<String>,
}

fn no_pane() -> Response {
    let error = "no pane for this agent token: Agents context and compact act only on the calling agent's own pane";
    (StatusCode::UNAUTHORIZED, Json(json!({ "error": error }))).into_response()
}

/// `claude` or `codex` for a pane that can compact, with whether it runs in a container.
fn provider_of(state: &AppState, block_id: &str) -> Option<(String, bool)> {
    let block = state.mstore.get::<crate::backend::obj::Block>(block_id).ok()??;
    let raw = crate::backend::obj::meta_get_string(&block.meta, "agentProvider", "");
    let provider = crate::backend::providers::resolve_provider_alias(&raw).to_string();
    let container = crate::backend::runtime_adapter::RuntimeKind::of_block_meta(&block.meta).is_container();
    Some((provider, container))
}

/// Which hint rules `block_id`'s agent gets: an ACP harness has its window's sizes and offers compaction only when it
/// announced it (the same the turn-end note uses), every other agent the settings' own.
fn hint_kind(block_id: &str) -> context_reading::HintFor {
    use crate::backend::blockcontroller::acp::AcpController;
    let ctrl = crate::backend::blockcontroller::get_controller(block_id);
    match ctrl.as_ref().and_then(|c| c.as_any().downcast_ref::<AcpController>()) {
        Some(acp) => context_reading::HintFor::acp(acp.offers_compaction()),
        None if ctrl.as_ref().is_some_and(|c| c.as_any().is::<crate::backend::blockcontroller::msp::MspController>()) => context_reading::HintFor::acp(true),
        None => context_reading::HintFor::NATIVE,
    }
}

/// `POST /api/v1/agent/self/context`
pub(crate) async fn handle_context_self(
    State(state): State<AppState>,
    caller: Option<Extension<Caller>>,
    Json(req): Json<SelfContextRequest>,
) -> Response {
    let Some(block_id) = crate::server::actor::own_pane_by_token(&state.mstore, caller.as_deref(), req.agent.trim()) else {
        return no_pane();
    };
    let provider = provider_of(&state, &block_id).map(|(p, _)| p);
    let reading = context_reading::get(&block_id).unwrap_or_default();
    let why_none = reading.tokens.is_none().then_some(
        "no reading yet: srv reads it from the agent's calls (Claude), after each turn (Codex) or from its usage updates (an ACP harness)",
    );
    Json(json!({
        "provider": provider,
        "model": reading.model,
        "tokens": reading.tokens,
        "window": reading.window_in_use(),
        "auto_compact_at": reading.auto_compact_at,
        "compacting": reading.compacting,
        "calls_since_compaction": reading.calls_since_compaction,
        "last_compaction_ms": reading.last_compaction_ms,
        "hint": context_reading::hint_for(&block_id, hint_kind(&block_id)),
        "note": why_none,
        "compact_note": context_reading::acp_compact_note(&reading),
    }))
    .into_response()
}

/// The message that compacts a `provider` agent, or why it can't be: a Claude agent takes `/compact`
/// (with its focus) as a turn wherever it runs, and a container's turn is that same message on its
/// per-turn exec controller.
fn compact_request(provider: &str, container: bool, focus: Option<&str>) -> Result<String, &'static str> {
    match (provider, container) {
        ("claude", _) => Ok(compact_message(focus)),
        // Codex compacts through a short-lived App Server on the host (`codex_compact`); a
        // container's turn would take "/compact" as a prompt.
        ("codex", true) => Err("unsupported: a Codex agent in a container can't compact yet"),
        ("codex", false) => Ok("/compact".to_string()),
        _ if speaks_acp(provider) => Err("unsupported: this harness has no compaction AgentMux can start; call Agents fresh with a handoff to start a new session instead"),
        ("gemini", _) => Err("unsupported: Gemini's /compress does not run in the headless mode AgentMux drives it in (it starts the compression without waiting for it and sends the text to the model); call Agents fresh with a handoff to start a new session instead"),
        // Muse Code compacts through its own `session/compact`, which takes no focus; a provider with none refuses it.
        ("muse", false) => Ok("/compact".to_string()),
        _ => Err("unsupported: only Claude and Codex agents can compact"),
    }
}

/// The message that compacts the ACP agent in `block_id`, by what its harness announced: `/compact` with the focus when the
/// command takes one, alone when it doesn't, a refusal when the harness announced no compaction command. `None` when the
/// pane is not an ACP agent.
fn acp_compact_message(block_id: &str, focus: Option<&str>) -> Option<Result<String, &'static str>> {
    use crate::backend::blockcontroller::acp::AcpController;
    let ctrl = crate::backend::blockcontroller::get_controller(block_id)?;
    let acp = ctrl.as_any().downcast_ref::<AcpController>()?;
    Some(acp.compaction_request().map(|takes_input| if takes_input { compact_message(focus) } else { "/compact".to_string() }))
}

/// Whether `provider` is an Agent Client Protocol harness (dsh, Gemini, Copilot, ...): every one can open a new session.
fn speaks_acp(provider: &str) -> bool {
    crate::backend::providers::get_provider(provider).is_some_and(|p| p.controller_type_str() == "acp")
}

/// Whether an agent of `provider` can start a fresh session, and why not. A container's Claude or Codex agent runs one
/// `exec` per turn on the same controller a host Codex agent does, so ending its session is forgetting its id, as
/// there (`blockcontroller/subprocess/codex_fresh.rs`); an ACP harness that runs in a container (`acp_start::runs_in_container`)
/// is the same `AcpController` over a long-lived `exec`, so ending its session stops that `exec` and forgets the session id.
fn fresh_supported(provider: &str, container: bool) -> Result<(), &'static str> {
    match (provider, container) {
        ("claude" | "codex", _) => Ok(()),
        (_, true) if speaks_acp(provider) && crate::backend::container::acp_start::runs_in_container(provider) => Ok(()),
        (_, true) => Err("unsupported in containers: only Claude, Codex and the ACP harnesses that run in one can start fresh there"),
        ("gemini" | "muse", false) => Ok(()),
        _ if speaks_acp(provider) => Ok(()),
        _ => Err("unsupported: only Claude, Codex, Gemini, Muse and ACP agents can start fresh"),
    }
}

/// The pane's mark that the agent itself scheduled its latest compaction (`Agents compact`): `{at}`, the moment srv sent it.
/// The pane's hover names the agent as the cause of a manual compaction that follows it (the CLI reports that as `manual`,
/// the same as one the person typed). Taken off (null) when nothing was sent.
pub(crate) const AGENT_COMPACT_META_KEY: &str = "agent:compact_by_agent";

/// Nothing was sent: take the mark off, so a later /compact the person types is not read as the agent's.
fn clear_agent_compaction_mark(state: &AppState, block_id: &str) {
    crate::server::spend_watch::set_meta(state, block_id, AGENT_COMPACT_META_KEY, serde_json::Value::Null);
}

pub(crate) fn agent_compaction_marker(now_ms: i64) -> serde_json::Value {
    json!({ "at": now_ms })
}

/// `POST /api/v1/agent/self/compact`: `scheduled` (runs when the caller's turn
/// ends) or `refused` with why.
pub(crate) async fn handle_compact_self(
    State(state): State<AppState>,
    caller: Option<Extension<Caller>>,
    Json(req): Json<SelfContextRequest>,
) -> Response {
    let Some(block_id) = crate::server::actor::own_pane_by_token(&state.mstore, caller.as_deref(), req.agent.trim()) else {
        return no_pane();
    };
    let refused = |why: &str| Json(json!({ "status": "refused", "reason": why })).into_response();
    let Some((provider, container)) = provider_of(&state, &block_id) else {
        return refused("the pane can't be read");
    };
    let message = match acp_compact_message(&block_id, req.focus.as_deref()).unwrap_or_else(|| compact_request(&provider, container, req.focus.as_deref())) {
        Ok(message) => message,
        Err(why) => return refused(why),
    };
    if let Err(why) = context_reading::schedule_compact(&block_id, agentmux_common::time::now_ms_u64()) {
        return refused(&why);
    }
    let focus_note = (message == "/compact" && req.focus.as_deref().is_some_and(|f| !f.trim().is_empty()))
        .then_some("this harness takes no focus: it compacts with its own prompt");
    tracing::info!(block_id = %block_id, provider = %provider, tokens = context_reading::tokens_now(&block_id), focus_chars = req.focus.as_deref().map_or(0, str::len), "self-compaction scheduled");
    tokio::spawn(compact_when_turn_ends(state, block_id, message, container, true));
    Json(json!({ "status": "scheduled", "runs": "when your current turn ends", "note": focus_note })).into_response()
}

/// The most handoff text a fresh session carries.
pub(crate) const HANDOFF_MAX_CHARS: usize = 4_000;
/// The longest a fresh session waits for the old CLI to exit.
const EXIT_WAIT: Duration = Duration::from_secs(30);

/// `POST /api/v1/agent/self/fresh`: `scheduled` (when the caller's turn ends,
/// its session ends and a new one starts with the handoff) or `refused`.
/// `focus` carries the handoff here.
pub(crate) async fn handle_fresh_self(
    State(state): State<AppState>,
    caller: Option<Extension<Caller>>,
    Json(req): Json<SelfContextRequest>,
) -> Response {
    let Some(block_id) = crate::server::actor::own_pane_by_token(&state.mstore, caller.as_deref(), req.agent.trim()) else {
        return no_pane();
    };
    let refused = |why: &str| Json(json!({ "status": "refused", "reason": why })).into_response();
    let handoff = req.focus.as_deref().unwrap_or_default().trim().to_string();
    if handoff.is_empty() {
        return refused("a handoff is required: what your next session must know");
    }
    if handoff.chars().count() > HANDOFF_MAX_CHARS {
        return refused("the handoff is over 4,000 characters: shorten it, with the next step in it");
    }
    let Some((provider, container)) = provider_of(&state, &block_id) else {
        return refused("the pane can't be read");
    };
    if let Err(why) = fresh_supported(&provider, container) {
        return refused(why);
    }
    if let Err(why) = context_reading::schedule_compact(&block_id, agentmux_common::time::now_ms_u64()) {
        return refused(&why);
    }
    tracing::info!(block_id = %block_id, provider = %provider, handoff_chars = handoff.len(), "fresh session scheduled");
    tokio::spawn(fresh_when_turn_ends(AgentTurnDeps::from_state(&state), block_id, handoff_message(&provider, &handoff), None));
    Json(json!({ "status": "scheduled", "runs": "when your current turn ends" })).into_response()
}

/// Where an agent of the harness `provider` finds the conversation it had before: search_history is named only to one whose
/// conversations it reads.
fn where_the_earlier_conversation_is(provider: &str) -> &'static str {
    if crate::backend::history::reads_harness(provider) {
        "it is in your record (Agents search_history finds it)"
    } else {
        "your harness keeps it, and Agents search_history does not read that harness, so it can't tell you what you did there"
    }
}

/// The new session's first message from AgentMux: the agent's own handoff and
/// a pointer to the old session. Nothing else of the conversation comes with it.
pub(crate) fn handoff_message(provider: &str, handoff: &str) -> String {
    let earlier = where_the_earlier_conversation_is(provider);
    format!(
        "[AgentMux] This is the fresh session you asked for. Nothing of the previous conversation is in your \
         context; {earlier}. Your handoff:\n\n{handoff}"
    )
}

/// The first message of the fresh session a model change starts (`agent.model.switch` and `Agents update` with
/// `fresh`): where the agent was moved to, that the earlier conversation is in its record and not in its context, and
/// what the caller said its next session must know (none: where to look for what it was doing).
pub(crate) fn switch_message(harness: &str, place: &str, handoff: &str) -> String {
    let earlier = where_the_earlier_conversation_is(harness);
    let said = match handoff.trim() {
        "" => "Read your task list (Tasks list) and your last status to see what you were doing, then carry on.",
        h => h,
    };
    format!(
        "[AgentMux] You were moved to {place} and this is a fresh session: nothing of the earlier conversation is in your \
         context, because a model that did not write a long conversation can read it badly. Where it is: {earlier}.\n\n{said}"
    )
}

/// `first_message`, naming the session it replaces when the harness had one, so a person can take it back from the harness.
fn with_previous_session(first_message: String, old: Option<&str>) -> String {
    match old {
        Some(id) => format!("{first_message}\n\n(The session before this one had the harness's session id {id}.)"),
        None => first_message,
    }
}

/// Why the pane of a model change can't start a fresh session, or nothing: the test `Agents fresh` applies to its own pane.
pub(crate) fn fresh_refusal(state: &AppState, block_id: &str) -> Result<(), &'static str> {
    let (provider, container) = provider_of(state, block_id).ok_or("the pane can't be read")?;
    fresh_supported(&provider, container)
}

/// Start `block_id`'s fresh session after a model change: when its turn ends its session ends, and `first_message`
/// starts the new one on the model the agent is set to now. `false` when there is no async runtime to run it on.
pub(crate) fn start_fresh_after_switch(state: &AppState, block_id: &str, first_message: String) -> bool {
    let Ok(runtime) = tokio::runtime::Handle::try_current() else {
        return false;
    };
    runtime.spawn(fresh_when_turn_ends(AgentTurnDeps::from_state(state), block_id.to_string(), first_message, None));
    true
}

/// The first message of the session a person's `/new` or `/reset` starts in a Hermes pane.
const NEW_SESSION_MESSAGE: &str = "[AgentMux] The person typed /new: this is a new session. Nothing of the earlier conversation \
     is in your context. Your earlier sessions are kept in your Hermes home, and session_search finds them. Say in one line \
     that you are ready, and wait for what they ask.";

/// Whether `message`, typed by the person into `block_id`'s pane, asks for a new session: `/new` or `/reset` alone, in a
/// Hermes pane. Hermes would take `/reset` itself and clear its history inside the one session it keeps, and `/new` it does
/// not know and passes to the model as text; a new session leaves the old one in its `state.db`, where `session_search` reads it.
pub(crate) fn asks_for_new_session(mstore: &crate::backend::storage::store::Store, block_id: &str, message: &str) -> bool {
    let command = message.trim().to_ascii_lowercase();
    if command != "/new" && command != "/reset" {
        return false;
    }
    let Some(block) = mstore.get::<crate::backend::obj::Block>(block_id).ok().flatten() else {
        return false;
    };
    let raw = crate::backend::obj::meta_get_string(&block.meta, "agentProvider", "");
    crate::backend::providers::resolve_provider_alias(&raw) == "hermes"
}

/// Start the new session `/new` asks for: when the pane's turn ends its session ends, and a first message from AgentMux
/// (answered to the person's own message) starts the next; when the session cannot be ended, what the person typed is delivered
/// as typed. `false` when there is no async runtime to run it on.
pub(crate) fn start_new_session_for_person(deps: &AgentTurnDeps, block_id: &str, typed: TypedNew) -> bool {
    let Ok(runtime) = tokio::runtime::Handle::try_current() else {
        return false;
    };
    runtime.spawn(fresh_when_turn_ends(deps.clone(), block_id.to_string(), NEW_SESSION_MESSAGE.to_string(), Some(typed)));
    true
}

/// Tries a fresh session makes when a message queued behind the turn starts
/// the next one before the old session can be ended.
const FRESH_ATTEMPTS: usize = 5;
/// Held for the agent's next turn when its fresh session couldn't start.
const FRESH_FAILED_NOTE_KEY: &str = "fresh-failed";
/// What `start_fresh_session` says when the turn hasn't ended, or the CLI is
/// already being stopped: the two it is worth trying again after.
const TURN_RUNNING: &str = "a turn is running";
const STOP_PENDING: &str = "the agent's process is already stopping or restarting";

/// How long a fresh session waits for a restart already under way to finish before it gives up.
const RESTART_WAIT: Duration = Duration::from_secs(120);

/// Whether a refused end of session is tried again. A turn that started in between gets `FRESH_ATTEMPTS` tries; a restart
/// under way is waited for up to `RESTART_WAIT` from the first time it is seen (not from the start of the task, which
/// includes the wait for the turn), since it is over in seconds and does not count as a try.
fn tries_again(why: &str, turn_tries: &mut usize, restart_since: &mut Option<tokio::time::Instant>, now: tokio::time::Instant) -> bool {
    match why {
        TURN_RUNNING => {
            *turn_tries += 1;
            *turn_tries < FRESH_ATTEMPTS
        }
        STOP_PENDING => now.duration_since(*restart_since.get_or_insert(now)) < RESTART_WAIT,
        _ => false,
    }
}

/// End `block_id`'s provider session, so the next message starts a new one. An ACP agent's old session id comes back, so
/// the new session's first message can name it.
fn end_session(block_id: &str) -> Result<Option<String>, &'static str> {
    use crate::backend::blockcontroller::acp::AcpController;
    use crate::backend::blockcontroller::msp::MspController;
    use crate::backend::blockcontroller::persistent::PersistentSubprocessController;
    use crate::backend::blockcontroller::subprocess::SubprocessController;
    let ctrl = crate::backend::blockcontroller::get_controller(block_id).ok_or("no controller for the pane")?;
    // An ACP pane: the process ends and its saved session id is forgotten, so the handoff opens a new session.
    if let Some(acp) = ctrl.as_any().downcast_ref::<AcpController>() {
        return acp.start_fresh_session();
    }
    // A Muse pane: the process ends and its saved session id is forgotten, as for an ACP one.
    if let Some(muse) = ctrl.as_any().downcast_ref::<MspController>() {
        return muse.start_fresh_session();
    }
    // A Codex or Gemini pane: one process per turn, so ending the thread is forgetting its id.
    if let Some(codex) = ctrl.as_any().downcast_ref::<SubprocessController>() {
        return codex.start_fresh_session().map(|_| None);
    }
    let p = ctrl.as_any().downcast_ref::<PersistentSubprocessController>().ok_or("the agent's controller can't start fresh")?;
    context_reading::mark_fresh_by_choice(block_id);
    p.start_fresh_session().map(|_| None).inspect_err(|_| {
        context_reading::take_fresh_by_choice(block_id);
    })
}

/// Wait for the turn to end, end the session, then send `first_message` as
/// AgentMux's own turn, which starts the new session.
/// What the person typed when a `/new` starts the fresh session: its message id, and its text, which is delivered as
/// typed (as it was before `/new` meant anything) when the session cannot be ended.
pub(crate) struct TypedNew {
    pub(crate) message_id: Option<String>,
    pub(crate) text: String,
}

async fn fresh_when_turn_ends(deps: AgentTurnDeps, block_id: String, first_message: String, typed: Option<TypedNew>) {
    let mut ended: Result<Option<String>, &str> = Err("the turn didn't end within 30 minutes");
    let (mut turn_tries, mut restart_since) = (0, None);
    // A message queued behind the turn can start the next one between the wait
    // and the stop: wait again, a few times, before giving up. A restart already
    // under way (a model change's own) is waited out: its replacement resumes
    // the old session, and only ending that one makes the next message new.
    loop {
        if !wait_for_turn_end(&block_id).await {
            break;
        }
        ended = end_session(&block_id);
        if !ended.as_ref().err().is_some_and(|why| tries_again(why, &mut turn_tries, &mut restart_since, tokio::time::Instant::now())) {
            break;
        }
        tokio::time::sleep(TURN_END_POLL).await;
    }
    if let (Err(why), Some(typed)) = (&ended, &typed) {
        // The person's own message is not lost: it goes the way it did before `/new` started a session.
        tracing::warn!(block_id = %block_id, reason = *why, "new session given up: the typed message is delivered as typed");
        context_reading::fresh_sent(&block_id, false);
        let sent = crate::server::agent_handlers::run_agent_turn(
            &deps,
            block_id.clone(),
            typed.text.clone(),
            typed.message_id.clone(),
            crate::server::agent_handlers::TurnRegistration::Register,
            crate::backend::message_origin::MessageOrigin::user(),
            Vec::new(),
        )
        .await;
        if let Err(e) = sent {
            tracing::warn!(block_id = %block_id, error = %e, "the typed /new could not be delivered");
        }
        return;
    }
    if let Err(why) = &ended {
        tracing::warn!(block_id = %block_id, reason = *why, "fresh session given up");
        context_reading::fresh_sent(&block_id, false);
        crate::backend::reactive::held_notes::hold(
            &block_id,
            FRESH_FAILED_NOTE_KEY,
            &format!("[AgentMux] Your fresh session did not start ({why}); this session continues. Call Agents fresh again when you want it."),
        );
        return;
    }
    let old_session = ended.ok().flatten();
    if let Some(old) = &old_session {
        tracing::info!(block_id = %block_id, old_session = %old, "fresh session: the old session ended, the next message opens a new one");
    }
    let first_message = with_previous_session(first_message, old_session.as_deref());
    // The old CLI exits before the handoff spawns the new one.
    let deadline = tokio::time::Instant::now() + EXIT_WAIT;
    while crate::backend::blockcontroller::get_block_controller_status(&block_id)
        .is_some_and(|s| s.shellprocstatus == crate::backend::blockcontroller::STATUS_RUNNING)
        && tokio::time::Instant::now() < deadline
    {
        tokio::time::sleep(TURN_END_POLL).await;
    }
    let outcome = crate::server::agent_handlers::run_agent_turn(
        &deps,
        block_id.clone(),
        first_message,
        typed.and_then(|t| t.message_id),
        crate::server::agent_handlers::TurnRegistration::Register,
        crate::backend::message_origin::MessageOrigin::system(),
        Vec::new(),
    )
    .await;
    context_reading::fresh_sent(&block_id, outcome.is_ok());
    match outcome {
        Ok(()) => tracing::info!(block_id = %block_id, "fresh session started"),
        Err(e) => tracing::warn!(block_id = %block_id, error = %e, "fresh session's handoff could not be sent"),
    }
}

/// Wait until `block_id` has no turn running; `false` after [`TURN_END_WAIT`].
async fn wait_for_turn_end(block_id: &str) -> bool {
    let deadline = tokio::time::Instant::now() + TURN_END_WAIT;
    while crate::backend::blockcontroller::get_block_controller_status(block_id).is_some_and(|s| s.turn_active) {
        if tokio::time::Instant::now() >= deadline {
            return false;
        }
        tokio::time::sleep(TURN_END_POLL).await;
    }
    true
}

/// What every `/compact` with text that AgentMux sends says first. A summarizer otherwise reads the text as the person's
/// own instruction: the turn looks like a command they typed. It names the person's headers without the bracket against the
/// word: the sentence is sent as written, but an agent that quotes it in a message would have headers written that way
/// marked as quoted (`neutralize_markers`), turning it around for whoever reads the quote.
const SCHEDULED_COMPACT_NOTE: &str = "Scheduled by AgentMux, not typed by the person. The person's words are only those in messages whose first line is a header in square brackets that begins USER:FROM=user or BROADCAST:FROM=user.";
/// What stands before the focus: whose words it is.
const FOCUS_LEAD: &str = "The agent's own note on what to keep:";

/// `/compact` with [`SCHEDULED_COMPACT_NOTE`] and the focus, the focus trimmed to [`FOCUS_MAX_CHARS`] and to one
/// paragraph's worth of whitespace. Only for a harness whose command takes text; the others get `/compact` alone.
pub(crate) fn compact_message(focus: Option<&str>) -> String {
    let focus: String = focus.unwrap_or_default().split_whitespace().collect::<Vec<_>>().join(" ").chars().take(FOCUS_MAX_CHARS).collect();
    if focus.is_empty() { format!("/compact {SCHEDULED_COMPACT_NOTE}") } else { format!("/compact {SCHEDULED_COMPACT_NOTE} {FOCUS_LEAD} {focus}") }
}

/// srv's own compaction of a route agent whose context is far over its budget: the compaction `Agents compact` schedules,
/// without a focus (the harness's summarizer decides what to keep). `Err(why)` when it can't be sent now.
pub(crate) fn compact_for_backstop(state: &AppState, block_id: &str) -> Result<(), String> {
    let (provider, container) = provider_of(state, block_id).ok_or("the pane can't be read")?;
    let message = compact_request(&provider, container, None)?;
    context_reading::schedule_compact(block_id, agentmux_common::time::now_ms_u64())?;
    tokio::runtime::Handle::current().spawn(compact_when_turn_ends(state.clone(), block_id.to_string(), message, container, false));
    Ok(())
}

/// Whether an ACP or Muse agent's refusal of `/compact` is one a short wait can cure: a turn that started in the gap, or a
/// session that is not open yet.
fn waits_to_retry(refusal: &str) -> bool {
    use crate::backend::blockcontroller::acp::{SESSION_NOT_OPEN, TURN_RUNNING};
    refusal.contains(TURN_RUNNING) || refusal.contains(SESSION_NOT_OPEN)
}

/// Send `message` as AgentMux's own turn once `block_id`'s turn has ended. A container agent's turn is not waited for: it
/// runs one turn at a time from a queue, and the compaction is placed at the head of that queue, so it starts the moment
/// the turn in flight ends and ahead of the messages already waiting. Waiting for a moment with no turn running could
/// take as long as the queue stays full, and the compaction would then go behind it (the queue is never empty for a busy
/// agent: the next waiting message starts the moment a turn ends).
///
/// `by_agent`: the agent asked for it (`Agents compact`), not srv's backstop: only then is the pane marked
/// ([`AGENT_COMPACT_META_KEY`]), and the mark comes off again on every way out that sent nothing.
async fn compact_when_turn_ends(state: AppState, block_id: String, message: String, container: bool, by_agent: bool) {
    let deps = crate::server::agent_handlers::AgentTurnDeps::from_state(&state);
    let acp = crate::backend::blockcontroller::get_controller(&block_id)
        .is_some_and(|c| c.as_any().is::<crate::backend::blockcontroller::acp::AcpController>() || c.as_any().is::<crate::backend::blockcontroller::msp::MspController>());
    let mut outcome = Err(TURN_RUNNING.to_string());
    // A message that starts the next turn between the wait and the send makes an ACP harness refuse `/compact` (it takes
    // it only between turns): wait again, a few times, before giving up.
    for _ in 0..FRESH_ATTEMPTS {
        if !container && !wait_for_turn_end(&block_id).await {
            tracing::warn!(block_id = %block_id, "self-compaction given up: the turn didn't end within 30 minutes");
            if by_agent {
                clear_agent_compaction_mark(&state, &block_id);
            }
            context_reading::compact_sent(&block_id, false);
            return;
        }
        // Before the send, so the pane has it by the time the boundary arrives (the hover names the agent as the cause).
        if by_agent {
            crate::server::spend_watch::set_meta(&state, &block_id, AGENT_COMPACT_META_KEY, agent_compaction_marker(agentmux_common::time::now_ms()));
        }
        if acp {
            context_reading::begin_acp_compaction(&block_id);
        }
        outcome = crate::server::agent_handlers::run_agent_turn(
            &deps,
            block_id.clone(),
            message.clone(),
            None,
            crate::server::agent_handlers::TurnRegistration::Register,
            crate::backend::message_origin::MessageOrigin::system(),
            Vec::new(),
        )
        .await;
        if acp && outcome.is_err() {
            context_reading::cancel_acp_compaction(&block_id);
        }
        let refused = outcome.as_ref().err().map(ToString::to_string).unwrap_or_default();
        if !(acp && waits_to_retry(&refused)) {
            break;
        }
        // Before the session opens there is no turn to wait for: give it a moment.
        tokio::time::sleep(SESSION_WAIT).await;
    }
    if by_agent && outcome.is_err() {
        clear_agent_compaction_mark(&state, &block_id);
    }
    context_reading::compact_sent(&block_id, outcome.is_ok());
    match outcome {
        Ok(()) => tracing::info!(block_id = %block_id, tokens = context_reading::tokens_now(&block_id), "self-compaction sent"),
        Err(e) => {
            tracing::warn!(block_id = %block_id, error = %e, "self-compaction could not be sent");
            if acp {
                let note = format!("[AgentMux] The compaction could not be sent ({e}). Your context is unchanged; Agents fresh starts a new session.");
                crate::backend::reactive::held_notes::hold(&block_id, context_reading::COMPACTION_NOTE_KEY, &note);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_agent_scheduled_compaction_is_marked_on_the_pane_with_the_time_it_was_sent() {
        assert_eq!(AGENT_COMPACT_META_KEY, "agent:compact_by_agent");
        assert_eq!(agent_compaction_marker(1_796_450_000_000), json!({ "at": 1_796_450_000_000_i64 }));
    }

    #[test]
    fn a_compaction_refused_for_a_running_turn_or_a_session_not_yet_open_is_tried_again() {
        assert!(waits_to_retry("a turn is running"));
        assert!(waits_to_retry("the agent's session is not open yet"));
        assert!(!waits_to_retry("the agent couldn't open a session"));
        assert!(!waits_to_retry(""));
    }

    #[test]
    fn a_fresh_session_waits_out_a_restart_under_way_and_gives_a_started_turn_a_few_tries() {
        let (mut tries, mut since) = (0, None);
        let start = tokio::time::Instant::now();
        // A restart is not a try: it is waited for, counted from the first time it is seen.
        assert!(tries_again(STOP_PENDING, &mut tries, &mut since, start));
        assert!(tries_again(STOP_PENDING, &mut tries, &mut since, start + RESTART_WAIT - Duration::from_secs(1)));
        assert_eq!(tries, 0);
        assert!(!tries_again(STOP_PENDING, &mut tries, &mut since, start + RESTART_WAIT));
        // A turn that started in between is tried again, up to FRESH_ATTEMPTS in all.
        for _ in 1..FRESH_ATTEMPTS {
            assert!(tries_again(TURN_RUNNING, &mut tries, &mut since, start));
        }
        assert!(!tries_again(TURN_RUNNING, &mut tries, &mut since, start));
        // Any other refusal ends it at once.
        assert!(!tries_again("no controller for the pane", &mut 0, &mut None, start));
    }

    #[test]
    fn the_first_message_names_the_session_it_replaces() {
        assert_eq!(with_previous_session("hello".to_string(), None), "hello");
        let m = with_previous_session("hello".to_string(), Some("sess-42"));
        assert!(m.starts_with("hello") && m.contains("session id sess-42"), "{m}");
    }

    #[test]
    fn a_pane_without_an_acp_controller_gets_the_settings_own_hint_rules() {
        assert_eq!(hint_kind("no-such-block"), context_reading::HintFor::NATIVE);
    }

    #[test]
    fn the_handoff_is_the_new_sessions_first_message_from_agentmux() {
        let m = handoff_message("claude", "Task #1791: PR 3 open as #5410; next: wait for review.");
        assert!(m.starts_with("[AgentMux] This is the fresh session you asked for."));
        assert!(m.contains("search_history"), "it points at the old session");
        assert!(m.ends_with("Task #1791: PR 3 open as #5410; next: wait for review."));
    }

    #[test]
    fn a_fresh_session_is_sent_to_search_history_only_when_that_reads_its_harness() {
        for (harness, finds) in [("claude", true), ("codex", false), ("gemini", false), ("hermes", false)] {
            for m in [handoff_message(harness, "next: #1"), switch_message(harness, "a model", "next: #1")] {
                assert_eq!(m.contains("search_history finds it"), finds, "{harness}: {m}");
                assert_eq!(m.contains("search_history does not read"), !finds, "{harness}: {m}");
                assert!(m.ends_with("next: #1"), "{m}");
            }
        }
    }

    #[test]
    fn a_claude_agent_compacts_in_a_container_as_on_the_host() {
        assert_eq!(compact_request("claude", true, None), Ok(compact_message(None)));
        assert_eq!(compact_request("claude", true, Some("keep: PR #1")), compact_request("claude", false, Some("keep: PR #1")));
        assert_eq!(compact_request("codex", false, None), Ok("/compact".to_string()));
        assert!(compact_request("codex", true, None).is_err_and(|why| why.contains("container")));
        assert!(compact_request("copilot", false, None).is_err_and(|why| why.contains("Agents fresh")), "an ACP harness is told what to do instead");
        assert!(compact_request("dsh", false, None).is_err_and(|why| why.contains("no compaction AgentMux can start")));
        assert!(compact_request("nonesuch", false, None).is_err_and(|why| why.contains("only Claude and Codex")));
        assert!(compact_request("gemini", false, None).is_err_and(|why| why.contains("/compress") && why.contains("Agents fresh")), "Gemini is told why and what to do instead");
        assert_eq!(compact_request("muse", false, Some("keep: PR #1")), Ok("/compact".to_string()), "Muse compacts with its own command, which takes no focus");
        assert!(compact_request("muse", true, None).is_err(), "not in a container");
    }

    #[test]
    fn gemini_and_muse_start_fresh_on_the_host_and_not_in_a_container() {
        for provider in ["gemini", "muse"] {
            assert_eq!(fresh_supported(provider, false), Ok(()), "{provider}");
            assert!(fresh_supported(provider, true).is_err_and(|why| why.contains("containers")), "{provider}");
        }
    }

    #[test]
    fn fresh_is_offered_to_claude_codex_and_every_acp_harness_and_in_a_container_to_claude_and_codex() {
        for provider in ["claude", "codex", "dsh", "copilot"] {
            assert_eq!(fresh_supported(provider, false), Ok(()), "{provider}");
        }
        for provider in ["claude", "codex"] {
            assert_eq!(fresh_supported(provider, true), Ok(()), "a container's {provider} agent starts fresh as a host's does");
        }
        assert!(fresh_supported("copilot", true).is_err_and(|why| why.contains("containers") && why.contains("Claude, Codex")), "copilot");
        for provider in ["hermes", "opencode", "pi", "grok", "dsh"] {
            assert_eq!(fresh_supported(provider, true), Ok(()), "a container's {provider} agent starts a new ACP session");
        }
        assert!(fresh_supported("nonesuch", false).is_err_and(|why| why.contains("ACP")));
    }

    #[test]
    fn new_and_reset_start_a_new_session_in_a_hermes_pane_only() {
        let store = crate::backend::storage::store::Store::open_in_memory().unwrap();
        let pane = |oid: &str, provider: &str| {
            let mut meta = crate::backend::obj::MetaMapType::new();
            meta.insert("agentProvider".to_string(), json!(provider));
            let mut block = crate::backend::obj::Block { oid: oid.to_string(), parentoref: String::new(), version: 1, runtimeopts: None, stickers: None, meta, subblockids: None };
            store.insert(&mut block).unwrap();
        };
        pane("11111111-1111-1111-1111-111111111111", "hermes");
        pane("22222222-2222-2222-2222-222222222222", "claude");
        let (hermes, claude) = ("11111111-1111-1111-1111-111111111111", "22222222-2222-2222-2222-222222222222");
        for typed in ["/new", "/reset", "  /NEW \n"] {
            assert!(asks_for_new_session(&store, hermes, typed), "{typed:?}");
            assert!(!asks_for_new_session(&store, claude, typed), "another harness keeps its own commands: {typed:?}");
        }
        for typed in ["/new thing", "new", "/reset all", "please /new", "/help"] {
            assert!(!asks_for_new_session(&store, hermes, typed), "{typed:?}");
        }
        assert!(!asks_for_new_session(&store, "no-such-pane", "/new"));
    }

    #[test]
    fn the_focus_rides_after_compact_on_one_line_within_its_limit() {
        let m = compact_message(Some("keep: PR #5401\n\nthe failing test"));
        assert!(m.ends_with(" keep: PR #5401 the failing test") && !m.contains('\n'), "{m}");
        let long = compact_message(Some(&"x".repeat(FOCUS_MAX_CHARS + 50)));
        assert!(long.ends_with(&format!(" {}", "x".repeat(FOCUS_MAX_CHARS))), "{long}");
    }

    #[test]
    fn a_compaction_agentmux_sends_says_the_person_did_not_type_it() {
        for message in [compact_message(None), compact_message(Some("   ")), compact_message(Some("keep: PR #5401"))] {
            assert!(message.starts_with("/compact "), "the harness still reads it as its command: {message}");
            assert!(message.contains("not typed by the person"), "{message}");
            assert!(message.contains("USER:FROM=user or BROADCAST:FROM=user"), "{message}");
            // It reaches the agent as written: nothing in it is taken for a marker and rewritten.
            assert_eq!(crate::backend::reactive::sanitize::neutralize_markers(&message), message);
        }
        let with_focus = compact_message(Some("keep: PR #5401"));
        assert!(with_focus.ends_with("The agent's own note on what to keep: keep: PR #5401"), "{with_focus}");
        assert!(!compact_message(None).contains("agent's own note"), "without a focus there is no note to name");
        // A harness that takes no text still gets its command alone.
        assert_eq!(compact_request("codex", false, Some("keep: PR #5401")), Ok("/compact".to_string()));
    }
}
