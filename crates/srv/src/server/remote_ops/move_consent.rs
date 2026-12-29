// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The decision on an agent moving to this computer (SPEC_MOVE_AN_AGENT_TO_ANOTHER_COMPUTER section 6.3, step D of the
//! build). An offer that passed its checks is filed here as the `agent_move_in` sensitive request: this computer's super
//! agent reviews it, and the person sees a banner naming the agent, where it comes from, who asked, what it carries and
//! how big it is, with a countdown they can stop. The banner's words come from the source's signed summary, never from
//! anything the offer carries outside it, and say the agent's history is carried as it is.
//!
//! The staging area takes no chunk until the move is **allowed**, and the move is allowed only by this route:
//!
//! - the countdown ending unvetoed runs [`run_after_countdown`], which records the allowance for the attempt that was
//!   shown (a later attempt is a new offer and is asked about again);
//! - a veto, a denial, a withdrawal or an expiry is noticed by [`reconcile`] the next time the source asks where the move
//!   stands, and ends the move there.

use std::collections::{BTreeMap, HashMap};
use std::sync::{Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

use super::{AppState, RemoteCaller, RemoteRefusal};
use crate::backend::agent_move::signed::OfferSummary;
use crate::backend::agent_move::staging::{Counterpart, Staging};
use crate::backend::sensitive_ops::VALUE_MAX;
use crate::backend::sensitive_requests::{registry, Request, Status, REMOTE_OWNER_PREFIX};
use crate::server::app_api::agent_spawn::import::moved::RouteCall;
use super::move_harness::HarnessCall;

/// Moves waiting for an answer at once; the staging area holds fewer, so this is only a bound on the table.
const MAX_HELD: usize = 16;
/// How long a request is kept before its allowance is let go: past the longest countdown and the offer's own lifetime.
const HOLD: Duration = Duration::from_secs(30 * 60);

/// What the request stands for.
struct Held {
    /// The staging area the move is in (its address): one per AgentMux, so a table shared by tests never crosses areas.
    area: usize,
    move_id: String,
    who: Counterpart,
    attempt: u32,
    at: Instant,
}

fn held() -> MutexGuard<'static, HashMap<String, Held>> {
    static HELD: OnceLock<Mutex<HashMap<String, Held>>> = OnceLock::new();
    HELD.get_or_init(|| Mutex::new(HashMap::new())).lock().unwrap_or_else(|e| e.into_inner())
}

fn area_of(staging: &Staging) -> usize {
    std::ptr::from_ref(staging) as usize
}

fn fit(text: &str) -> String {
    if text.chars().count() <= VALUE_MAX {
        return text.to_string();
    }
    let mut cut: String = text.chars().take(VALUE_MAX - 1).collect();
    cut.push('…');
    cut
}

fn size_text(bytes: u64) -> String {
    const MIB: u64 = 1024 * 1024;
    if bytes >= MIB {
        format!("{:.1} MB", bytes as f64 / MIB as f64)
    } else {
        format!("{} KB", bytes.div_ceil(1024).max(1))
    }
}

/// The facts of the banner, from the signed summary.
fn facts(caller: &RemoteCaller, summary: &OfferSummary, route: &RouteCall, harness: &HarnessCall) -> BTreeMap<String, String> {
    let mut carries = if summary.contents.is_empty() { "its definition only".to_string() } else { summary.contents.join("; ") };
    // A harness that is not installed here is said too, after the route (the route is put in front below): the agent will not start until it is.
    if let HarnessCall::Installs(note) = harness {
        carries = format!("{note}; {carries}");
    }
    // What a paid route would bill is said by this computer from the signed route, never from the source's own wording.
    // It comes first: a long list is cut at the end, and who pays must not be what is cut.
    match route {
        RouteCall::None => {}
        RouteCall::Keep(text) | RouteCall::Drop(text) => carries = format!("{text}; {carries}"),
    }
    BTreeMap::from([
        ("agent".to_string(), fit(&summary.agent_name)),
        ("from".to_string(), fit(&caller.machine)),
        // Who asked, as the source signed it: the agent that sends the move may be another than the one that asked.
        ("asked_by".to_string(), fit(&format!("{} ({})", summary.requester, summary.asker_kind))),
        ("runs".to_string(), fit(&crate::server::app_api::agent_spawn::import::runtime::runs_line(&summary.runtime))),
        ("carries".to_string(), fit(&carries)),
        ("size".to_string(), size_text(summary.total_bytes)),
        // The move and the attempt the person is shown, so a higher attempt is a request of its own: a request is joined
        // by its facts, and a joined one would carry an earlier attempt's countdown over to the replacement.
        ("move".to_string(), format!("{} attempt {}", summary.move_id.chars().take(8).collect::<String>(), summary.attempt)),
    ])
}

