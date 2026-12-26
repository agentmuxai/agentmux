// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! "Dream now" for all agents (Mind → Dreams → Passes): what it would do, queueing it, how far the last one got, and
//! stopping it. Its passes are ordinary person passes, so the schedule, the groups' runners and every money limit apply to
//! them as to one the person queues alone. Unlike that one, an agent with nothing new, one with a pass open or waiting for
//! the person, and one set never to dream are left out.

use std::collections::{HashMap, HashSet};

use serde_json::Value;

use super::dream_run::{Settings, Spend, Via};
use super::dream_triggers::{memory_state, MemoryState};
use crate::server::assistant::dream_pass;
use super::AppState;
use crate::server::assistant::dream_inflight::{request_stop, waiting_for_claim};
use crate::backend::memory::dream_budget;
use crate::backend::memory::dream_groups::{parse_groups, Group, Place, SETTING_GROUPS};
use crate::backend::memory::dream_runners::Kind;
use crate::backend::memory::dream_schedule::hold;
use crate::backend::rpc_types::{DreamAllPlan, DreamBatch, DreamLeftOut, DreamLeftOutReason};
use crate::backend::storage::dream_runs::RunFilter;
use crate::backend::storage::dreams::{memory_kind, state as dstate, trigger, Dream};
use crate::backend::storage::AgentDefinition;

/// What a pass of "All agents" is recorded as asked by: this, who asked (`person`, or the agent's slug), `@` and the
/// time its batch began, as `all:person@1800000000000`.
pub(crate) const BATCH_PREFIX: &str = "all:";
/// The hold reason of a pass Stop ended before it started; one stopped while it waited for an assistant records
/// `skipped: stopped`, as every skipped pass does.
pub(crate) const STOPPED: &str = "stopped";
/// The states of a pass that has not ended.
const OPEN_STATES: [&str; 3] = [dstate::QUEUED, dstate::RUNNING, dstate::CHECKING];
/// The span the usual cost of a pass is taken from.
const COST_LOOK_MS: i64 = 7 * dream_budget::WINDOW_MS;

/// Who "All agents" would queue a pass for, and how many it leaves out for each reason.
struct Split {
    queue: Vec<AgentDefinition>,
    left_out: Vec<DreamLeftOut>,
}

fn split(state: &AppState, extra: &HashMap<String, Value>) -> Result<Split, String> {
    use DreamLeftOutReason as Why;
    const L: &str = "dream.all";
    let agents = state.mstore.agent_def_list().map_err(|e| format!("{L}: the agents could not be listed: {e}"))?;
    let mut queue = Vec::new();
    let mut counts = [(Why::Unchanged, 0u32), (Why::Empty, 0), (Why::Waiting, 0), (Why::Open, 0), (Why::Never, 0)];
    // A retired agent is hidden, and dreams no more.
    for agent in agents.into_iter().filter(|a| a.is_seeded == 0 && a.user_hidden == 0) {
        let why = if super::dream_scope::place_in(state, extra, &agent) == Place::Never {
            Some(Why::Never)
        } else {
            let dreams = state
                .id_store
                .dream_list(Some(memory_kind::PERSONAL), Some(&agent.id), None, 50)
                .map_err(|e| format!("{L}: store: {e}"))?;
            if dreams.iter().any(is_open) {
                Some(Why::Open)
            } else if dreams.iter().any(|d| d.state == dstate::READY) {
                Some(Why::Waiting)
            } else {
                match memory_state(state, &agent.id) {
                    Ok(MemoryState::Changed) => None,
                    Ok(MemoryState::Unchanged) => Some(Why::Unchanged),
                    Ok(MemoryState::Empty) => Some(Why::Empty),
                    Err(e) => {
                        tracing::warn!(agent = %agent.id, "{L}: the memory could not be read: {e}");
                        Some(Why::Empty)
                    }
                }
            }
        };
        match why {
            None => queue.push(agent),
            Some(why) => counts.iter_mut().filter(|(w, _)| *w == why).for_each(|(_, n)| *n += 1),
        }
    }
    let left_out = counts.into_iter().filter(|(_, n)| *n > 0).map(|(reason, count)| DreamLeftOut { reason, count }).collect();
    Ok(Split { queue, left_out })
}

