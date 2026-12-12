// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! "The review of PR N for agent A: approved, at T" and "the checks of PR N: failing": the `review-flow`,
//! `checks-flow` and `merge-flow` events and their short lists of recent ones, for the review bot and CI nodes
//! of the Atlas agent map (spec `SPEC_REVIEW_AND_CHECKS_FLOW_EVENTS_2026_11_14.md`).
//!
//! They carry ids, numbers, states and times only. A repository is its numeric id, never a name; there is no
//! field for a title, a branch, a URL, a review body, a log or a login, so none can leak through them.
//!
//! The data is a small `flow` object the relay sends beside a review, CI or merge notice. It is not part of
//! the notice's signature, so it is advisory and applied only with the notice it belongs to: that notice must
//! have verified and be fresh, and the object's PR number must be the one in the signed text's first line
//! (see [`accept`]). The recent lists live in memory only and are read with `GET /api/v1/pr-flow`.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex, OnceLock};

use serde::Serialize;
use serde_json::Value;

use super::mps::Broker;
use super::mps_events::{ChecksFlow, MergeFlow, ReviewFlow};
use super::storage::store::Store;
use super::storage::work_card_prs::{FlowFact, FlowNote};

/// How many recent events of each kind are kept.
pub const RECENT_MAX: usize = 100;

/// The longest a state name is: it is a token of lower-case letters and `_`, so a state this version does not
/// name (`pending`, `requested`, `closed`) is carried, not refused.
const STATE_MAX: usize = 24;

/// Characters of the head commit kept.
const HEAD_KEPT: usize = 12;

/// The largest whole number a JavaScript number holds exactly (2^53 - 1).
const SAFE_MAX: u64 = (1 << 53) - 1;

/// A pull request by GitHub's own numbers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct PrRef {
    #[ts(type = "number")]
    pub repo_id: u64,
    #[ts(type = "number")]
    pub number: u64,
}

/// What kind of reviewer: coarse, never a login.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
#[serde(rename_all = "lowercase")]
pub enum PrFlowBy {
    /// The review bot (muxreview).
    Bot,
    /// The Codex reviewer.
    Codex,
    /// A person.
    Person,
}

/// A review of a PR, for the agent it belongs to.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct ReviewFlowEvent {
    /// The relay message's id: a redelivery is the same event.
    pub id: String,
    /// When this srv accepted the notice, in milliseconds since 1970.
    #[ts(type = "number")]
    pub at_ms: u64,
    /// The local agent the notice was delivered to: the PR's own agent.
    pub agent: String,
    pub pr: PrRef,
    /// `approved`, `changes_requested` or `commented`; any other well-formed name is kept and drawn neutral.
    #[ts(type = "\"approved\" | \"changes_requested\" | \"commented\" | (string & {})")]
    pub state: String,
    pub by: PrFlowBy,
    /// The first 12 hex characters of the reviewed commit, when the notice has one.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub head: Option<String>,
}

/// The checks of a PR's head commit.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct ChecksFlowEvent {
    pub id: String,
    #[ts(type = "number")]
    pub at_ms: u64,
    pub agent: String,
    pub pr: PrRef,
    /// `passing` or `failing`; any other well-formed name (`pending`) is kept and drawn neutral.
    #[ts(type = "\"passing\" | \"failing\" | (string & {})")]
    pub state: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub head: Option<String>,
}

/// The end of a PR's lines on the map.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct MergeFlowEvent {
    pub id: String,
    #[ts(type = "number")]
    pub at_ms: u64,
    pub agent: String,
    pub pr: PrRef,
    /// `merged`; any other well-formed name (`closed`) is kept and drawn neutral.
    #[ts(type = "\"merged\" | (string & {})")]
    pub state: String,
}

/// The bot's own state as this srv sees it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct PrFlowBot {
    /// When the newest accepted notice of any kind came; `null` before the first since this srv started.
    #[ts(type = "number | null")]
    pub last_notice_at_ms: Option<u64>,
}

