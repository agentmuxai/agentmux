// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! One Dreams pass, from a queued dream to a proposal waiting for review (SPEC_DREAMS §2, §8).
//!
//! The runner takes what the pass read (the caller's job: files from the store, session text from the history), builds
//! the prompt (`dream_prompt`), makes the one model call through a function the caller supplies, checks the answer
//! (`dream_proposal`) and records the proposal and what the pass cost. It never writes a memory file: a proposal waits
//! in the record until a person applies it, and applying is a later step.
//!
//! With a `Checker` (SPEC_DREAMS_V2 §3.2) the pass goes on: its operations are recorded, a model of another maker reads
//! them, and each operation's verdict is recorded. An autonomous pass is left `checking` for the caller to apply, a pass
//! for review `ready`; the runner still writes no memory file.
//!
//! The model call is a parameter, so the runner has no account, no CLI and no spend of its own; a test passes a fake.
//! The one real call site is the next step, with the account decision (§2.4, D5).
//!
//! How a pass ends, so a dream never stays `running`:
//! - `ready`: the answer was the schema; its operations are recorded and wait for a person;
//! - `applied`: the answer held no operation the rules let through, so there is nothing for a person to decide;
//! - `held`: nothing was sent because a rule said wait (there is nothing to read),
//!   so the dream can be queued again;
//! - `failed`: the prompt could not be built, the call failed, or the answer was not the schema. What the call cost is
//!   recorded either way, because the spend happened.

use std::future::Future;
use std::sync::atomic::{AtomicBool, Ordering};

use super::dream_check::{self, Verdict};
use super::dream_index_repair;
use super::dream_guard;
use super::dream_invariants;
use super::dream_prompt::{self, Built, Caps, Input, Refused};
use super::dream_proposal::{self, Context, MemoryFile, Source};
use super::pollination_give::{self, Planned, Target};
use super::pollination_global::{self, Proposed};
use super::pollination_hold::{self, Held};
use super::pollination_match::Kind;
use super::pollination_pointer::{self, Wanted as PointerWanted};
use super::pollination_receive::{self, Offered, Settled, Verb};
use crate::backend::storage::dreams::{state, verdict, DreamOp, DreamResult, OpCheck};
use crate::backend::storage::pollination_offers::{kind as offer_kind, state as offer_state, NewOffer, Outcome as OfferOutcome, Placed};
use crate::backend::storage::store::Store;

/// What the model call returned.
#[derive(Debug, Clone, Default)]
pub struct ModelAnswer {
    pub text: String,
    pub model: String,
    pub account_id: String,
    pub input_tokens: u64,
    pub output_tokens: u64,
    /// `None` when the price is not known (a login's quota is not dollars).
    pub cost_usd: Option<f64>,
}

/// A model call that failed. When the call was made and billed before it failed (a timeout after the reply started, a
/// refused reply), `spent` carries what it used, so the entry still shows the spend; its `text` is ignored.
#[derive(Debug, Clone, Default)]
pub struct CallFailed {
    pub reason: String,
    pub spent: Option<ModelAnswer>,
    /// The pass cannot run on the account it was given (signed out, at its usage limit) and must not borrow another:
    /// it is held with this reason, not failed, and a later trigger tries again.
    pub skip: bool,
}

impl From<String> for CallFailed {
    fn from(reason: String) -> Self {
        Self { reason, spent: None, skip: false }
    }
}

/// What the pass reads and the limits it works under.
pub struct Pass<'a> {
    pub dream_id: &'a str,
    pub memory_kind: &'a str,
    /// The memory's files, newest change first.
    pub files: &'a [MemoryFile],
    /// Session text since the last pass, oldest first (person and agent text only).
    pub sessions: &'a [Source],
    pub protected: &'a [String],
    pub caps: Caps,
    /// The most a written file may hold, in bytes.
    pub max_file_bytes: usize,
    /// A lessons pass (spec §5.6): the sessions are places the history layer picked, and only adds and rewrites are allowed.
    pub lessons: bool,
    /// The open offers other agents made this agent (Pollination), oldest first, at most eight; empty when there are none or the
    /// feature is off. The pass decides them and srv writes what it decides.
    pub offers: &'a [Offered<'a>],
    /// Today's date, as srv writes it on a note it keeps from an offer.
    pub today: &'a str,
    /// The notes of this memory that may be offered, each with the agents whose area it matches; empty when none (Pollination).
    pub targets: &'a [Target],
    /// The agent whose memory this is: the source of the offers the pass makes.
    pub source_agent: &'a str,
    /// Notes of this memory offered for hand over that no receiver holds yet: the pass may not drop them (§6.1).
    pub held: &'a [Held],
    /// Handed-over notes a receiver now holds, whose fact the pass replaces with a pointer srv writes (§6.2).
    pub pointers: &'a [PointerWanted],
    /// A lessons pass may propose entries for Global Memory (Pollination, spec 3.5): on when Pollination is.
    pub routing: bool,
    /// The titles Global Memory has, and the ones already proposed and waiting: a proposal is not made twice.
    pub global_titles: &'a [String],
    /// The shorter prompt for a runner that can't be shown all of the pass's own (a connected assistant), when there is one.
    pub short: Option<&'a Short>,
}