fn is_open(d: &Dream) -> bool {
    matches!(d.state.as_str(), dstate::QUEUED | dstate::RUNNING | dstate::CHECKING)
}

/// Queue a pass for every agent the plan covers, recorded as asked by `asked_by`. Returns how many were queued.
pub(crate) fn queue_all(state: &AppState, asked_by: &str, now_ms: i64) -> Result<u32, String> {
    // One at a time, so that two starts at once can't both find an agent with nothing open.
    static STARTING: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _one = STARTING.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let extra = state.config_watcher.get_settings().extra;
    // A start while passes of an earlier one are still open joins that batch: one count and one Stop until all of it is done.
    let open = asked_since(state, i64::MAX)?;
    let began = open.iter().map(batch_began).max().unwrap_or(now_ms);
    let requested_by = format!("{BATCH_PREFIX}{asked_by}@{began}");
    let mut queued = 0;
    for agent in split(state, &extra)?.queue {
        match super::dream_run::queue_dream_by(state, &agent.id, trigger::PERSON, "", &requested_by, now_ms) {
            Ok(_) => queued += 1,
            Err(e) => tracing::warn!(agent = %agent.id, "dream.all: {e}"),
        }
    }
    Ok(queued)
}

/// The passes of "All agents" created or ended at or after `since_ms`, and every one still open however old.
fn asked_since(state: &AppState, since_ms: i64) -> Result<Vec<Dream>, String> {
    state.id_store.dream_asked(memory_kind::PERSONAL, BATCH_PREFIX, since_ms, &OPEN_STATES).map_err(|e| format!("dream.all: store: {e}"))
}

/// When the batch a pass belongs to began.
fn batch_began(d: &Dream) -> i64 {
    d.requested_by.rsplit_once('@').and_then(|(_, at)| at.parse().ok()).unwrap_or(d.created_at_ms)
}

/// The passes "All agents" speaks for: all of the latest batch, finished ones included, so the count only goes up; and every
/// one still open, so none is left running out of the person's reach. A batch with nothing open is shown for a day after its
/// last pass ended.
fn batch_rows(state: &AppState, now_ms: i64) -> Result<Vec<Dream>, String> {
    let since = now_ms - dream_budget::WINDOW_MS;
    let mut rows = asked_since(state, since)?;
    let Some(latest) = rows.iter().map(batch_began).max() else { return Ok(Vec::new()) };
    if latest < since {
        // It began more than a day ago: some of its finished passes may be older than that too.
        rows = asked_since(state, latest)?;
    }
    rows.retain(|d| is_open(d) || batch_began(d) == latest);
    Ok(rows)
}

/// Whether a pass was held because a limit on money or passes was reached.
fn held_at_limit(reason: &str) -> bool {
    reason == hold::DAILY_CAP
        || reason == hold::NIGHTLY
        || reason.contains("cap_reached")
        || reason.contains("memory passes for the last 24 hours")
}

fn was_stopped(reason: &str) -> bool {
    reason == STOPPED || reason.strip_prefix("skipped: ") == Some(STOPPED)
}

fn batch(state: &AppState, now_ms: i64) -> Result<Option<DreamBatch>, String> {
    let rows = batch_rows(state, now_ms)?;
    if rows.is_empty() {
        return Ok(None);
    }
    let spend = Spend::read(state, now_ms, rows.iter().map(|d| d.agent_id.as_str())).map_err(|e| format!("dream.all: store: {e}"))?;
    let mut b = DreamBatch { total: rows.len() as u32, ..DreamBatch::default() };
    for d in &rows {
        match d.state.as_str() {
            dstate::QUEUED => {
                b.queued += 1;
                // The schedule leaves such a pass queued until the limit frees.
                if spend.fleet >= dream_budget::FLEET_DAY_MICRO_USD || spend.of(&d.agent_id) >= dream_budget::AGENT_DAY_MICRO_USD {
                    b.waiting_for_limit += 1;
                } else {
                    b.open += 1;
                }
            }
            dstate::RUNNING | dstate::CHECKING => {
                b.open += 1;
                if waiting_for_claim(&d.id) {
                    b.queued += 1;
                    b.waiting_for_assistant += 1;
                }
            }
            dstate::READY => b.ready += 1,
            dstate::HELD if was_stopped(&d.hold_reason) => b.stopped += 1,
            dstate::HELD if held_at_limit(&d.hold_reason) => b.left_at_limit += 1,
            _ => {}
        }
    }
    Ok(Some(b))
}