/// The answer of `GET /api/v1/pr-flow`: the recent events of each kind, oldest first.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct PrFlowSnapshot {
    pub review: Vec<ReviewFlowEvent>,
    pub checks: Vec<ChecksFlowEvent>,
    pub merge: Vec<MergeFlowEvent>,
    pub bot: PrFlowBot,
}

/// A notice's `flow` object that passed every check, as the event it makes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Accepted {
    Review(ReviewFlowEvent),
    Checks(ChecksFlowEvent),
    Merge(MergeFlowEvent),
}

/// What the call site knows of one pulled notice.
pub struct Notice<'a> {
    /// The relay message's id.
    pub id: &'a str,
    /// The local agent it was delivered to.
    pub agent: &'a str,
    /// The signed text: its first line names the PR.
    pub text: &'a str,
    /// Its signature verified under a trusted key and it is fresh (not expired, not forged, not unsigned).
    pub genuine: bool,
}

/// `value` as a token of lower-case letters and `_`, 1 to [`STATE_MAX`] long.
fn token(value: &Value) -> Option<String> {
    let s = value.as_str()?;
    let ok = (1..=STATE_MAX).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_lowercase() || b == b'_');
    ok.then(|| s.to_string())
}

/// `value` as a positive whole number a JavaScript number holds exactly.
fn positive(value: &Value) -> Option<u64> {
    value.as_u64().filter(|n| (1..=SAFE_MAX).contains(n))
}

/// The commit in `value`, kept to [`HEAD_KEPT`] characters: 7 to 40 hex characters, or `Err` when it is
/// there and is not.
fn head_of(value: Option<&Value>) -> Result<Option<String>, ()> {
    let Some(value) = value.filter(|v| !v.is_null()) else { return Ok(None) };
    let s = value.as_str().filter(|s| (7..=40).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_hexdigit())).ok_or(())?;
    Ok(Some(s[..HEAD_KEPT.min(s.len())].to_ascii_lowercase()))
}

/// The reviewer kind in `value`.
fn by_of(value: Option<&Value>) -> Option<PrFlowBy> {
    match value?.as_str()? {
        "bot" => Some(PrFlowBy::Bot),
        "codex" => Some(PrFlowBy::Codex),
        "person" => Some(PrFlowBy::Person),
        _ => None,
    }
}

/// The number after the first `PR #` of `text`'s first line.
fn pr_in_first_line(text: &str) -> Option<u64> {
    let line = text.lines().next()?;
    let rest = &line[line.find("PR #")? + 4..];
    let end = rest.find(|c: char| !c.is_ascii_digit()).unwrap_or(rest.len());
    rest[..end].parse().ok()
}

/// The most objects one notice may carry: a "ready to merge" notice is both an approval and green checks.
const OBJECTS_MAX: usize = 3;

/// The events `flow` makes for `notice`, at `at_ms`: `flow` is one object, or a list of up to [`OBJECTS_MAX`]
/// (the rest are ignored), each judged on its own by [`accept_one`]. None for a notice that has none, is not
/// genuine and fresh, or whose objects are all malformed.
pub fn accept(flow: Option<&Value>, notice: &Notice<'_>, at_ms: u64) -> Vec<Accepted> {
    match flow {
        Some(Value::Array(list)) => list.iter().take(OBJECTS_MAX).filter_map(|one| accept_one(Some(one), notice, at_ms)).collect(),
        other => accept_one(other, notice, at_ms).into_iter().collect(),
    }
}

