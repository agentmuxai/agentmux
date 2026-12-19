// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! An agent's browser pane asking the human for something: a hand-off
//! (sign in, a CAPTCHA, anything the agent mustn't do) or approval of a
//! committing action (submit, send, pay, delete)
//! (docs/specs/SPEC_AGENT_DRIVEN_BROWSER_PANES_2026_10_07.md §5.2, §5.4).
//!
//! The request is shown as a banner in the pane through the block's
//! `browser:attention` meta key. The human's answer comes back only through
//! the CEF host (`/api/v1/host/browser_attention`, authenticated with the
//! host's IPC token, which agents never see): an agent can't answer its own
//! request, even though it holds the instance auth key every other route
//! trusts.
//!
//! A pane's slot has two levels (REPORT_BROWSER_PANE_BLANK_AFTER_BLOCKED_SIGN_IN_REDIRECT_RCA_2026_10_16.md
//! §6.1): below, one hand-off, approval, auto-approve question or page
//! dialog; above it, one question or notice about a navigation the pane
//! stopped. A sign-in redirect during a hand-off is asked about over the
//! hand-off, whose banner returns when it's answered.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use serde_json::{json, Value};
use tokio::sync::oneshot;

use crate::server::AppState;

/// Block meta key the browser pane's banner reads.
pub(crate) const ATTENTION_META_KEY: &str = "browser:attention";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    Handoff,
    Approval,
    /// The page tried to leave the sites the pane is limited to
    /// (SPEC_BROWSER_PANE_ALLOWED_ORIGINS_2026_10_09.md §4). No longer raised: such a page now goes
    /// ahead and the agent is told (`browser_allowlist::went_ahead`).
    Navigation,
    /// The agent asks to act without asking for a while
    /// (SPEC_BROWSER_PANE_BYPASS_2026_10_16.md §6).
    Bypass,
    /// The page's own confirm box (a "Leave site?" is never asked: it is answered Leave)
    /// (SPEC_BROWSER_PANE_NATIVE_DIALOGS_2026_10_17.md §5).
    Dialog,
    /// The agent typed a line in a web terminal and the person's grant says to
    /// ask before Enter (SPEC_BROWSER_WEB_TERMINAL_TYPING_2026_10_23.md §4.4).
    Line,
    /// An agent that did not open the pane asks to drive it
    /// (SPEC_BROWSER_RETAKE_AND_COMMANDEER_2026_11_04.md §2.3).
    Take,
    /// Why a navigation the pane stopped didn't load. Nothing waits on it:
    /// it doesn't pause the agent's tools or time out.
    Notice,
}

impl Kind {
    fn as_str(self) -> &'static str {
        match self {
            Kind::Handoff => "handoff",
            Kind::Approval => "approval",
            Kind::Navigation => "navigation",
            Kind::Bypass => "bypass",
            Kind::Dialog => "dialog",
            Kind::Line => "line",
            Kind::Take => "take",
            Kind::Notice => "notice",
        }
    }

    /// The slot's upper level: about a navigation the pane stopped, shown
    /// over whatever the pane already waits on.
    fn on_top(self) -> bool {
        matches!(self, Kind::Navigation | Kind::Notice)
    }

    /// Why the agent's tools on `pane` are refused while a request of this
    /// kind is up.
    pub(crate) fn tools_paused(self, pane: &str) -> String {
        let why = match self {
            Kind::Handoff => format!("the user is working in pane {pane:?} (your Browser handoff)"),
            Kind::Approval => format!("pane {pane:?} is waiting for the user to approve your click"),
            Kind::Navigation => format!(
                "the page in pane {pane:?} tried to leave its allowed_origins and the user is being asked whether to allow it"
            ),
            Kind::Bypass => format!("pane {pane:?} is asking the user whether to auto-approve your clicks"),
            Kind::Dialog => format!(
                "the page in pane {pane:?} is showing its own question (a confirm or \"Leave site?\" box) and the user is being asked to answer it"
            ),
            Kind::Line => format!("pane {pane:?} is showing the user the terminal line you typed and waiting for Run it or Don't run"),
            Kind::Take => format!("pane {pane:?} is asking the user whether another agent may drive it"),
            // Never pauses anything (`waiting_on_user`); named for completeness.
            Kind::Notice => format!("pane {pane:?} is showing the user why a navigation stopped"),
        };
        let until = if self == Kind::Handoff { "they click Done or Cancel" } else { "they answer" };
        format!("{why}; your tools on it are paused until {until}")
    }
}

/// The human's answer, or the lack of one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Answer {
    /// Done (hand-off) or Approve (approval).
    Yes,
    /// Approve, and keep it: the person answered an auto-approve request with
    /// "Always for this agent on this site", which writes a standing row
    /// (`browser_standing`). Only that request takes it ([`resolve`]).
    YesAlways,
    /// Allow, but ask about each terminal line: the person answered an
    /// auto-approve request that asked for the terminal with its stricter form.
    /// Only that request takes it ([`resolve`]).
    YesAsking,
    Cancelled,
    TimedOut,
}