/// Stop the passes of "All agents" that have not started: the queued ones and those only waiting for an assistant.
/// One being worked on finishes. Returns how many.
pub(crate) fn stop_all(state: &AppState, now_ms: i64) -> Result<u32, String> {
    let mut stopped = 0;
    let rows = batch_rows(state, now_ms)?;
    for d in rows.iter().filter(|d| matches!(d.state.as_str(), dstate::RUNNING | dstate::CHECKING) && waiting_for_claim(&d.id)) {
        request_stop(&d.id);
        stopped += 1;
    }
    for d in rows.iter().filter(|d| d.state == dstate::QUEUED) {
        // The loop may have taken it since the list was read: then it runs, and is not counted.
        match state.id_store.dream_move(&d.id, dstate::QUEUED, dstate::HELD, STOPPED, "", now_ms) {
            Ok(true) => stopped += 1,
            Ok(false) => {}
            Err(e) => tracing::warn!(dream = %d.id, "dream.all: not stopped: {e}"),
        }
    }
    Ok(stopped)
}

/// What would propose an agent's pass.
#[derive(Clone, Copy, PartialEq)]
enum Proposer {
    /// The agent's own sign-in or a harness: a plan, with no price.
    Plan,
    /// A connected assistant first, with a paid model after it or none.
    Assistant { then_paid: bool },
    /// A paid model.
    Paid,
}

/// How one agent's pass would be run: who proposes, and where money comes in.
struct How {
    proposer: Proposer,
    /// A paid model is among those that may propose: the listed order, or one that fails, can put it first.
    paid_proposer: bool,
    /// Nothing without a price proposes it, or a paid model checks it: what the limits are likely to stop.
    needs_money: bool,
    /// A paid model checks it, whoever proposes it.
    paid_check: bool,
    /// The connection of the assistant it is offered to before anything else, when it is one.
    assistant_first: Option<String>,
    /// The connections of the assistants its group lists.
    assistants: Vec<String>,
}

impl How {
    /// Whether any call of the pass can be paid, which is what the person is told a cost for.
    fn may_cost(&self) -> bool {
        self.paid_proposer || self.needs_money
    }
}

fn how(group: Option<&Group>, settings: &Settings) -> How {
    let Some(g) = group else {
        let proposer = if settings.via == Via::Bedrock { Proposer::Paid } else { Proposer::Plan };
        let paid_proposer = proposer == Proposer::Paid;
        return How { proposer, paid_proposer, needs_money: paid_proposer || settings.mode.is_some(), paid_check: false, assistant_first: None, assistants: Vec::new() };
    };
    let has = |kind: Kind| g.proposers.iter().any(|r| r.kind == kind);
    let proposer = if has(Kind::Harness) {
        Proposer::Plan
    } else if has(Kind::Assistant) {
        Proposer::Assistant { then_paid: has(Kind::Route) }
    } else {
        Proposer::Paid
    };
    let paid_check = g.checkers.iter().any(|r| r.kind == Kind::Route);
    let needs_money = paid_check || matches!(proposer, Proposer::Paid | Proposer::Assistant { then_paid: true });
    let first = g.proposers.first().filter(|r| g.order == "fixed" && r.kind == Kind::Assistant);
    let assistants = g.proposers.iter().filter(|r| r.kind == Kind::Assistant).map(|r| r.connection.clone()).collect();
    let assistant_first = first.map(|r| r.connection.clone());
    How { proposer, paid_proposer: has(Kind::Route), needs_money, paid_check, assistant_first, assistants }
}

/// A pass only an assistant may propose, with none of its group's connected: it can't run, whatever the limits say.
fn stranded(h: &How, up: &HashSet<&str>) -> bool {
    h.proposer == Proposer::Assistant { then_paid: false } && !h.assistants.iter().any(|c| up.contains(c.as_str()))
}