/// A second prompt of the same pass, built to what a runner can be shown. The caller's model call decides which of the two it
/// sends, and says so with `answered`: an answer is held against the notes its model read, never the ones it didn't.
#[derive(Debug)]
pub struct Short {
    built: Built,
    answered: AtomicBool,
}

impl Short {
    /// The pass's prompt within `max_bytes`; `None` when none can be built.
    pub fn of(pass: &Pass<'_>, max_bytes: usize) -> Option<Self> {
        let built = dream_prompt::build(&input_of(pass), &pass.caps.within_bytes(max_bytes)).ok()?;
        Some(Self { built, answered: AtomicBool::new(false) })
    }

    pub fn prompt(&self) -> &str {
        &self.built.prompt
    }

    pub fn is_answered(&self) -> bool {
        self.answered.load(Ordering::Relaxed)
    }

    /// The answer the call returns is to this prompt.
    pub fn answered(&self) {
        self.answered.store(true, Ordering::Relaxed);
    }
}

fn input_of<'a>(pass: &Pass<'a>) -> Input<'a> {
    Input {
        dream_id: pass.dream_id,
        memory_kind: pass.memory_kind,
        files: pass.files,
        sessions: pass.sessions,
        protected: pass.protected,
        lessons: pass.lessons,
        offers: pass.offers,
        targets: pass.targets,
        routing: pass.routing,
    }
}

/// Where the dream is when `run` returns.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum End {
    /// Proposal recorded, waiting for a person: how many operations, and how many the check dropped.
    Ready { ops: usize, dropped: usize },
    Held(String),
    Failed(String),
    /// The dream was no longer queued (another caller took it), so nothing ran.
    NotQueued,
    /// Both checks passed `approved` operations and stopped `refused`; the dream is `checking`, waiting for the caller to
    /// apply the approved ones (`Checker::autonomous`).
    Checked { approved: usize, refused: usize, dropped: usize },
    /// A check stopped the whole pass (the dream is `refused`): nothing is applied.
    Refused(String),
    /// The proposal was empty: nothing to change, recorded as applied whatever the pass's mode.
    Nothing { dropped: usize },
}

/// The second model of a pass (SPEC_DREAMS_V2 §3.2). With it, a pass records its operations, has them checked by a model
/// of another maker and records each operation's verdict; without it a pass is v1's.
pub struct Checker<G> {
    /// Who makes the proposer's model and the checker's ("anthropic", "openai"). They must differ and be known: the pass
    /// is held before any call is made when they do not.
    pub proposer_family: String,
    pub checker_family: String,
    /// The checker's model, kept with each operation's verdict.
    pub model: String,
    /// `true`: a pass whose checks pass is left `checking` for the caller to apply, and a pass the checker cannot read
    /// is refused. `false` (review first): the verdicts are recorded and the dream waits `ready` for a person; a checker
    /// that cannot be read leaves the operations `unchecked`.
    pub autonomous: bool,
    /// Set once the proposer has answered: `false` means that model has not earned autonomy, so the pass is checked and waits for
    /// a person whatever `autonomous` says. `None`: the caller knew before the call.
    pub proposer_trusted: Option<std::sync::Arc<std::sync::atomic::AtomicBool>>,
    /// What the checker's call costs, when its route is priced: the call is held back when the proposer's cost and the most the
    /// check could cost would pass the pass's cap. `None`: no price known.
    pub price: Option<CheckerPrice>,
    /// Whether the proposer's call has a price. A priced proposer is paid before the check is reserved, so a check that
    /// could never fit the cap holds the pass before anything is called.
    pub proposer_priced: bool,
    /// Makes the checker's call: the prompt in, the answer out.
    pub call: G,
}

/// A priced checker: its prices per million tokens and the most tokens it may answer with.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CheckerPrice {
    pub input_per_million: f64,
    pub output_per_million: f64,
    pub max_output_tokens: u64,
}

impl<G> Checker<G> {
    /// Whether a pass that passes its checks is applied on its own.
    fn autonomous(&self) -> bool {
        self.autonomous && self.proposer_trusted.as_ref().is_none_or(|t| t.load(std::sync::atomic::Ordering::Relaxed))
    }
}