impl Answer {
    pub(crate) fn parse(decision: &str) -> Option<Answer> {
        match decision {
            "done" | "approve" => Some(Answer::Yes),
            "approve_always" => Some(Answer::YesAlways),
            "approve_ask" => Some(Answer::YesAsking),
            "cancel" => Some(Answer::Cancelled),
            _ => None,
        }
    }
}

/// How a hand-off's Done was given: seconds since its card appeared, and whether the page had changed
/// (SPEC_PROMPT_CARDS_COLOURED_BY_TYPE_2026_12_15.md §4). srv holds nothing of its own about the page: these are
/// the host's facts, relayed with the answer, so the agent can tell a real hand-off from a reflex click.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct HandoffFacts {
    pub(crate) seconds: u64,
    pub(crate) changed: bool,
}

/// How a request ended: the human's answer, or the lack of one, and whether the agent that asked took the
/// request back itself ([`withdraw`]). Both are written in the one step that settles the request, so whoever
/// waits on it reads who ended it from the answer, not from a table kept somewhere else. A hand-off's Done
/// also carries [`HandoffFacts`] when the host relayed them; every other ending leaves it `None`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Settled {
    pub(crate) answer: Answer,
    pub(crate) by_agent: bool,
    pub(crate) handoff: Option<HandoffFacts>,
}

impl From<Answer> for Settled {
    fn from(answer: Answer) -> Settled {
        Settled { answer, by_agent: false, handoff: None }
    }
}

/// Why a request couldn't be put up. Callers handle each: a busy slot must
/// never turn into silence (RCA §7.2).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum AskError {
    /// The pane's slot for this kind is taken, by a request of `kind`.
    Busy { kind: Kind },
    /// The banner couldn't be written to the pane.
    NotShown(String),
}

impl std::fmt::Display for AskError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            AskError::Busy { kind } => write!(f, "this pane is already waiting for the user (its pending request: {})", kind.as_str()),
            AskError::NotShown(e) => write!(f, "couldn't show the request in the pane: {e}"),
        }
    }
}

impl AskError {
    /// What a route answers the agent with: wait and retry, or a fault.
    pub(crate) fn status(&self) -> axum::http::StatusCode {
        match self {
            AskError::Busy { .. } => axum::http::StatusCode::CONFLICT,
            AskError::NotShown(_) => axum::http::StatusCode::INTERNAL_SERVER_ERROR,
        }
    }
}

struct Pending {
    block_id: String,
    kind: Kind,
    /// Taken by the first answer. The entry itself stays until the asker's
    /// [`Waiting`] is dropped, so the pane stays locked until it's done.
    tx: Option<oneshot::Sender<Settled>>,
    /// The banner it shows, kept so it can come back when a question shown
    /// over it is answered.
    banner: Value,
    /// Arrival order: on one level, the newest request shows.
    seq: u64,
}

fn pending() -> &'static Mutex<HashMap<String, Pending>> {
    static P: OnceLock<Mutex<HashMap<String, Pending>>> = OnceLock::new();
    P.get_or_init(Default::default)
}

fn next_seq() -> u64 {
    static SEQ: AtomicU64 = AtomicU64::new(0);
    SEQ.fetch_add(1, Ordering::Relaxed)
}

/// What `block_id` is waiting on the human for, if anything. While it
/// waits, the agent's tools on that pane are refused: during a hand-off so
/// it can't watch what the human types (§5.2), during an approval so it
/// can't change the form the human is reading (§5.4). A notice holds
/// nothing. With a question over another request, the one under it is named:
/// it holds the pane longest.
pub(crate) fn waiting_on_user(block_id: &str) -> Option<Kind> {
    pending()
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .values()
        .filter(|p| p.block_id == block_id && p.kind != Kind::Notice)
        .min_by_key(|p| p.kind.on_top())
        .map(|p| p.kind)
}

/// The panes with a request of `kind` up.
pub(crate) fn asking(kind: Kind) -> Vec<String> {
    pending()
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .values()
        .filter(|p| p.kind == kind)
        .map(|p| p.block_id.clone())
        .collect()
}

/// Resolve request `id` on `block_id` with the human's answer. Called only
/// by the host-authenticated route. `handoff` is how a hand-off's Done was
/// given, when the host relayed it; it is kept only on a hand-off's Done.
pub(crate) fn resolve(id: &str, block_id: &str, answer: Answer, handoff: Option<HandoffFacts>) -> Result<(), String> {
    settle(id, block_id, Settled { answer, by_agent: false, handoff })
}