/// Whether a connected assistant is offered every pass that can run first.
fn assistant_takes_all(hows: &[How], up: &HashSet<&str>) -> bool {
    let mut can_run = hows.iter().filter(|h| !stranded(h, up)).peekable();
    can_run.peek().is_some() && can_run.all(|h| h.assistant_first.as_deref().is_some_and(|c| up.contains(c)))
}

/// How many of the passes that can run have no price the money limits could stop: those with none anywhere, and those a
/// connected assistant is offered first and no paid model checks, while its cap lasts.
fn free_passes(hows: &[How], up: &HashSet<&str>, assistant_left: Option<u64>) -> usize {
    let only = |h: &&How| h.proposer == Proposer::Assistant { then_paid: false };
    let connected = |h: &&How| h.assistants.iter().any(|c| up.contains(c.as_str()));
    let no_price = hows.iter().filter(|h| !h.needs_money && (!only(h) || connected(h))).count();
    let assistant_first = hows
        .iter()
        .filter(|h| h.proposer == Proposer::Assistant { then_paid: true } && !h.paid_check)
        .filter(|h| h.assistant_first.as_deref().is_some_and(|c| up.contains(c)))
        .count();
    // Those only an assistant may run have no other way, so the cap is counted as theirs first.
    let cap_room = assistant_left.map_or(usize::MAX, |left| (left as usize).saturating_sub(hows.iter().filter(only).filter(connected).count()));
    no_price + assistant_first.min(cap_room)
}

/// What the passes of the past week that had a price cost, on average; `None` with none to go by.
fn usual_cost_usd(state: &AppState, now_ms: i64) -> Option<f64> {
    let filter = RunFilter { agent_id: None, runner: None, outcome: None, since_ms: Some(now_ms - COST_LOOK_MS) };
    let runs = state.id_store.dream_runs_list(&filter, 2000).ok()?;
    let mut by_dream: HashMap<&str, f64> = HashMap::new();
    for run in &runs {
        *by_dream.entry(run.dream_id.as_str()).or_default() += super::dream_run_record::counted_usd(run);
    }
    let priced: Vec<f64> = by_dream.into_values().filter(|usd| *usd > 0.0).collect();
    (!priced.is_empty()).then(|| priced.iter().sum::<f64>() / priced.len() as f64)
}

/// The money and pass limits as they bear on the passes `queue` would get.
struct Reach {
    assistant_takes: bool,
    assistant_left: Option<u32>,
    assistant_max: Option<u32>,
    paid_proposals: bool,
    max_cost_usd: Option<f64>,
    likely: Option<u32>,
    no_assistant: u32,
}