/// The type of "no checker", for a pass that has none.
type NoCall = fn(String) -> std::future::Ready<Result<ModelAnswer, CallFailed>>;

fn read_set_json(built: &Built) -> String {
    let rows: Vec<_> = built
        .sources
        .iter()
        .map(|s| serde_json::json!({ "kind": s.label, "name": s.name, "bytes": s.text.len() }))
        .collect();
    serde_json::Value::Array(rows).to_string()
}

/// What the pass read and what the call used, written when the call ends. An unknown dream is an error, not a no-op.
fn record_result(store: &Store, dream_id: &str, built: &Built, caps_hit: &[String], used: &ModelAnswer) -> Result<(), String> {
    let result = DreamResult {
        model: used.model.clone(),
        account_id: used.account_id.clone(),
        read_set: read_set_json(built),
        caps_hit: serde_json::json!(caps_hit).to_string(),
        input_tokens: used.input_tokens as i64,
        output_tokens: used.output_tokens as i64,
        cost: used.cost_usd,
    };
    if store.dream_set_result(dream_id, &result).map_err(|e| e.to_string())? {
        Ok(())
    } else {
        Err(format!("dream {dream_id} is not in the record"))
    }
}

/// A pass's time: the `now_ms` it was started with, moved on by the time it has run since, so that an end is stamped
/// when it happens. A pass can wait a long while for its model or assistant.
#[derive(Clone, Copy)]
struct Clock {
    start_ms: i64,
    began: std::time::Instant,
}

impl Clock {
    fn stamp(&self) -> i64 {
        self.start_ms + self.began.elapsed().as_millis() as i64
    }
}

fn finish(store: &Store, dream_id: &str, to: &str, detail: &str, now_ms: i64) -> Result<(), String> {
    let moved = store.dream_move(dream_id, state::RUNNING, to, detail, "", now_ms).map_err(|e| e.to_string())?;
    if moved { Ok(()) } else { Err(format!("dream {dream_id} was not running when it ended")) }
}