/// The agent that asked takes request `id` on `block_id` back: it ends as Cancelled, marked as the agent's own
/// doing ([`Settled::by_agent`]) in the same step that takes the answer, so a person's Cancel that got there
/// first is never read as the agent's, and the other way round. Fails like [`resolve`] when the request is
/// already answered.
pub(crate) fn withdraw(id: &str, block_id: &str) -> Result<(), String> {
    settle(id, block_id, Settled { answer: Answer::Cancelled, by_agent: true, handoff: None })
}

fn settle(id: &str, block_id: &str, settled: Settled) -> Result<(), String> {
    let answer = settled.answer;
    let mut map = pending().lock().unwrap_or_else(|p| p.into_inner());
    let tx = match map.get_mut(id) {
        Some(p) if p.block_id == block_id && settled.handoff.is_some() && !(p.kind == Kind::Handoff && answer == Answer::Yes) => {
            return Err("only a hand-off's Done carries how it was given".to_string());
        }
        Some(p) if p.block_id == block_id && answer == Answer::YesAlways && p.kind != Kind::Bypass => {
            return Err("only an auto-approve request can be answered with Always".to_string());
        }
        Some(p) if p.block_id == block_id && answer == Answer::YesAsking && p.kind != Kind::Bypass => {
            return Err("only an auto-approve request can be answered with Allow, asking for each line".to_string());
        }
        Some(p) if p.block_id == block_id => p.tx.take(),
        Some(_) => return Err("that request belongs to another pane".to_string()),
        None => return Err("no such request (it may have timed out)".to_string()),
    };
    let Some(tx) = tx else {
        return Err("that request was already answered".to_string());
    };
    let _ = tx.send(settled);
    Ok(())
}

/// Answer every request waiting on `block_id` with Cancelled: the user took
/// the pane over, which ends whatever the agent was waiting for there.
pub(crate) fn cancel_for(block_id: &str) {
    let mut map = pending().lock().unwrap_or_else(|p| p.into_inner());
    for p in map.values_mut().filter(|p| p.block_id == block_id) {
        if let Some(tx) = p.tx.take() {
            let _ = tx.send(Answer::Cancelled.into());
        }
    }
}

/// Answer `block_id`'s unanswered request of `kind`, if any, with Cancelled:
/// what it asked about ended on its own (a page dialog whose page navigated).
pub(crate) fn cancel_kind_for(block_id: &str, kind: Kind) {
    let mut map = pending().lock().unwrap_or_else(|p| p.into_inner());
    for p in map.values_mut().filter(|p| p.block_id == block_id && p.kind == kind) {
        if let Some(tx) = p.tx.take() {
            let _ = tx.send(Answer::Cancelled.into());
        }
    }
}

/// A request that is still up. Dropping it takes the request down: it
/// leaves the pending map, which unlocks the pane, and the banner shows what
/// is left (the request under it, or nothing). That happens on every path,
/// including when the waiting HTTP handler is cancelled because its caller
/// went away.
pub(crate) struct Waiting {
    state: AppState,
    id: String,
    block_id: String,
    kind: Kind,
}

impl Drop for Waiting {
    fn drop(&mut self) {
        // Removing the entry and showing what's left happen under one hold
        // of the lock, so a new request on the pane can't publish its banner
        // in between and lose it.
        let mut map = pending().lock().unwrap_or_else(|p| p.into_inner());
        map.remove(&self.id);
        if let Err(e) = show(&self.state, &map, &self.block_id) {
            tracing::debug!(pane = %self.block_id, error = %e, "[browser-attention] banner not updated");
        }
        drop(map);
        if self.kind == Kind::Handoff {
            crate::server::browser_owner::changed().notify_one();
        }
    }
}

/// Show `block_id`'s banner from its requests: the newest unanswered one,
/// the upper level first. With none unanswered, the banner already shown
/// stays while its request is still being acted on (an approved click being
/// made), so an answered banner never comes back. Called with the map
/// locked, so two changes can't publish out of order.
fn show(state: &AppState, map: &HashMap<String, Pending>, block_id: &str) -> Result<(), String> {
    let shown = state
        .mstore
        .get::<crate::backend::obj::Block>(block_id)
        .ok()
        .flatten()
        .and_then(|b| b.meta.get(ATTENTION_META_KEY).and_then(|v| v.get("id")).and_then(|v| v.as_str()).map(str::to_string));
    let top = map
        .iter()
        .filter(|(_, p)| p.block_id == block_id && p.tx.is_some())
        .max_by_key(|(_, p)| (p.kind.on_top(), p.seq));
    let want = match top {
        Some((id, p)) => Some((id.as_str(), p.banner.clone())),
        None if shown.as_deref().is_some_and(|s| map.get(s).is_some_and(|p| p.block_id == block_id)) => return Ok(()),
        None => None,
    };
    if want.as_ref().map(|(id, _)| *id) == shown.as_deref() {
        return Ok(());
    }
    let mut meta = crate::backend::obj::MetaMapType::new();
    meta.insert(ATTENTION_META_KEY.to_string(), want.map(|(_, b)| b).unwrap_or(Value::Null));
    crate::server::http_shell::broadcast_meta_update(state, block_id, &meta).map(|_| ())
}