/// File the request for the person to decide on the offered move, as the agent that made the offer.
pub(super) async fn ask(state: &AppState, caller: &RemoteCaller, who: &Counterpart, summary: &OfferSummary, route: &RouteCall, harness: &HarnessCall) -> Result<(), RemoteRefusal> {
    let owner = format!("{REMOTE_OWNER_PREFIX}{}", caller.actor());
    let reason = format!("move the agent {} to this computer", summary.agent_name);
    // A move that its computer signs for is asked under that computer's name; who asked there is a fact of its own (`asked_by`).
    let named = if crate::backend::lan::swarm_broadcast::is_sender_id(&caller.slug) { caller.machine.clone() } else { caller.actor() };
    let filed = crate::server::sensitive_handlers::file_request(state, &owner, &named, "agent_move_in", &facts(caller, summary, route, harness), &reason)
        .await
        .map_err(RemoteRefusal::failed)?;
    let id = filed.get("id").and_then(serde_json::Value::as_str).unwrap_or_default().to_string();
    if id.is_empty() {
        return Err(RemoteRefusal::failed("the request for the person could not be filed"));
    }
    let staging = state.move_staging.as_deref().ok_or_else(|| RemoteRefusal::new("not_available", "this AgentMux has no staging area for incoming agents"))?;
    // Moves whose requests ended since are ended first, so no entry is let go with its move left waiting.
    settle(staging, None);
    let mut all = held();
    if all.len() >= MAX_HELD && !all.contains_key(&id) {
        drop(all);
        let _ = registry().cancel(&id, &owner, agentmux_common::time::now_ms());
        return Err(RemoteRefusal::new("busy", "too many moves are waiting for an answer here; try again when one has been decided"));
    }
    // A request that was joined keeps what it was filed for: the facts name the move and the attempt, so it is the same.
    all.entry(id).or_insert(Held { area: area_of(staging), move_id: summary.move_id.clone(), who: who.clone(), attempt: summary.attempt, at: Instant::now() });
    Ok(())
}

/// The runner: the countdown ended unvetoed, so the move the person was shown is allowed.
pub(crate) async fn run_after_countdown(state: AppState, request: Request) -> Result<(), String> {
    let entry = held().remove(&request.id).ok_or("the offer this request was for is no longer known; the source asks again")?;
    let staging: &Staging = state.move_staging.as_deref().ok_or("this AgentMux has no staging area for incoming agents")?;
    staging.decide(&entry.move_id, &entry.who, entry.attempt, true).map_err(|e| e.to_string())?;
    tracing::info!(requester = %request.requester_slug, approver = ?request.decided_by, "agent move: allowed by the person's countdown");
    Ok(())
}

/// Ends the moves whose request ended without allowing them (vetoed, denied, withdrawn, expired), and lets go of the
/// entries that waited too long. `only` limits it to one move: the source asking where it stands.
fn settle(staging: &Staging, only: Option<(&str, &Counterpart)>) {
    let ended: Vec<(String, Held)> = {
        let mut all = held();
        let ids: Vec<String> = all
            .iter()
            .filter(|(_, h)| h.area == area_of(staging))
            .filter(|(_, h)| only.is_none_or(|(move_id, who)| h.move_id == move_id && h.who == *who))
            .filter(|(id, h)| h.at.elapsed() >= HOLD || registry().get(id).is_none_or(|r| !r.status.is_open() && r.status != Status::Done))
            .map(|(id, _)| id.clone())
            .collect();
        ids.into_iter().filter_map(|id| all.remove(&id).map(|h| (id, h))).collect()
    };
    for (id, h) in ended {
        tracing::info!(request_id = %id, "agent move: the person's request ended without allowing it; the move is refused");
        let _ = staging.decide(&h.move_id, &h.who, h.attempt, false);
    }
}

/// If the request for this move ended without allowing it, end the move.
pub(super) fn reconcile(staging: &Staging, move_id: &str, who: &Counterpart) {
    settle(staging, Some((move_id, who)));
}