fn reach(state: &AppState, extra: &HashMap<String, Value>, queue: &[AgentDefinition], now_ms: i64) -> Result<Reach, String> {
    let settings = super::dream_run::settings(state);
    let groups = parse_groups(extra.get(SETTING_GROUPS)).unwrap_or_default();
    let mut hows = Vec::with_capacity(queue.len());
    let mut used: Vec<&Group> = Vec::new();
    // Whether any agent's pass runs outside every group: its paid calls have no night cap of their own.
    let mut ungrouped = false;
    for agent in queue {
        let group = match super::dream_scope::place_in(state, extra, agent) {
            Place::Group { id, .. } => groups.iter().find(|g| g.id == id && !g.proposers.is_empty()),
            _ => None,
        };
        if let Some(g) = group.filter(|g| !used.iter().any(|u| u.id == g.id)) {
            used.push(g);
        }
        ungrouped |= group.is_none();
        hows.push(how(group, &settings));
    }

    // The connected assistants that would take passes now, and what is left of the cap when the person set one.
    let connections: HashSet<&str> =
        used.iter().flat_map(|g| &g.proposers).filter(|r| r.kind == Kind::Assistant).map(|r| r.connection.as_str()).collect();
    let offers: Vec<(&str, _)> = connections.iter().filter_map(|c| dream_pass::offer(c).ok().map(|entry| (*c, entry))).collect();
    let up_now: HashSet<&str> = offers.iter().map(|(c, _)| *c).collect();
    let all_to_assistant = assistant_takes_all(&hows, &up_now);
    let live: Vec<_> = offers.into_iter().map(|(_, entry)| entry).collect();
    let cap = dream_pass::max_passes(state).filter(|_| !live.is_empty());
    let left: Option<u64> = cap.map(|max| live.iter().map(|e| dream_pass::passes_left(state, e, max).unwrap_or(0)).sum());

    let no_assistant = hows.iter().filter(|h| stranded(h, &up_now)).count();

    // What the paid calls can cost: under the pass cap, the day's cap for all agents and, when every paid runner has one,
    // the runners' own night caps.
    let paid = hows.iter().filter(|h| h.may_cost() && !stranded(h, &up_now)).count();
    let spend = Spend::read(state, now_ms, std::iter::empty()).map_err(|e| format!("dream.all: store: {e}"))?;
    let usd = |micro: u64| micro as f64 / 1_000_000.0;
    let mut room = usd(dream_budget::FLEET_DAY_MICRO_USD.saturating_sub(spend.fleet));
    let routes: HashMap<&str, Option<f64>> = used
        .iter()
        .flat_map(|g| g.proposers.iter().chain(&g.checkers))
        .filter(|r| r.kind == Kind::Route)
        .map(|r| (r.id.as_str(), r.caps.night_usd))
        .collect();
    if !ungrouped && !routes.is_empty() && routes.values().all(Option::is_some) {
        let mut left = 0.0;
        for (id, cap) in &routes {
            let filter = RunFilter { agent_id: None, runner: Some(id), outcome: None, since_ms: Some(now_ms - dream_budget::WINDOW_MS) };
            let runs = state.id_store.dream_runs_list(&filter, 2000).map_err(|e| format!("dream.all: store: {e}"))?;
            let spent: f64 = runs.iter().map(super::dream_run_record::counted_usd).sum();
            left += (cap.unwrap_or(0.0) - spent).max(0.0);
        }
        room = room.min(left);
    }
    let max_cost_usd = (paid > 0).then(|| room.min(paid as f64 * usd(dream_budget::PASS_MICRO_USD)));

    // How many of the passes that can run the limits are likely to reach.
    let waiting_on_cap = hows.iter().filter(|h| h.proposer == Proposer::Assistant { then_paid: false } && !stranded(h, &up_now)).count();
    let over_cap = left.map_or(0, |left| waiting_on_cap.saturating_sub(left as usize));
    let runnable = queue.len() - no_assistant;
    let mut likely = runnable - over_cap;
    if paid > 0 {
        if let Some(cost) = usual_cost_usd(state, now_ms) {
            let free = free_passes(&hows, &up_now, left);
            let paid_fit = (room / cost).floor() as usize;
            likely = likely.min(free + paid_fit);
        }
    }
    Ok(Reach {
        assistant_takes: all_to_assistant,
        assistant_left: left.map(|l| l as u32),
        assistant_max: cap.map(|max| (max * live.len() as u64) as u32),
        paid_proposals: hows.iter().any(|h| h.paid_proposer),
        max_cost_usd,
        likely: (likely < runnable).then_some(likely as u32),
        no_assistant: no_assistant as u32,
    })
}

/// What "All agents" would do now, and how far the last one got.
pub(crate) fn plan(state: &AppState, now_ms: i64) -> Result<DreamAllPlan, String> {
    let extra = state.config_watcher.get_settings().extra;
    let split = split(state, &extra)?;
    let reach = reach(state, &extra, &split.queue, now_ms)?;
    Ok(DreamAllPlan {
        will_dream: split.queue.len() as u32,
        left_out: split.left_out,
        likely_reach: reach.likely,
        no_assistant: reach.no_assistant,
        assistant_takes: reach.assistant_takes,
        assistant_passes_left: reach.assistant_left,
        assistant_passes_max: reach.assistant_max,
        paid_proposals: reach.paid_proposals,
        max_cost_usd: reach.max_cost_usd,
        dreams_on: super::dream_run::settings(state).enabled,
        batch: batch(state, now_ms)?,
    })
}

#[cfg(test)]
#[path = "tests/dream_all_tests.rs"]
mod tests;