/// The event one `flow` object makes for `notice`, at `at_ms`, or `None`: the notice carries no object, the notice
/// is not genuine and fresh, the object is malformed in any field, or its PR is not the one the signed text names.
///
/// The last check ties the unsigned object to the signed message: a wording change that moves the PR number
/// out of the first line fails closed (no event) instead of drawing a wrong line.
fn accept_one(flow: Option<&Value>, notice: &Notice<'_>, at_ms: u64) -> Option<Accepted> {
    let flow = flow?.as_object().filter(|_| notice.genuine && !notice.id.is_empty() && !notice.agent.is_empty())?;
    let pr = PrRef { repo_id: positive(flow.get("repo_id")?)?, number: positive(flow.get("pr")?)? };
    if pr_in_first_line(notice.text) != Some(pr.number) {
        return None;
    }
    let state = token(flow.get("state")?)?;
    let head = head_of(flow.get("head")).ok()?;
    let (id, agent) = (notice.id.to_string(), notice.agent.to_string());
    match flow.get("kind")?.as_str()? {
        "review" => Some(Accepted::Review(ReviewFlowEvent { id, at_ms, agent, pr, state, by: by_of(flow.get("by"))?, head })),
        "checks" => Some(Accepted::Checks(ChecksFlowEvent { id, at_ms, agent, pr, state, head })),
        "merge" => Some(Accepted::Merge(MergeFlowEvent { id, at_ms, agent, pr, state })),
        _ => None,
    }
}

#[derive(Default)]
struct Recent {
    review: VecDeque<ReviewFlowEvent>,
    checks: VecDeque<ChecksFlowEvent>,
    merge: VecDeque<MergeFlowEvent>,
    last_notice_at_ms: Option<u64>,
}

/// Adds `event` to `recent` unless one with its `id` is already there, dropping the oldest once there are
/// [`RECENT_MAX`]. Whether it was added.
fn remember<T>(recent: &mut VecDeque<T>, event: T, id: impl Fn(&T) -> &str) -> bool {
    if recent.iter().any(|e| id(e) == id(&event)) {
        return false;
    }
    if recent.len() >= RECENT_MAX {
        recent.pop_front();
    }
    recent.push_back(event);
    true
}

impl Recent {
    /// Keeps `accepted`; whether it is new, so it is published once.
    fn keep(&mut self, accepted: &Accepted) -> bool {
        let (added, at_ms) = match accepted {
            Accepted::Review(e) => (remember(&mut self.review, e.clone(), |e| &e.id), e.at_ms),
            Accepted::Checks(e) => (remember(&mut self.checks, e.clone(), |e| &e.id), e.at_ms),
            Accepted::Merge(e) => (remember(&mut self.merge, e.clone(), |e| &e.id), e.at_ms),
        };
        if added {
            self.last_notice_at_ms = Some(self.last_notice_at_ms.map_or(at_ms, |last| last.max(at_ms)));
        }
        added
    }

    fn snapshot(&self) -> PrFlowSnapshot {
        PrFlowSnapshot {
            review: self.review.iter().cloned().collect(),
            checks: self.checks.iter().cloned().collect(),
            merge: self.merge.iter().cloned().collect(),
            bot: PrFlowBot { last_notice_at_ms: self.last_notice_at_ms },
        }
    }
}

struct Flow {
    broker: Arc<Broker>,
    recent: Mutex<Recent>,
}

static FLOW: OnceLock<Flow> = OnceLock::new();

/// Start publishing on `broker` for the rest of the process. The first call wins.
pub fn install(broker: Arc<Broker>) {
    let _ = FLOW.set(Flow { broker, recent: Mutex::default() });
}

impl Flow {
    /// Keeps `accepted` and, when it is new, publishes it as its kind's event.
    fn record(&self, accepted: &Accepted) {
        if !self.recent.lock().unwrap_or_else(|e| e.into_inner()).keep(accepted) {
            return;
        }
        match accepted {
            Accepted::Review(e) => self.broker.publish_event::<ReviewFlow>(e, vec![], 0),
            Accepted::Checks(e) => self.broker.publish_event::<ChecksFlow>(e, vec![], 0),
            Accepted::Merge(e) => self.broker.publish_event::<MergeFlow>(e, vec![], 0),
        }
    }
}