/// The human answered a banner srv has no request for (srv restarted, so its
/// requests are gone but the block meta persisted): take that banner down,
/// so its buttons don't sit there doing nothing. Host-authenticated callers only.
pub(crate) fn clear_stale(state: &AppState, block_id: &str, id: &str) {
    let map = pending().lock().unwrap_or_else(|p| p.into_inner());
    if map.contains_key(id) {
        return;
    }
    let _ = show(state, &map, block_id);
}

/// Whether a new request of `kind` on `block_id` must wait, and on which
/// kind. Each level holds one request at a time, except that a page dialog
/// may follow one already answered (the approved click opened it). A notice
/// holds nothing and is replaced by anything new, but doesn't cover a
/// navigation question still unanswered.
fn slot_taken(map: &HashMap<String, Pending>, block_id: &str, kind: Kind) -> Option<Kind> {
    map.values()
        .filter(|p| p.block_id == block_id && p.kind != Kind::Notice)
        .find(|p| match kind {
            Kind::Notice => p.kind == Kind::Navigation && p.tx.is_some(),
            Kind::Dialog => !p.kind.on_top() && p.tx.is_some(),
            _ => p.kind.on_top() == kind.on_top(),
        })
        .map(|p| p.kind)
}

/// A request put up in its pane's banner, not yet answered.
pub(crate) struct Raised {
    rx: oneshot::Receiver<Settled>,
    waiting: Waiting,
    _asking: Option<crate::backend::user_attention::Asking>,
}

impl Raised {
    /// The request's id: what its banner carries, and what `Browser handoff_status` asks about.
    pub(crate) fn id(&self) -> &str {
        &self.waiting.id
    }

    /// The human's answer if it comes within `grace`; else the request itself, still up and unanswered, to
    /// wait on further ([`Raised::answer`]) from a task of its own: the caller's call ends, the banner stays.
    pub(crate) async fn answer_within(self, grace: Duration) -> Result<(Answer, Waiting), Raised> {
        self.settled_within(grace).await.map(|(settled, waiting)| (settled.answer, waiting))
    }

    /// [`Raised::answer_within`], with who ended the request too.
    pub(crate) async fn settled_within(mut self, grace: Duration) -> Result<(Settled, Waiting), Raised> {
        match tokio::time::timeout(grace, &mut self.rx).await {
            Ok(Ok(settled)) => Ok((settled, self.waiting)),
            Ok(Err(_)) => Ok((Answer::Cancelled.into(), self.waiting)),
            Err(_) => Err(self),
        }
    }

    /// The human's answer, after up to `timeout` (`None`: no limit). A
    /// request taken down without one (replaced, or its pane closed) reads
    /// as Cancelled. The pane stays as it is until the returned [`Waiting`]
    /// is dropped.
    pub(crate) async fn answer(self, timeout: Option<Duration>) -> (Answer, Waiting) {
        let (settled, waiting) = self.settled(timeout).await;
        (settled.answer, waiting)
    }

    /// [`Raised::answer`], with who ended the request too: `by_agent` only for a request its agent took
    /// back ([`withdraw`]).
    pub(crate) async fn settled(self, timeout: Option<Duration>) -> (Settled, Waiting) {
        let Raised { rx, waiting, _asking } = self;
        let settled = match timeout {
            Some(t) => match tokio::time::timeout(t, rx).await {
                Ok(Ok(a)) => a,
                Ok(Err(_)) => Answer::Cancelled.into(),
                Err(_) => {
                    // Settled as answered, like any other answer: a late click
                    // finds it over, and the slot is free for what follows
                    // (a notice saying nobody answered) while `waiting` lives.
                    let mut map = pending().lock().unwrap_or_else(|p| p.into_inner());
                    if let Some(p) = map.get_mut(&waiting.id) {
                        p.tx = None;
                    }
                    Answer::TimedOut.into()
                }
            },
            None => rx.await.unwrap_or(Answer::Cancelled.into()),
        };
        (settled, waiting)
    }
}