/// Run one queued dream. `call` receives the prompt and makes the model call; it is not called when a rule holds the
/// pass back. An `Err` is a store failure the caller should log: the dream is moved to `failed` on a best effort, so
/// it does not stay `running` (nothing moves a running dream back to the queue).
pub async fn run<F, Fut>(store: &Store, pass: &Pass<'_>, now_ms: i64, call: F) -> Result<End, String>
where
    F: FnOnce(String) -> Fut,
    Fut: Future<Output = Result<ModelAnswer, CallFailed>>,
{
    run_with(store, pass, now_ms, call, None::<Checker<NoCall>>).await
}

/// `run`, with the second check when `checker` is given.
pub async fn run_with<F, Fut, G, GFut>(store: &Store, pass: &Pass<'_>, now_ms: i64, call: F, checker: Option<Checker<G>>) -> Result<End, String>
where
    F: FnOnce(String) -> Fut,
    Fut: Future<Output = Result<ModelAnswer, CallFailed>>,
    G: FnOnce(String) -> GFut,
    GFut: Future<Output = Result<ModelAnswer, CallFailed>>,
{
    if !store.dream_move(pass.dream_id, state::QUEUED, state::RUNNING, "", "", now_ms).map_err(|e| e.to_string())? {
        return Ok(End::NotQueued);
    }
    let clock = Clock { start_ms: now_ms, began: std::time::Instant::now() };
    let ended = run_started(store, pass, clock, call, checker).await;
    if let Err(why) = &ended {
        // Best effort: if the store is what failed, this may fail too, and the caller has the error to log. A pass that
        // had reached `checking` is failed from there.
        let note = format!("the record could not be written: {why}");
        if finish(store, pass.dream_id, state::FAILED, &note, clock.stamp()).is_err() {
            let _ = store.dream_move(pass.dream_id, state::CHECKING, state::FAILED, &note, "", clock.stamp());
        }
    }
    ended
}

/// The dream is `running`.
async fn run_started<F, Fut, G, GFut>(store: &Store, pass: &Pass<'_>, clock: Clock, call: F, checker: Option<Checker<G>>) -> Result<End, String>
where
    F: FnOnce(String) -> Fut,
    Fut: Future<Output = Result<ModelAnswer, CallFailed>>,
    G: FnOnce(String) -> GFut,
    GFut: Future<Output = Result<ModelAnswer, CallFailed>>,
{
    let built = match dream_prompt::build(&input_of(pass), &pass.caps) {
        Ok(b) => b,
        Err(Refused::Nothing) => {
            finish(store, pass.dream_id, state::HELD, "nothing to read", clock.stamp())?;
            return Ok(End::Held("nothing to read".into()));
        }
        Err(e) => {
            let why = format!("the prompt was not built: {e:?}");
            finish(store, pass.dream_id, state::FAILED, &why, clock.stamp())?;
            return Ok(End::Failed(why));
        }
    };
    if let Some(why) = checker.as_ref().and_then(|c| held_before_sending(c, pass.caps.max_pass_micro_usd)) {
        finish(store, pass.dream_id, state::HELD, &why, clock.stamp())?;
        return Ok(End::Held(why));
    }
    let answer = match call(built.prompt.clone()).await {
        Ok(a) => a,
        Err(e) => {
            if let Some(spent) = &e.spent {
                record_result(store, pass.dream_id, &built, &built.caps_hit, spent)?;
            }
            if e.skip {
                let why = format!("skipped: {}", e.reason);
                finish(store, pass.dream_id, state::HELD, &why, clock.stamp())?;
                return Ok(End::Held(why));
            }
            let why = format!("the model call failed: {}", e.reason);
            finish(store, pass.dream_id, state::FAILED, &why, clock.stamp())?;
            return Ok(End::Failed(why));
        }
    };
    let built = pass.short.filter(|s| s.is_answered()).map_or(&built, |s| &s.built);

    let omitted: Vec<String> =
        pass.files.iter().filter(|f| !built.included.iter().any(|i| i.name == f.name)).map(|f| f.name.clone()).collect();
    let judged = judge(pass, built, &omitted, &answer.text);
    record_result(store, pass.dream_id, built, &judged.caps_hit, &answer)?;
    if judged.checked.is_ok() {
        record_settled(store, pass.dream_id, &judged.settled, clock.start_ms)?;
        record_gives(store, pass, &judged.planned, clock.start_ms)?;
        record_pointers(store, pass.dream_id, &judged.pointed)?;
        pollination_global::record(store, pass.dream_id, pass.source_agent, &judged.proposed, clock.start_ms);
    }

    match judged.checked {
        Err(why) => {
            let why = format!("the answer was refused: {why}");
            finish(store, pass.dream_id, state::FAILED, &why, clock.stamp())?;
            Ok(End::Failed(why))
        }
        Ok(outcome) => match checker {
            None => {
                if outcome.ops.is_empty() {
                    start_checking(store, pass.dream_id, clock)?;
                    return end_with_nothing(store, pass.dream_id, outcome.dropped.len(), clock);
                }
                store.dream_ops_insert(pass.dream_id, &outcome.ops).map_err(|e| e.to_string())?;
                mark_srv_ops(store, pass.dream_id, &built.included, &outcome.ops)?;
                finish(store, pass.dream_id, state::READY, "", clock.stamp())?;
                Ok(End::Ready { ops: outcome.ops.len(), dropped: outcome.dropped.len() })
            }
            Some(c) => {
                // The proposer's call used the pass's whole budget: the check is not made, and nothing is applied.
                if super::dream_budget::pass_cap_reached(answer.cost_usd, pass.caps.max_pass_micro_usd) {
                    let why = super::dream_schedule::hold::PASS_BUDGET.to_string();
                    finish(store, pass.dream_id, state::HELD, &why, clock.stamp())?;
                    return Ok(End::Held(why));
                }
                // And the check is not made when, at its worst, it would take the pass past the cap.
                if check_would_pass_the_cap(pass, built, &omitted, &outcome, c.price, answer.cost_usd) {
                    let why = super::dream_schedule::hold::PASS_BUDGET.to_string();
                    finish(store, pass.dream_id, state::HELD, &why, clock.stamp())?;
                    return Ok(End::Held(why));
                }
                check_and_record(store, pass, built, &omitted, outcome, c, clock).await
            }
        },
    }
}

/// Why a pass with this checker is held before anything is sent: its two models are from one maker or a maker is not
/// known, or no proposal could be checked within the cap.
fn held_before_sending<G>(checker: &Checker<G>, cap_micro_usd: u64) -> Option<String> {
    if let Err(why) = dream_check::different_providers(&checker.proposer_family, &checker.checker_family) {
        return Some(format!("no second provider: {why}"));
    }
    let too_dear = checker.proposer_priced && checker.price.is_some_and(|p| check_can_never_fit(p, cap_micro_usd));
    too_dear.then(|| super::dream_schedule::hold::CHECKER_TOO_DEAR.to_string())
}

/// Whether the most the checker's answer alone could cost reaches the cap: no proposal could then be checked.
fn check_can_never_fit(price: CheckerPrice, cap_micro_usd: u64) -> bool {
    let answer = super::dream_budget::call_usd(0, price.max_output_tokens, price.input_per_million, price.output_per_million);
    super::dream_budget::pass_cap_reached(Some(answer), cap_micro_usd)
}

/// Whether the proposer's cost and the most the checker could cost on this proposal would reach the pass's cap. A proposer
/// with no price, a checker with none, or a proposal the checker would be shown nothing of, never does.
fn check_would_pass_the_cap(
    pass: &Pass<'_>,
    built: &Built,
    omitted: &[String],
    outcome: &dream_proposal::Outcome,
    price: Option<CheckerPrice>,
    spent_usd: Option<f64>,
) -> bool {
    let (Some(price), Some(spent)) = (price, spent_usd) else { return false };
    let (mut clean, _) = dream_check::split_flagged(outcome.ops.clone());
    let notes = dream_index_repair::with_new(&built.included, &outcome.ops);
    clean.retain(|o| !dream_index_repair::only_adds_srv_lines(o, &notes));
    if clean.is_empty() {
        return false;
    }
    let prompt = dream_check::build_beside(pass.dream_id, &clean, &outcome.ops, &built.included, omitted);
    let tokens = agentmux_common::tokens::estimate_tokens(&prompt.text);
    let worst = super::dream_budget::call_usd(tokens, price.max_output_tokens, price.input_per_million, price.output_per_million);
    super::dream_budget::pass_cap_reached(Some(spent + worst), pass.caps.max_pass_micro_usd)
}

/// What an answer came to once it was held to the rules.
struct Judged {
    /// The checked proposal, or why the whole answer was refused.
    checked: Result<dream_proposal::Outcome, String>,
    /// What was decided about the offers the pass carried.
    settled: Vec<Settled>,
    /// The offers this pass will make: notes it gave to agents on their shortlists.
    planned: Vec<Planned>,
    /// Each handed-over offer and the operation of this pass that replaces its fact with a pointer.
    pointed: Vec<(String, String)>,
    /// The entries a lessons pass proposes for Global Memory: a person reads each one in a Global dream of its own.
    proposed: Vec<Proposed>,
    /// What the entry says: what the input cap left out, what a rule dropped, the offers not decided, what the model also said.
    caps_hit: Vec<String>,
}

/// Hold the model's answer to the rules. What the model said about the offers it was shown is held to them too: srv builds the
/// notes for a keep or a merge and they go through the same checks as the model's own operations; a decline changes no note.
fn judge(pass: &Pass<'_>, built: &Built, omitted: &[String], answer_text: &str) -> Judged {
    let ctx = Context {
        files: &built.included,
        omitted,
        sources: &built.sources,
        protected: pass.protected,
        max_file_bytes: pass.max_file_bytes,
        max_ops: pass.caps.max_ops,
        lessons: pass.lessons,
        global: pass.memory_kind == crate::backend::storage::dreams::memory_kind::GLOBAL,
    };
    let carried: Vec<Offered<'_>> = pass.offers.iter().filter(|o| built.offers.iter().any(|id| id == o.id)).copied().collect();
    let mut settled: Vec<Settled> = Vec::new();
    let mut undecided: Vec<String> = Vec::new();
    let mut checked = dream_proposal::validate(answer_text, pass.dream_id, &ctx)
        .map(|mut outcome| {
            if !carried.is_empty() {
                let first = outcome.ops.len() + outcome.dropped.len();
                let s = pollination_receive::settle(&outcome.decisions, &carried, pass.today, pass.dream_id, first, &touched_by(&outcome.ops), &ctx);
                outcome.ops.extend(s.ops);
                settled = s.settled;
                undecided = s.dropped.into_iter().map(|(id, why)| format!("offer {id} not decided: {why}")).collect();
            }
            outcome
        })
        .and_then(|outcome| dream_invariants::apply_rules(outcome, &built.included, omitted))
        .map(|outcome| pollination_hold::apply(outcome, pass.held));
    let mut caps_hit = built.caps_hit.clone();
    if let Ok(o) = &checked {
        // A keep or a merge whose operation a rule then dropped is not decided: the offer stays open.
        settled.retain(|s| match &s.op_id {
            None => true,
            Some(id) => o.ops.iter().any(|x| x.id == *id),
        });
        caps_hit.extend(o.dropped.iter().map(|d| format!("operation {} dropped: {}", d.index, d.why)));
        caps_hit.extend(undecided);
        if !o.note.trim().is_empty() {
            caps_hit.push(format!("the model also said: {}", o.note.chars().take(300).collect::<String>()));
        }
    }
    let mut planned = Vec::new();
    if let Ok(o) = &checked {
        let (plan, dropped) = pollination_give::plan(&o.gives, &built.included, &built.targets);
        planned = plan;
        caps_hit.extend(dropped.into_iter().map(|(file, why)| format!("give of {file} dropped: {why}")));
    }
    let mut pointed = Vec::new();
    if let Ok(o) = &mut checked {
        // Before the pointers, which take a fact out on purpose: a receiver holds it.
        let archives = pass.memory_kind != crate::backend::storage::dreams::memory_kind::GLOBAL;
        dream_guard::flag_losses(&built.included, omitted, &mut o.ops, archives);
        let p = pollination_pointer::plan(pass.pointers, pass.dream_id, o.ops.len() + o.dropped.len(), &touched_by(&o.ops), &ctx);
        o.ops.extend(p.ops);
        pointed = p.linked;
        caps_hit.extend(p.dropped.into_iter().map(|(id, why)| format!("pointer for offer {id} not written: {why}")));
    }
    // The index's line for a note it does not name is srv's to write, not the model's (§3.1 rule 2). A lessons pass tidies
    // nothing.
    if let (Ok(o), false) = (&mut checked, pass.lessons) {
        dream_index_repair::apply(o, &built.included, pass.protected, pass.max_file_bytes, pass.dream_id);
    }
    // Only srv's own line is left: nothing the pass read reached memory, and its record says so, as with nothing left at all.
    if let Ok(o) = &checked {
        let notes = dream_index_repair::with_new(&built.included, &o.ops);
        if !o.dropped.is_empty() && !o.ops.is_empty() && o.ops.iter().all(|x| dream_index_repair::only_adds_srv_lines(x, &notes)) {
            caps_hit.push(NOTHING_LEFT.to_string());
        }
    }
    let mut proposed = Vec::new();
    if let (Ok(o), true) = (&checked, pass.lessons && pass.routing) {
        let (kept, dropped) = pollination_global::plan(&o.globals, &built.sources, pass.global_titles);
        proposed = kept;
        caps_hit.extend(dropped.into_iter().map(|(title, why)| format!("the proposal {title:?} for Global Memory was dropped: {why}")));
    }
    Judged { checked, settled, planned, pointed, proposed, caps_hit }
}

/// The files operations name: the ones they write and the ones a merge takes from.
fn touched_by(ops: &[DreamOp]) -> Vec<String> {
    let mut used: Vec<String> = Vec::new();
    for o in ops {
        used.push(o.filename.clone());
        used.extend(serde_json::from_str::<Vec<String>>(&o.merged_from).unwrap_or_default());
    }
    used
}

/// Tie each pointer a pass wrote to its offer, so a receiver's undo can undo it too and the pass does not write it again.
fn record_pointers(store: &Store, dream_id: &str, pointed: &[(String, String)]) -> Result<(), String> {
    for (offer_id, op_id) in pointed {
        store.offer_set_pointer(offer_id, dream_id, op_id).map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// Record what a pass decided about its offers: a decline is the offer's end (the source's next pass is told why); a keep or a
/// merge is tied to the operation that carries it out, and the offer moves when that operation is applied.
fn record_settled(store: &Store, dream_id: &str, settled: &[Settled], now_ms: i64) -> Result<(), String> {
    for s in settled {
        match (s.verb, &s.op_id) {
            (Verb::Decline, _) => {
                let outcome = OfferOutcome { reason: &s.reason, receiver_dream_id: dream_id, ..Default::default() };
                store.offer_move(&s.offer_id, offer_state::DECLINED, &outcome, now_ms).map_err(|e| e.to_string())?;
            }
            (_, Some(op_id)) => {
                store.offer_link(&s.offer_id, dream_id, op_id).map_err(|e| e.to_string())?;
            }
            (_, None) => {}
        }
    }
    Ok(())
}

/// Place the offers a pass will make. The store holds the caps and the no-echo rule: an offer it refuses is noted on the pass and
/// the others still go.
/// Places the notes this pass gives to other agents. Per the pollination spec (§4, P1d) the offer is made when the pass is
/// recorded, before the second-provider check or a person's review of the pass's own operations: it changes nothing in the
/// source's memory, and the receiver's own pass holds it to the same checks; the second check here is over the operations.
fn record_gives(store: &Store, pass: &Pass<'_>, planned: &[Planned], now_ms: i64) -> Result<(), String> {
    for p in planned {
        let n = NewOffer {
            source_agent: pass.source_agent,
            receiver_agent: &p.to,
            source_note: &p.file,
            source_version: &p.version,
            text: &p.text,
            kind: if p.kind == Kind::Pointer { offer_kind::POINTER } else { offer_kind::FACT },
            intent: p.intent,
            reason: &p.reason,
            source_dream_id: pass.dream_id,
            source_op_id: "",
            now_ms,
        };
        if let Placed::Refused(why) = store.offer_place(&n).map_err(|e| e.to_string())? {
            let _ = store.dream_note(pass.dream_id, &format!("{} was not offered to {}: {why}", p.file, p.to));
        }
    }
    Ok(())
}

fn problems_json(v: &Verdict) -> String {
    let rows: Vec<_> = v
        .problems
        .iter()
        .map(|p| serde_json::json!({ "kind": p.kind, "quote": p.quote, "checked": p.checked, "note": p.note }))
        .collect();
    serde_json::Value::Array(rows).to_string()
}

fn move_from_checking(store: &Store, id: &str, to: &str, detail: &str, now_ms: i64) -> Result<(), String> {
    let by = if matches!(to, state::READY) { "" } else { "auto" };
    if store.dream_move(id, state::CHECKING, to, detail, by, now_ms).map_err(|e| e.to_string())? {
        Ok(())
    } else {
        Err(format!("dream {id} was not checking when it ended"))
    }
}

/// The proposal of a `running` dream is recorded: it is `checking` from here.
fn start_checking(store: &Store, id: &str, clock: Clock) -> Result<(), String> {
    if store.dream_move(id, state::RUNNING, state::CHECKING, "", "", clock.stamp()).map_err(|e| e.to_string())? {
        Ok(())
    } else {
        Err(format!("dream {id} was not running when its proposal was recorded"))
    }
}

/// What a pass's record says when it proposed changes and the rules dropped every one: it ends applied like a pass that
/// proposed none, and the history has to tell the two apart.
pub const NOTHING_LEFT: &str = "every proposed change was dropped";

/// End a `checking` dream that has no operation. It is applied, never `ready`: a dream waiting for a person holds up the
/// agent's next passes, and here there is nothing to decide.
fn end_with_nothing(store: &Store, id: &str, dropped: usize, clock: Clock) -> Result<End, String> {
    if dropped > 0 {
        store.dream_note(id, NOTHING_LEFT).map_err(|e| e.to_string())?;
    }
    move_from_checking(store, id, state::APPLIED, "", clock.stamp())?;
    Ok(End::Nothing { dropped })
}

/// With no second check there are no verdicts, so srv's own operations are marked as its own here: undoing one says
/// nothing of the proposer.
fn mark_srv_ops(store: &Store, id: &str, read: &[MemoryFile], ops: &[DreamOp]) -> Result<(), String> {
    let notes = dream_index_repair::with_new(read, ops);
    let own: Vec<OpCheck> = ops.iter().filter(|o| dream_index_repair::only_adds_srv_lines(o, &notes)).map(|o| OpCheck::approved(&o.id, "[]", "")).collect();
    if own.is_empty() {
        return Ok(());
    }
    store.dream_checks_insert(id, &own).map_err(|e| e.to_string())
}

/// Once the rest is ruled on: a line srv added to the index for a note whose operation was refused is taken out, wherever it
/// stands, and srv's own operations are approved, or refused when nothing of them is left. Added to `checks`; returns the
/// number approved.
fn srv_checks(store: &Store, own: &[DreamOp], all: &[DreamOp], read: &[MemoryFile], checks: &mut Vec<OpCheck>) -> Result<usize, String> {
    let applies: Vec<DreamOp> = all.iter().filter(|o| !checks.iter().any(|c| c.op_id == o.id && c.outcome == verdict::REFUSED)).cloned().collect();
    let there = dream_invariants::after(read, &applies);
    let notes = dream_index_repair::with_new(read, all);
    let mut approved = 0;
    for o in all.iter().filter(|o| o.filename == dream_prompt::INDEX_NAME) {
        let text = dream_index_repair::without_absent(o, &notes, &there);
        let srvs = own.iter().any(|x| x.id == o.id);
        if srvs && text.trim_end() == o.base_text.trim_end() {
            checks.push(OpCheck::refused(&o.id, verdict::BY_RULE, "it names a note the pass did not add", "[]", ""));
            continue;
        }
        if text != o.new_text {
            store.dream_op_set_new_text(&o.id, &text).map_err(|e| e.to_string())?;
        }
        if srvs {
            approved += 1;
            checks.push(OpCheck::approved(&o.id, "[]", ""));
        }
    }
    Ok(approved)
}

/// The proposal is valid: record its operations, have them checked and record what each check said. The dream is `running`
/// when this starts and never `running` when it returns.
async fn check_and_record<G, GFut>(
    store: &Store,
    pass: &Pass<'_>,
    built: &Built,
    omitted: &[String],
    outcome: dream_proposal::Outcome,
    checker: Checker<G>,
    clock: Clock,
) -> Result<End, String>
where
    G: FnOnce(String) -> GFut,
    GFut: Future<Output = Result<ModelAnswer, CallFailed>>,
{
    let id = pass.dream_id;
    let dropped = outcome.dropped.len();
    let all = outcome.ops;
    // Read once, before the checker's call takes `checker.call`: the proposer has answered, so the flag is final.
    let autonomous = checker.autonomous();
    store.dream_ops_insert(id, &all).map_err(|e| e.to_string())?;
    start_checking(store, id, clock)?;
    if all.is_empty() {
        return end_with_nothing(store, id, dropped, clock);
    }

    let (clean, flagged) = dream_check::split_flagged(all.clone());
    // A flagged operation is one only a person applies. A pass that applies on its own refuses it; a pass for review leaves
    // it for that person, who is who applies it.
    let mut checks: Vec<OpCheck> = flagged
        .iter()
        .map(|r| if autonomous { OpCheck::refused(&r.op_id, verdict::BY_FLAG, &r.why, "[]", "") } else { OpCheck::unchecked(&r.op_id, &r.why) })
        .collect();
    // Lines srv wrote itself are not a model's to be checked.
    let notes = dream_index_repair::with_new(&built.included, &all);
    let (own, clean): (Vec<_>, Vec<_>) = clean.into_iter().partition(|o| dream_index_repair::only_adds_srv_lines(o, &notes));
    let mut approved = 0;
    // `Some(why)`: the checker could not be read, so none of the clean operations was checked.
    let mut unreadable: Option<String> = None;
    let mut read = false;
    if !clean.is_empty() {
        let prompt = dream_check::build_beside(id, &clean, &all, &built.included, omitted);
        match (checker.call)(prompt.text.clone()).await {
            Err(e) => {
                if let Some(spent) = &e.spent {
                    add_usage(store, id, spent)?;
                }
                unreadable = Some(format!("{}: {}", verdict::CHECK_FAILED, e.reason));
            }
            Ok(answer) => {
                add_usage(store, id, &answer)?;
                let decided = dream_check::parse(&answer.text, &prompt.expected).and_then(|verdicts| {
                    read = true;
                    dream_check::decide(&built.included, omitted, clean.clone(), &own, &verdicts).map(|d| (verdicts, d))
                });
                match decided {
                    Err(why) => unreadable = Some(format!("{}: {why}", verdict::CHECK_FAILED)),
                    Ok((verdicts, (kept, refused))) => {
                        let problems_of = |op_id: &str| verdicts.iter().find(|v| v.op_id == op_id).map(problems_json).unwrap_or_else(|| "[]".into());
                        for o in &clean {
                            if let Some(r) = refused.iter().find(|r| r.op_id == o.id) {
                                let by = if verdicts.iter().any(|v| v.op_id == o.id && !v.approved) { verdict::BY_CHECKER } else { verdict::BY_RULE };
                                checks.push(OpCheck::refused(&o.id, by, &r.why, &problems_of(&o.id), &checker.model));
                            } else if kept.iter().any(|k| k.id == o.id) {
                                approved += 1;
                                checks.push(OpCheck::approved(&o.id, &problems_of(&o.id), &checker.model));
                            }
                        }
                    }
                }
            }
        }
    }
    if let Some(why) = &unreadable {
        for o in clean.iter().chain(&own) {
            checks.push(if autonomous { OpCheck::refused(&o.id, verdict::BY_CHECKER, why, "[]", &checker.model) } else { OpCheck::unchecked(&o.id, why) });
        }
    } else {
        approved += srv_checks(store, &own, &all, &built.included, &mut checks)?;
    }
    // The record keeps the operations in the order they were proposed.
    checks.sort_by_key(|c| all.iter().position(|o| o.id == c.op_id).unwrap_or(usize::MAX));
    store.dream_checks_insert(id, &checks).map_err(|e| e.to_string())?;

    let refused = all.len() - approved;
    if !autonomous {
        move_from_checking(store, id, state::READY, "", clock.stamp())?;
        return Ok(End::Ready { ops: all.len(), dropped });
    }
    if approved == 0 {
        // Only a pass nobody judged says "check failed" itself: it is one that did not read the memory (`Dream::check_failed`).
        let why = match unreadable {
            Some(why) if read => format!("no operation passed the checks ({why})"),
            Some(why) => why,
            None => "no operation passed the checks".to_string(),
        };
        move_from_checking(store, id, state::REFUSED, &why, clock.stamp())?;
        return Ok(End::Refused(why));
    }
    Ok(End::Checked { approved, refused, dropped })
}

/// Add what a second call used to the dream's totals.
fn add_usage(store: &Store, id: &str, used: &ModelAnswer) -> Result<(), String> {
    store.dream_add_usage(id, used.input_tokens as i64, used.output_tokens as i64, used.cost_usd).map_err(|e| e.to_string())?;
    Ok(())
}

#[cfg(test)]
#[path = "dream_runner_tests.rs"]
mod tests;