/// The board's store, where a notice is also put on the card rows of the pull request it names (the card's badge and
/// chips ride with the card and survive a restart: SPEC_FOLD_REVIEWS_INTO_THE_KANBAN_2026_11_22.md §3).
static CARDS: OnceLock<Arc<Store>> = OnceLock::new();

/// Start putting accepted notices on the cards in `store` for the rest of the process. The first call wins.
pub fn install_cards(store: Arc<Store>) {
    let _ = CARDS.set(store);
}

/// `accepted` as what it says about a pull request.
fn note_of(accepted: &Accepted) -> FlowNote {
    let (id, agent, pr, at_ms, fact) = match accepted {
        Accepted::Review(e) => (&e.id, &e.agent, e.pr, e.at_ms, FlowFact::Review { by: by_name(e.by).into(), state: e.state.clone(), head: e.head.clone() }),
        Accepted::Checks(e) => (&e.id, &e.agent, e.pr, e.at_ms, FlowFact::Checks { state: e.state.clone(), head: e.head.clone() }),
        Accepted::Merge(e) => (&e.id, &e.agent, e.pr, e.at_ms, FlowFact::Merge { state: e.state.clone() }),
    };
    FlowNote { id: id.clone(), agent: agent.to_ascii_lowercase(), repo_id: pr.repo_id, number: pr.number, at_ms: at_ms as i64, fact }
}

/// Every event of `snapshot` as what it says about a pull request.
pub(crate) fn notes_of(snapshot: &PrFlowSnapshot) -> Vec<FlowNote> {
    let review = snapshot.review.iter().cloned().map(Accepted::Review);
    let checks = snapshot.checks.iter().cloned().map(Accepted::Checks);
    let merge = snapshot.merge.iter().cloned().map(Accepted::Merge);
    review.chain(checks).chain(merge).map(|a| note_of(&a)).collect()
}

fn by_name(by: PrFlowBy) -> &'static str {
    match by {
        PrFlowBy::Bot => "bot",
        PrFlowBy::Codex => "codex",
        PrFlowBy::Person => "person",
    }
}

/// Records and publishes `accepted`, after putting it on the cards it names, so a board read on the event sees it.
/// Does nothing before [`install`] and [`install_cards`].
pub fn note(accepted: &Accepted) {
    if let Some(cards) = CARDS.get() {
        // Applying is idempotent (a notice older than a row's own is ignored), so a redelivery changes nothing.
        match cards.work_card_pr_flow_apply(&note_of(accepted), agentmux_common::time::now_ms()) {
            // The board reads its cards on `workqueue:changed`, so a changed row has to say so.
            Ok(changed) if changed > 0 => {
                if let Some(flow) = FLOW.get() {
                    super::kanban::publish_changed(&flow.broker);
                }
            }
            Ok(_) => {}
            Err(e) => tracing::warn!(error = %e, "pr flow: could not put a notice on the cards; the badge may lag the event"),
        }
    }
    if let Some(flow) = FLOW.get() {
        flow.record(accepted);
    }
}

/// The event `flow` makes for a notice delivered now, if any, to be passed to [`note`] once the notice is
/// accepted. See [`accept`].
pub fn accept_now(flow: Option<&Value>, notice: &Notice<'_>) -> Vec<Accepted> {
    accept(flow, notice, agentmux_common::time::now_ms() as u64)
}

/// [`note`] for each of `accepted`.
pub fn note_all(accepted: &[Accepted]) {
    accepted.iter().for_each(note);
}

/// The recent events, oldest first.
pub fn recent() -> PrFlowSnapshot {
    FLOW.get().map(|f| f.recent.lock().unwrap_or_else(|e| e.into_inner()).snapshot()).unwrap_or_default()
}

#[cfg(test)]
#[path = "pr_flow_tests.rs"]
mod tests;