/// Put `payload` up in `block_id`'s banner as a request of `kind`, without
/// waiting for the answer: the caller learns at once whether the slot was
/// free. A notice on the pane is replaced.
pub(crate) fn raise(state: &AppState, block_id: &str, agent_id: &str, kind: Kind, payload: Value) -> Result<Raised, AskError> {
    let id = uuid::Uuid::new_v4().to_string();
    let (tx, rx) = oneshot::channel();
    let mut banner = json!({ "id": id, "kind": kind.as_str(), "agent": agent_id });
    if let (Some(b), Some(p)) = (banner.as_object_mut(), payload.as_object()) {
        for (k, v) in p {
            b.insert(k.clone(), v.clone());
        }
    }
    let mut map = pending().lock().unwrap_or_else(|p| p.into_inner());
    if let Some(busy) = slot_taken(&map, block_id, kind) {
        return Err(AskError::Busy { kind: busy });
    }
    // Its sender goes with it: the notice's own wait ends as dismissed.
    map.retain(|_, p| !(p.block_id == block_id && p.kind == Kind::Notice));
    let pending = Pending { block_id: block_id.to_string(), kind, tx: Some(tx), banner: banner.clone(), seq: next_seq() };
    map.insert(id.clone(), pending);
    let waiting = Waiting { state: state.clone(), id, block_id: block_id.to_string(), kind };
    let shown = show(state, &map, block_id);
    // Unlocked before `waiting` can drop, which locks it again.
    drop(map);
    shown.map_err(AskError::NotShown)?;
    if kind != Kind::Notice {
        crate::server::browser_sessions::reveal_for_prompt(state, block_id);
    }
    // The host leaves a page's dialogs to the person during a hand-off
    // (dialogs spec §4.3): it learns of one from the next push.
    if kind == Kind::Handoff {
        crate::server::browser_owner::changed().notify_one();
    }
    // The pane waits on the user until they answer or it times out: the
    // waiting tone and notification for it
    // (REPORT_AGENT_ATTENTION_CTA_CONTRAST_AND_TONE_2026_10_10.md §2). A
    // notice waits on nobody.
    let _asking = (kind != Kind::Notice).then(|| {
        let what = ["reason", "what", "origin"]
            .iter()
            .find_map(|k| banner.get(*k).and_then(|v| v.as_str()))
            .unwrap_or("")
            .to_string();
        let who = if agent_id.is_empty() { "An agent" } else { agent_id };
        let text = if what.is_empty() { format!("{who} needs you") } else { format!("{who} needs you: {what}") };
        crate::backend::user_attention::Asking::start(&state.broker, &state.mstore, block_id, "browser", &text)
    });
    Ok(Raised { rx, waiting, _asking })
}

/// Show `payload` in `block_id`'s banner and wait for the human, up to
/// `timeout`. The pane stays locked until the returned [`Waiting`] is
/// dropped, so a caller that acts on a Yes holds it until that action is
/// done. See [`slot_taken`] for what may be up at the same time.
pub(crate) async fn ask(
    state: &AppState,
    block_id: &str,
    agent_id: &str,
    kind: Kind,
    payload: Value,
    timeout: Duration,
) -> Result<(Answer, Waiting), AskError> {
    Ok(raise(state, block_id, agent_id, kind, payload)?.answer(Some(timeout)).await)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    fn park(id: &str, block: &str, kind: Kind) -> oneshot::Receiver<Settled> {
        let (tx, rx) = oneshot::channel();
        let p = Pending { block_id: block.to_string(), kind, tx: Some(tx), banner: json!({ "id": id }), seq: next_seq() };
        pending().lock().unwrap().insert(id.to_string(), p);
        rx
    }

    /// A browser pane in `state`'s store, for the banner to be written to.
    pub(crate) fn browser_block(state: &AppState, id: &str) {
        let mut meta = crate::backend::obj::MetaMapType::new();
        meta.insert("view".to_string(), json!("browser"));
        let mut block = crate::backend::obj::Block {
            oid: id.to_string(),
            parentoref: String::new(),
            version: 1,
            runtimeopts: None,
            stickers: None,
            meta,
            subblockids: None,
        };
        state.mstore.insert(&mut block).unwrap();
    }

    pub(crate) fn banner(state: &AppState, id: &str) -> Value {
        let block = state.mstore.must_get::<crate::backend::obj::Block>(id).unwrap();
        block.meta.get(ATTENTION_META_KEY).cloned().unwrap_or(Value::Null)
    }

    #[test]
    fn a_navigation_question_may_come_over_a_handoff_but_not_over_another() {
        let _h = park("attn-test-10", "pane-k", Kind::Handoff);
        let taken = |kind: Kind| slot_taken(&pending().lock().unwrap(), "pane-k", kind);
        assert_eq!(taken(Kind::Navigation), None, "the upper level is free");
        assert_eq!(taken(Kind::Approval), Some(Kind::Handoff), "the lower one isn't");
        let _n = park("attn-test-11", "pane-k", Kind::Navigation);
        assert_eq!(taken(Kind::Navigation), Some(Kind::Navigation), "one question about a navigation at a time");
        assert_eq!(taken(Kind::Notice), Some(Kind::Navigation), "a notice doesn't cover an unanswered question");
        // The hand-off is what the pane is locked for.
        assert_eq!(waiting_on_user("pane-k"), Some(Kind::Handoff));
        pending().lock().unwrap().remove("attn-test-10");
        assert_eq!(waiting_on_user("pane-k"), Some(Kind::Navigation));
        pending().lock().unwrap().remove("attn-test-11");
    }

    #[test]
    fn a_notice_locks_nothing_and_holds_no_slot() {
        let _rx = park("attn-test-12", "pane-l", Kind::Notice);
        assert_eq!(waiting_on_user("pane-l"), None, "the agent's tools aren't paused");
        let taken = |kind: Kind| slot_taken(&pending().lock().unwrap(), "pane-l", kind);
        for kind in [Kind::Handoff, Kind::Approval, Kind::Navigation, Kind::Dialog, Kind::Notice] {
            assert_eq!(taken(kind), None, "{kind:?}");
        }
        pending().lock().unwrap().remove("attn-test-12");
    }

    #[test]
    fn a_busy_slot_names_what_holds_it() {
        let e = AskError::Busy { kind: Kind::Handoff };
        assert!(e.to_string().contains("already waiting") && e.to_string().contains("handoff"), "{e}");
    }

    // The RCA's headline (§6.4), at this level: a question over a hand-off
    // shows, and when it's answered the hand-off's banner returns while the
    // hand-off itself still waits.
    #[tokio::test]
    async fn the_handoff_banner_returns_after_a_question_over_it() {
        let state = crate::server::tests::test_state();
        let pane = uuid::Uuid::new_v4().to_string();
        browser_block(&state, &pane);
        let handoff = raise(&state, &pane, "agent-m", Kind::Handoff, json!({ "reason": "sign in" })).unwrap();
        let h_id = banner(&state, &pane)["id"].as_str().unwrap().to_string();
        let handoff_wait = tokio::spawn(handoff.answer(Some(Duration::from_secs(30))));
        let question = raise(&state, &pane, "agent-m", Kind::Navigation, json!({ "origin": "https://b.example" })).unwrap();
        let shown = banner(&state, &pane);
        assert_eq!(shown["kind"], "navigation");
        assert!(matches!(
            raise(&state, &pane, "agent-m", Kind::Navigation, json!({})),
            Err(AskError::Busy { kind: Kind::Navigation })
        ));
        resolve(shown["id"].as_str().unwrap(), &pane, Answer::Yes, None).unwrap();
        let (answer, waiting) = question.answer(Some(Duration::from_secs(5))).await;
        assert_eq!(answer, Answer::Yes);
        drop(waiting);
        let back = banner(&state, &pane);
        assert_eq!((back["kind"].as_str(), back["id"].as_str()), (Some("handoff"), Some(h_id.as_str())));
        assert_eq!(back["reason"], "sign in");
        assert!(!handoff_wait.is_finished(), "the hand-off still waits");
        assert_eq!(waiting_on_user(&pane), Some(Kind::Handoff));
        resolve(&h_id, &pane, Answer::Yes, None).unwrap();
        let (answer, waiting) = handoff_wait.await.unwrap();
        assert_eq!(answer, Answer::Yes);
        drop(waiting);
        assert!(banner(&state, &pane).is_null());
    }

    // A request nobody answers in time is settled like an answered one: a
    // late click finds it over, and the notice saying so can go up while its
    // asker still holds the pane.
    #[tokio::test]
    async fn a_request_that_times_out_is_settled_as_answered() {
        let state = crate::server::tests::test_state();
        let pane = uuid::Uuid::new_v4().to_string();
        browser_block(&state, &pane);
        let question = raise(&state, &pane, "", Kind::Navigation, json!({ "origin": "https://b.example" })).unwrap();
        let id = banner(&state, &pane)["id"].as_str().unwrap().to_string();
        let (answer, waiting) = question.answer(Some(Duration::from_millis(50))).await;
        assert_eq!(answer, Answer::TimedOut);
        assert_eq!(resolve(&id, &pane, Answer::Yes, None), Err("that request was already answered".to_string()));
        assert_eq!(slot_taken(&pending().lock().unwrap(), &pane, Kind::Notice), None);
        let notice = raise(&state, &pane, "", Kind::Notice, json!({ "why": "Nobody answered." })).unwrap();
        assert_eq!(banner(&state, &pane)["kind"], "notice");
        drop(waiting);
        assert_eq!(banner(&state, &pane)["kind"], "notice", "the question going away leaves the notice up");
        drop(notice);
        assert!(banner(&state, &pane).is_null());
    }

    #[tokio::test]
    async fn a_new_request_replaces_a_notice() {
        let state = crate::server::tests::test_state();
        let pane = uuid::Uuid::new_v4().to_string();
        browser_block(&state, &pane);
        let notice = raise(&state, &pane, "", Kind::Notice, json!({ "why": "You blocked it." })).unwrap();
        assert_eq!(banner(&state, &pane)["kind"], "notice");
        let notice_wait = tokio::spawn(notice.answer(None));
        let approval = raise(&state, &pane, "agent-n", Kind::Approval, json!({ "what": "Click \"Send\"" })).unwrap();
        assert_eq!(banner(&state, &pane)["kind"], "approval");
        // The notice's own wait ends, as dismissed, without taking the approval down.
        let (answer, waiting) = notice_wait.await.unwrap();
        assert_eq!(answer, Answer::Cancelled);
        drop(waiting);
        assert_eq!(banner(&state, &pane)["kind"], "approval");
        drop(approval);
        assert!(banner(&state, &pane).is_null());
    }

    #[test]
    fn decisions_parse() {
        assert_eq!(Answer::parse("done"), Some(Answer::Yes));
        assert_eq!(Answer::parse("approve"), Some(Answer::Yes));
        assert_eq!(Answer::parse("cancel"), Some(Answer::Cancelled));
        assert_eq!(Answer::parse("yes please"), None);
    }

    #[tokio::test]
    async fn resolve_answers_the_waiting_request_once() {
        let rx = park("attn-test-1", "pane-a", Kind::Approval);
        resolve("attn-test-1", "pane-a", Answer::Yes, None).unwrap();
        assert_eq!(rx.await.unwrap().answer, Answer::Yes);
        assert!(resolve("attn-test-1", "pane-a", Answer::Yes, None).is_err(), "single use");
        // Answered, but the asker hasn't finished acting on it: still locked.
        assert_eq!(waiting_on_user("pane-a"), Some(Kind::Approval));
        pending().lock().unwrap().remove("attn-test-1");
    }

    #[tokio::test]
    async fn take_over_cancels_what_the_pane_waits_for() {
        let rx = park("attn-test-5", "pane-f", Kind::Approval);
        let _other = park("attn-test-6", "pane-g", Kind::Approval);
        cancel_for("pane-f");
        assert_eq!(rx.await.unwrap().answer, Answer::Cancelled);
        // A late Approve finds the request already answered.
        assert!(resolve("attn-test-5", "pane-f", Answer::Yes, None).is_err());
        // Another pane's request is untouched.
        assert!(resolve("attn-test-6", "pane-g", Answer::Yes, None).is_ok());
        pending().lock().unwrap().remove("attn-test-5");
        pending().lock().unwrap().remove("attn-test-6");
    }

    #[test]
    fn only_an_auto_approve_request_takes_allow_but_ask_for_each_line() {
        let _a = park("attn-test-ask-1", "pane-ask", Kind::Approval);
        let e = resolve("attn-test-ask-1", "pane-ask", Answer::YesAsking, None).unwrap_err();
        assert!(e.contains("auto-approve"), "{e}");
        pending().lock().unwrap().remove("attn-test-ask-1");
        let _b = park("attn-test-ask-2", "pane-ask", Kind::Bypass);
        assert!(resolve("attn-test-ask-2", "pane-ask", Answer::YesAsking, None).is_ok());
        pending().lock().unwrap().remove("attn-test-ask-2");
        assert_eq!(Answer::parse("approve_ask"), Some(Answer::YesAsking));
    }

    #[test]
    fn a_request_is_answered_only_for_its_own_pane() {
        let _rx = park("attn-test-2", "pane-b", Kind::Approval);
        assert!(resolve("attn-test-2", "pane-other", Answer::Yes, None).is_err());
        pending().lock().unwrap().remove("attn-test-2");
    }

    #[test]
    fn a_page_dialog_may_follow_an_answered_request_only() {
        let _rx = park("attn-test-7", "pane-h", Kind::Approval);
        let busy = |kind: Kind| slot_taken(&pending().lock().unwrap(), "pane-h", kind).is_some();
        assert!(busy(Kind::Dialog), "the approval is still up");
        resolve("attn-test-7", "pane-h", Answer::Yes, None).unwrap();
        assert!(!busy(Kind::Dialog), "approved, and the click it allowed opened the dialog");
        assert!(busy(Kind::Handoff), "anything else still waits its turn");
        pending().lock().unwrap().remove("attn-test-7");
    }

    #[tokio::test]
    async fn a_dialog_that_ended_is_cancelled() {
        let rx = park("attn-test-8", "pane-i", Kind::Dialog);
        let _other = park("attn-test-9", "pane-j", Kind::Dialog);
        cancel_kind_for("pane-i", Kind::Approval);
        cancel_kind_for("pane-i", Kind::Dialog);
        assert_eq!(rx.await.unwrap().answer, Answer::Cancelled);
        assert!(resolve("attn-test-9", "pane-j", Answer::Yes, None).is_ok());
        pending().lock().unwrap().remove("attn-test-8");
        pending().lock().unwrap().remove("attn-test-9");
    }

    #[test]
    fn a_pending_request_of_either_kind_locks_the_pane() {
        let _rx = park("attn-test-3", "pane-c", Kind::Handoff);
        assert_eq!(waiting_on_user("pane-c"), Some(Kind::Handoff));
        assert_eq!(waiting_on_user("pane-d"), None);
        pending().lock().unwrap().remove("attn-test-3");
        assert_eq!(waiting_on_user("pane-c"), None);
        let _rx = park("attn-test-4", "pane-e", Kind::Approval);
        assert_eq!(waiting_on_user("pane-e"), Some(Kind::Approval));
        pending().lock().unwrap().remove("attn-test-4");
    }

    #[tokio::test]
    async fn a_cancelled_hand_off_leaves_the_agent_its_pane() {
        // Naki-2's Cloud Shell run (2026-10-23): the person cancelled a hand-off. Only Take over ends ownership.
        let pane = uuid::Uuid::new_v4().to_string();
        crate::server::browser_owner::record(&pane, "lark");
        let rx = park("attn-test-handoff-cancel", &pane, Kind::Handoff);
        resolve("attn-test-handoff-cancel", &pane, Answer::Cancelled, None).unwrap();
        assert_eq!(rx.await.unwrap().answer, Answer::Cancelled);
        assert_eq!(crate::server::browser_owner::owner_of(&pane).as_deref(), Some("lark"));
        pending().lock().unwrap().remove("attn-test-handoff-cancel");
        crate::server::browser_owner::forget(&pane);
    }

    #[tokio::test]
    async fn a_request_the_agent_takes_back_says_so_in_its_answer_and_a_person_who_answered_first_stands() {
        let rx = park("attn-test-withdraw-1", "pane-w1", Kind::Approval);
        withdraw("attn-test-withdraw-1", "pane-w1").unwrap();
        assert_eq!(rx.await.unwrap(), Settled { answer: Answer::Cancelled, by_agent: true, handoff: None });
        assert!(withdraw("attn-test-withdraw-1", "pane-w1").is_err(), "single use");

        let rx = park("attn-test-withdraw-2", "pane-w2", Kind::Approval);
        resolve("attn-test-withdraw-2", "pane-w2", Answer::Cancelled, None).unwrap();
        assert!(withdraw("attn-test-withdraw-2", "pane-w2").is_err(), "the person got there first");
        assert_eq!(rx.await.unwrap(), Settled { answer: Answer::Cancelled, by_agent: false, handoff: None });

        let rx = park("attn-test-withdraw-3", "pane-w3", Kind::Approval);
        withdraw("attn-test-withdraw-3", "pane-w3").unwrap();
        assert!(resolve("attn-test-withdraw-3", "pane-w3", Answer::Cancelled, None).is_err(), "the agent's cancel settled it");
        assert_eq!(rx.await.unwrap().by_agent, true);
        assert!(withdraw("attn-test-withdraw-4", "pane-w3").is_err(), "no such request");
        let _rx = park("attn-test-withdraw-5", "pane-w5", Kind::Approval);
        assert!(withdraw("attn-test-withdraw-5", "pane-other").is_err(), "another pane's request");
    }

    #[tokio::test]
    async fn a_handoffs_done_carries_how_it_was_given_and_nothing_else_may() {
        let facts = HandoffFacts { seconds: 4, changed: false };
        let rx = park("attn-test-handoff-facts", "pane-hf", Kind::Handoff);
        resolve("attn-test-handoff-facts", "pane-hf", Answer::Yes, Some(facts)).unwrap();
        assert_eq!(rx.await.unwrap(), Settled { answer: Answer::Yes, by_agent: false, handoff: Some(facts) });
        pending().lock().unwrap().remove("attn-test-handoff-facts");

        // The same facts on anything but a hand-off's Done are refused, and the request stays open.
        let _rx = park("attn-test-approval-facts", "pane-hf2", Kind::Approval);
        assert!(resolve("attn-test-approval-facts", "pane-hf2", Answer::Yes, Some(facts)).is_err(), "an approval carries no handoff facts");
        resolve("attn-test-approval-facts", "pane-hf2", Answer::Yes, None).unwrap();
        pending().lock().unwrap().remove("attn-test-approval-facts");

        let _rx = park("attn-test-cancel-facts", "pane-hf3", Kind::Handoff);
        assert!(resolve("attn-test-cancel-facts", "pane-hf3", Answer::Cancelled, Some(facts)).is_err(), "only a Done carries them");
        pending().lock().unwrap().remove("attn-test-cancel-facts");

        // A hand-off's Done without facts (an older host) is still a plain Done.
        let rx = park("attn-test-handoff-plain", "pane-hf4", Kind::Handoff);
        resolve("attn-test-handoff-plain", "pane-hf4", Answer::Yes, None).unwrap();
        assert_eq!(rx.await.unwrap(), Settled { answer: Answer::Yes, by_agent: false, handoff: None });
        pending().lock().unwrap().remove("attn-test-handoff-plain");
    }
}
