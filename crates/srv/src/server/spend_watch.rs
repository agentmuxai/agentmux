// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What srv does as an agent's spend on a model route reaches its caps (`docs/specs/SPEC_ROUTE_AGENT_BRAKES_2026_11_10.md`
//! section 3.3). The gateway counts each response and refuses a request once a cap is used
//! (`model_gateway::cap`); it tells this watcher of both, and the watcher, off the stream's task:
//!
//! - **50%** of the agent's cap: one non-urgent note to its leader.
//! - **80%:** the agent's pane gets a warning line (block meta `agent:spend_warning`).
//! - **100%** (or the route's cap): the pane carries `agent:spend_stopped`, its turn in flight is interrupted, and the
//!   leader is told. The gateway has refused (or will refuse) the agent's next request.
//!
//! Each level is acted on once per agent per UTC day; the level already sent is kept with the day's spend, so a restart
//! does not send it again. A raised or reset cap, or the first response of a new day, takes the stop off.

use std::sync::OnceLock;

use serde_json::{json, Value};
use tokio::sync::mpsc::{unbounded_channel, UnboundedSender};

use crate::backend::blockcontroller::{self, BlockInputUnion};
use crate::backend::model_gateway::cap::{self, Hit, Scope};
use crate::backend::model_gateway::token::Grant;
use crate::backend::model_gateway::{catalog, launch, spend};
use crate::backend::{obj, worker_notes};
use crate::server::AppState;

/// Block meta the pane's stop card reads; absent when the agent is not stopped.
pub const STOPPED_META_KEY: &str = "agent:spend_stopped";
/// Block meta the pane's warning line reads, from 80% of the cap.
pub const WARNING_META_KEY: &str = "agent:spend_warning";
/// Block meta the chips read: what the agent has used today and its cap (`day` is days since the epoch, UTC).
pub const TODAY_META_KEY: &str = "agent:spend_today";
/// The least time between two writes of [`TODAY_META_KEY`] for an agent, unless its level or cap changed.
const TODAY_EVERY_MS: i64 = 15_000;
/// How often every active agent's figure is written again, so a skipped one and a new pane catch up.
const REFRESH_EVERY: std::time::Duration = std::time::Duration::from_secs(60);

enum Event {
    Settled(Grant),
    Refused(Grant, Hit),
}

fn inbox() -> &'static OnceLock<UnboundedSender<Event>> {
    static INBOX: OnceLock<UnboundedSender<Event>> = OnceLock::new();
    &INBOX
}

/// A response of `grant`'s agent has been counted.
pub(crate) fn settled(grant: &Grant) {
    if let Some(tx) = inbox().get() {
        let _ = tx.send(Event::Settled(grant.clone()));
    }
}

/// The gateway refused `grant`'s agent a request because `hit` is used.
pub(crate) fn refused(grant: &Grant, hit: Hit) {
    if let Some(tx) = inbox().get() {
        let _ = tx.send(Event::Refused(grant.clone(), hit));
    }
}

/// Starts the watcher.
pub(crate) fn start(state: AppState) {
    let (tx, mut rx) = unbounded_channel();
    if inbox().set(tx).is_err() {
        return;
    }
    // A route out of credits stops every agent on it; its first success ends that (`on_settled`).
    crate::backend::route_credits::install(state.broker.clone(), state.mstore.clone(), state.event_bus.clone());
    super::spend_watch_dsh::remove_copies();
    tokio::spawn(super::spend_watch_dsh::poll_balance(state.clone()));
    tokio::spawn(async move {
        let mut refresh = tokio::time::interval(REFRESH_EVERY);
        refresh.tick().await;
        loop {
            let state = state.clone();
            tokio::select! {
                event = rx.recv() => {
                    let Some(event) = event else { break };
                    // Store reads, block-meta writes and a note to the leader: not on the async worker.
                    let _ = tokio::task::spawn_blocking(move || handle(&state, event)).await;
                }
                // The chips catch up: a figure skipped inside the throttle window, and a pane opened since the last write.
                _ = refresh.tick() => {
                    let _ = tokio::task::spawn_blocking(move || refresh_chips(&state)).await;
                }
            }
        }
    });
}

const DAY_MS: i64 = 86_400_000;

/// Brings every agent's panes up to date once a minute: the figure of an agent on a route that has spent today, and the
/// removal of what no longer holds (see [`stale_keys`]).
fn refresh_chips(state: &AppState) {
    let now = agentmux_common::time::now_ms();
    let Ok(defs) = state.mstore.agent_def_list() else { return };
    let spending = spend::agents_today(now);
    let settings = state.config_watcher.get_settings().extra;
    for def in &defs {
        let harness = on_harness_log(&state.mstore, &def.id);
        let on_route = spends_through_gateway(state, &def.id);
        drop_stale(state, &def.id, on_route || harness, now);
        forget_alert_off_route(&def.slug, on_route || harness, now);
        if harness {
            super::spend_watch_dsh::refresh(state, def, now);
        } else if on_route && spending.contains(&def.slug) {
            let spent = spend::today(&def.slug, now).cost_usd;
            publish_today(state, &def.id, &def.slug, cap::agent_cap(&state.mstore, &settings, &def.id), spent, now, true);
        }
    }
}

/// Whether the agent's requests go through the gateway and are counted there: it is on a model route, or on an API key.
pub(super) fn spends_through_gateway(state: &AppState, def_id: &str) -> bool {
    on_a_key(&state.mstore, &state.identity_store, def_id) || launch::choice_of(&state.mstore, def_id).is_some()
}

/// A Claude agent linked to an Anthropic key: the gateway carries its requests. An agent of another provider that holds
/// such a link sends its own requests to the vendor, where nothing is counted or capped.
pub(crate) fn on_a_key(mstore: &crate::backend::storage::store::Store, identity_store: &crate::backend::storage::store::Store, def_id: &str) -> bool {
    let claude = mstore.agent_def_get(def_id).ok().flatten().is_some_and(|d| crate::backend::providers::resolve_provider_alias(&mstore.resolve_effective_provider_id(&d)) == "claude");
    claude && identity_store.agent_identity_list_for_agent(def_id).is_ok_and(|links| links.iter().any(|l| l.provider.eq_ignore_ascii_case(catalog::KEY_ROUTE_ID)))
}

/// An agent on the DeepSeek Harness: it calls the vendor itself, and AgentMux counts its day from the harness's session logs.
pub(crate) fn on_harness_log(mstore: &crate::backend::storage::store::Store, def_id: &str) -> bool {
    mstore.agent_def_get(def_id).ok().flatten().is_some_and(|d| crate::backend::providers::resolve_provider_alias(&mstore.resolve_effective_provider_id(&d)) == "dsh")
}

/// Whether AgentMux counts the agent's spend and holds it to a daily cap: through the gateway, or from the harness's logs.
pub(crate) fn counts_spend(state: &AppState, def_id: &str) -> bool {
    spends_through_gateway(state, def_id) || on_harness_log(&state.mstore, def_id)
}

/// The spend keys on a pane's `meta` that no longer hold. An agent that is not on a model route has no cap and no day of
/// spend to show, so it carries none of them; on a route, a stop or warning written on an earlier UTC day belongs to a
/// day the gateway has since reset, and nothing else would take it off an agent that stays idle through midnight.
fn stale_keys(meta: &obj::MetaMapType, on_route: bool, now: i64) -> Vec<&'static str> {
    let earlier_day = |card: &Value| card.get("at").and_then(Value::as_i64).is_some_and(|at| at.div_euclid(DAY_MS) < now.div_euclid(DAY_MS));
    [TODAY_META_KEY, STOPPED_META_KEY, WARNING_META_KEY]
        .into_iter()
        .filter(|key| match meta.get(*key) {
            None | Some(Value::Null) => false,
            Some(card) => !on_route || (*key != TODAY_META_KEY && earlier_day(card)),
        })
        .collect()
}

/// An agent off a model route has had its stop and warning taken off its panes, so the alert level the gateway's refusals
/// check goes back to zero with them. Left at 100, an agent stopped at its cap that returns to a route the same UTC day
/// is refused on its first request and gets no stop card, because the stop was already counted as sent.
fn forget_alert_off_route(slug: &str, on_route: bool, now: i64) {
    if !on_route && spend::alerted(slug, now) > 0 {
        spend::set_alerted(slug, 0, now);
    }
}

/// The blocks of definition `def_id` that a spend figure, warning or stop is put on and whose turn a stop interrupts: the ones in a
/// tab and the parked ones, since an agent started by a schedule or a message, or whose pane was closed, runs with no pane.
pub(super) fn blocks_of(state: &AppState, def_id: &str) -> Vec<String> {
    match super::app_api::agent_block::blocks_in_tabs_or_parked(&state.mstore) {
        Ok(all) => all.into_iter().filter(|(b, _)| obj::meta_get_string(&b.meta, "agentId", "") == def_id).map(|(b, _)| b.oid).collect(),
        Err(e) => {
            tracing::warn!(def_id, "spend watch: the blocks could not be listed, only the open panes are used: {e}");
            worker_notes::live_panes_of(&state.mstore, def_id)
        }
    }
}

fn drop_stale(state: &AppState, def_id: &str, on_route: bool, now: i64) {
    for block_id in blocks_of(state, def_id) {
        let Some(block) = state.mstore.get::<obj::Block>(&block_id).ok().flatten() else { continue };
        for key in stale_keys(&block.meta, on_route, now) {
            set_meta(state, &block_id, key, Value::Null);
        }
    }
}

fn handle(state: &AppState, event: Event) {
    let now = agentmux_common::time::now_ms();
    match event {
        Event::Settled(grant) => {
            on_settled(state, &grant, now);
            crate::server::compact_backstop::after_settled(state, &grant);
        }
        Event::Refused(grant, hit) => {
            if spend::alerted(&grant.agent, now) < 100 {
                spend::set_alerted(&grant.agent, 100, now);
                stop(state, &grant, &hit, now);
            }
        }
    }
}

/// Writes the figure the chips show to the agent's open panes: at most every [`TODAY_EVERY_MS`] unless `force`.
pub(super) fn publish_today(state: &AppState, def_id: &str, agent: &str, cap: Option<f64>, spent: f64, now: i64, force: bool) {
    static LAST: OnceLock<std::sync::Mutex<std::collections::HashMap<String, i64>>> = OnceLock::new();
    {
        let mut last = LAST.get_or_init(Default::default).lock().unwrap();
        if !force && last.get(agent).is_some_and(|at| now - at < TODAY_EVERY_MS) {
            return;
        }
        last.insert(agent.to_string(), now);
    }
    let mut value = json!({ "day": now.div_euclid(86_400_000), "spent": spent, "cap": cap });
    if crate::backend::dsh_spend::container::is_partial(def_id, now) {
        value["partial"] = json!(true);
    }
    for block_id in worker_notes::live_panes_of(&state.mstore, def_id) {
        let same = state.mstore.get::<obj::Block>(&block_id).ok().flatten().is_some_and(|b| b.meta.get(TODAY_META_KEY) == Some(&value));
        if !same {
            set_meta(state, &block_id, TODAY_META_KEY, value.clone());
        }
    }
}

fn on_settled(state: &AppState, grant: &Grant, now: i64) {
    // A response that worked: a route that was out of credits is not.
    crate::backend::route_credits::cleared(&state.mstore, &state.event_bus, &state.broker, &grant.route);
    let settings = state.config_watcher.get_settings().extra;
    let (level, cap, spent) = cap::agent_level(&state.mstore, &settings, grant, now);
    let sent = spend::alerted(&grant.agent, now);
    publish_today(state, &grant.def_id, &grant.agent, cap, spent, now, level > sent);
    // The first response of a day, or one after a cap was lifted in Settings: the stop is over.
    if spend::today(&grant.agent, now).requests == 1 || (sent >= 100 && level < 100 && cap::reached(&state.mstore, &settings, grant, now).is_none()) {
        clear(state, &grant.def_id, STOPPED_META_KEY);
        if sent >= 100 {
            spend::set_alerted(&grant.agent, level, now);
        }
    }
    let (Some(cap), true) = (cap, level > sent) else { return };
    spend::set_alerted(&grant.agent, level, now);
    alert(state, grant, level, &Hit { scope: Scope::Agent, cap, spent }, now);
}

/// What the agent's day reaching `level` of its cap does: a note at 50, a warning on its panes at 80, a stop at 100.
pub(super) fn alert(state: &AppState, grant: &Grant, level: u8, hit: &Hit, now: i64) {
    match level {
        100 => stop(state, grant, hit, now),
        80 => warn(state, grant, hit, now),
        _ => {
            let note = format!("{} has used ${:.2} of its ${:.2} for today on {}.", name_of(state, &grant.def_id), hit.spent, hit.cap, place_of(state, grant));
            // Nothing for the leader to act on yet: it reads this with its next turn, and is not woken for it.
            worker_notes::tell_leader_held(&state.mstore, &grant.def_id, &note, &format!("spend-{}", grant.agent));
        }
    }
}

/// "OpenRouter (DeepSeek V4.1 Flash)": where the agent's spend goes.
fn place_of(state: &AppState, grant: &Grant) -> String {
    if grant.route == crate::backend::dsh_spend::ROUTE {
        return "the DeepSeek Harness".to_string();
    }
    let Some(route) = catalog::gateway_route(&grant.route) else { return grant.route.clone() };
    match launch::model_on_route(&state.mstore, &grant.def_id, route) {
        Some(model) => format!("{} ({})", route.label, model.label),
        None => route.label.to_string(),
    }
}

pub(super) fn name_of(state: &AppState, def_id: &str) -> String {
    state.mstore.agent_def_get(def_id).ok().flatten().map_or_else(|| def_id.to_string(), |d| d.name)
}

fn card(state: &AppState, grant: &Grant, hit: &Hit, now: i64) -> Value {
    let scope = if hit.scope == Scope::Agent { "agent" } else { "route" };
    json!({ "at": now, "scope": scope, "cap": hit.cap, "spent": hit.spent, "route": grant.route, "place": place_of(state, grant) })
}

pub(crate) fn set_meta(state: &AppState, block_id: &str, key: &str, value: Value) {
    let mut update = obj::MetaMapType::new();
    update.insert(key.to_string(), value);
    match crate::server::service::update_object_meta(&state.mstore, &format!("block:{block_id}"), &update) {
        Ok(()) => blockcontroller::core::broadcast_block_update(&state.mstore, &state.event_bus, block_id),
        Err(e) => tracing::warn!(block_id, key, error = %e, "spend cap: the pane was not told"),
    }
}

/// Takes `key` off every open pane of the agent that carries it.
pub(crate) fn clear(state: &AppState, def_id: &str, key: &str) {
    for block_id in blocks_of(state, def_id) {
        let carries = state.mstore.get::<obj::Block>(&block_id).ok().flatten().is_some_and(|b| b.meta.get(key).is_some_and(|v| !v.is_null()));
        if carries {
            set_meta(state, &block_id, key, Value::Null);
        }
    }
}

pub(super) fn warn(state: &AppState, grant: &Grant, hit: &Hit, now: i64) {
    let card = card(state, grant, hit, now);
    for block_id in blocks_of(state, &grant.def_id) {
        set_meta(state, &block_id, WARNING_META_KEY, card.clone());
    }
}

pub(super) fn stop(state: &AppState, grant: &Grant, hit: &Hit, now: i64) {
    let card = card(state, grant, hit, now);
    for block_id in blocks_of(state, &grant.def_id) {
        set_meta(state, &block_id, STOPPED_META_KEY, card.clone());
        set_meta(state, &block_id, WARNING_META_KEY, Value::Null);
        // The turn in flight ends now rather than retrying against the refusal.
        if let Some(ctrl) = blockcontroller::get_controller(&block_id) {
            if let Err(e) = ctrl.interrupt_turn() {
                tracing::warn!(block_id, error = %e, "spend cap: the turn was not interrupted");
            }
        }
    }
    let name = name_of(state, &grant.def_id);
    let after = if grant.route == crate::backend::dsh_spend::ROUTE {
        "Its turn in flight was interrupted, but nothing here can refuse the harness's next request: send it nothing until"
    } else {
        "The gateway refuses its requests until"
    };
    let note = match hit.scope {
        Scope::Agent => format!(
            "{name} is stopped: it has used ${:.2} of its ${:.2} for today on {}. {after} its cap is raised (Agents update spend_cap_usd) or the UTC day ends.",
            hit.spent, hit.cap, place_of(state, grant)
        ),
        Scope::Route => format!(
            "{name} is stopped: the daily cap of ${:.2} for its model route or API key is used by all agents together (${:.2}). It can go on when the cap is raised in Settings (Advanced) or the UTC day ends.",
            hit.cap, hit.spent
        ),
    };
    tracing::warn!(agent = %grant.agent, route = %grant.route, spent = hit.spent, cap = hit.cap, "spend cap: the agent is stopped");
    worker_notes::tell_leader(&state.mstore, &grant.def_id, &note);
}

/// What `Agents list` shows for an agent whose spend AgentMux counts: what it has used today (dollars, calls and tokens)
/// and its cap. An agent on a model route is counted at the gateway; one on the DeepSeek Harness is counted from the
/// harness's session logs (`source`), at DeepSeek's published prices. `None` for any other.
pub(crate) fn view(mstore: &crate::backend::storage::store::Store, identity_store: &crate::backend::storage::store::Store, settings: &std::collections::HashMap<String, Value>, defs: &[crate::backend::storage::AgentDefinition], def_id: &str) -> Option<Value> {
    let source = if on_harness_log(mstore, def_id) {
        "the harness's session logs, priced at DeepSeek's published rates"
    } else if launch::choice_of(mstore, def_id).is_some() || on_a_key(mstore, identity_store, def_id) {
        "the model gateway"
    } else {
        return None;
    };
    let slug = &defs.iter().find(|d| d.id == def_id)?.slug;
    let day = spend::today(slug, agentmux_common::time::now_ms());
    let cap = cap::agent_cap(mstore, settings, def_id);
    let t = &day.tokens;
    Some(json!({
        "spent_usd": day.cost_usd,
        "cap_usd": cap,
        "stopped": cap.is_some_and(|c| day.cost_usd >= c),
        "requests": day.requests,
        "tokens": { "input": t.input, "output": t.output, "cache_read": t.cache_read, "cache_write": t.cache_creation },
        "source": source,
        "account": on_harness_log(mstore, def_id).then(crate::backend::dsh_balance::view).flatten(),
    }))
}

/// The cap before and after a change.
pub(crate) struct CapChange {
    pub from: Option<f64>,
    pub to: Option<f64>,
}

/// A cap, and a day of spend, belong to an agent on a model route or an API key: a login agent has plan limits instead.
pub(crate) fn on_a_route(state: &AppState, def_id: &str) -> Result<(), String> {
    if counts_spend(state, def_id) { Ok(()) } else { Err("the agent is not on a model route or an API key, so it has no spend cap".to_string()) }
}

/// Sets the agent's daily cap (`None`: no cap). The alert level goes back to where the day now stands, and a stop the
/// new cap no longer reaches is taken off the agent's panes. The caller has checked who may do this and records it.
pub(crate) fn change_cap(state: &AppState, def_id: &str, to: Option<f64>) -> Result<CapChange, String> {
    write_cap(state, def_id, CapWrite::Set(to))
}

/// Takes the agent's own cap away, so it has the default again, and does what [`change_cap`] does for the cap that gives.
pub(crate) fn clear_cap(state: &AppState, def_id: &str) -> Result<CapChange, String> {
    write_cap(state, def_id, CapWrite::Default)
}

enum CapWrite {
    Set(Option<f64>),
    Default,
}

fn write_cap(state: &AppState, def_id: &str, write: CapWrite) -> Result<CapChange, String> {
    on_a_route(state, def_id)?;
    let settings = state.config_watcher.get_settings().extra;
    let from = cap::agent_cap(&state.mstore, &settings, def_id);
    let to = match write {
        CapWrite::Set(to) => {
            cap::set_agent_cap(&state.mstore, def_id, to)?;
            to
        }
        CapWrite::Default => {
            cap::clear_agent_cap(&state.mstore, def_id)?;
            cap::default_agent_cap(&settings)
        }
    };
    let Some(def) = state.mstore.agent_def_get(def_id).map_err(|e| e.to_string())?.filter(|d| !d.slug.is_empty()) else {
        return Ok(CapChange { from, to });
    };
    let now = agentmux_common::time::now_ms();
    let spent = spend::today(&def.slug, now).cost_usd;
    let level = to.map_or(0, |c| cap::level(spent, c));
    // A raised cap takes the level down. A lowered one leaves it where it was: the next response, or the next request the
    // gateway refuses, finds the level above it and sends the warning or the stop, which setting it here would skip.
    if level < spend::alerted(&def.slug, now) {
        spend::set_alerted(&def.slug, level, now);
    }
    publish_today(state, def_id, &def.slug, to, spent, now, true);
    if level < 100 {
        clear(state, def_id, STOPPED_META_KEY);
    }
    if level < 80 {
        clear(state, def_id, WARNING_META_KEY);
    }
    Ok(CapChange { from, to })
}

/// Zeroes the agent's spend for today and takes its stop and warning off. Returns the dollars that were counted.
pub(crate) fn reset_today(state: &AppState, def_id: &str) -> Result<f64, String> {
    on_a_route(state, def_id)?;
    if on_harness_log(&state.mstore, def_id) {
        return Err("this agent's day is read from the harness's session logs, so it cannot be zeroed: raise its cap instead".to_string());
    }
    let def = state.mstore.agent_def_get(def_id).map_err(|e| e.to_string())?.ok_or_else(|| format!("no agent {def_id}"))?;
    let now = agentmux_common::time::now_ms();
    let removed = spend::reset_today(&def.slug, now);
    publish_today(state, def_id, &def.slug, cap::agent_cap(&state.mstore, &state.config_watcher.get_settings().extra, def_id), 0.0, now, true);
    clear(state, def_id, STOPPED_META_KEY);
    clear(state, def_id, WARNING_META_KEY);
    Ok(removed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agents::types::TokenCounts;
    use crate::backend::storage::store::Store;

    #[test]
    fn an_agent_on_the_deepseek_harness_is_listed_with_the_day_its_logs_give_and_its_cap() {
        let store = Store::open_in_memory().unwrap();
        let mut def = crate::backend::storage::agents::test_agent_def("dsh-def", "dsh-agent", "dsh", "host", 1, "");
        def.slug = "dsh-agent-view".to_string();
        store.agent_def_insert(&mut def).unwrap();
        let defs = store.agent_def_list().unwrap();
        let now = agentmux_common::time::now_ms();
        let day = crate::backend::model_gateway::spend::Spend { requests: 3, tokens: TokenCounts { input: 10, output: 20, cache_creation: 0, cache_read: 30 }, cost_usd: 1.25 };
        spend::set_day("dsh-agent-view", crate::backend::dsh_spend::ROUTE, &day, now);
        let shown = view(&store, &store, &Default::default(), &defs, "dsh-def").expect("a harness agent shows its day");
        assert_eq!(shown["spent_usd"], json!(1.25));
        assert_eq!(shown["requests"], json!(3));
        assert_eq!(shown["tokens"], json!({ "input": 10, "output": 20, "cache_read": 30, "cache_write": 0 }));
        assert_eq!(shown["cap_usd"], json!(cap::DEFAULT_AGENT_CAP_USD), "it has the default cap like any other agent");
        assert_eq!(shown["stopped"], json!(false));
        assert!(shown["source"].as_str().unwrap().contains("session logs"));
        assert!(shown.get("measured").is_none(), "it is no longer said to be unmeasured");
    }

    #[test]
    fn an_agent_stopped_at_its_cap_that_leaves_a_route_and_returns_gets_its_stop_again() {
        let model = crate::backend::model_gateway::catalog::route("openrouter").unwrap().model("deepseek/deepseek-v4.1-flash-1017").unwrap();
        let used = TokenCounts { input: 1_000_000, ..Default::default() };
        let now = 5_000;
        spend::record("stop-return", "stop-return", "openrouter", model, &used, Some(1.0), now);
        spend::set_alerted("stop-return", 100, now);
        forget_alert_off_route("stop-return", true, now);
        assert_eq!(spend::alerted("stop-return", now), 100, "on its route the stop stays counted as sent");
        forget_alert_off_route("stop-return", false, now);
        assert_eq!(spend::alerted("stop-return", now), 0, "off the route it is forgotten, so the next refusal sends the stop");
    }

    fn meta_of(entries: &[(&str, Value)]) -> obj::MetaMapType {
        entries.iter().map(|(k, v)| (k.to_string(), v.clone())).collect()
    }

    #[test]
    fn an_agent_off_its_route_carries_no_spend_keys() {
        let now = 20_000 * DAY_MS + 5_000;
        let meta = meta_of(&[
            (TODAY_META_KEY, json!({ "day": 20_000, "spent": 4.2, "cap": 20.0 })),
            (STOPPED_META_KEY, json!({ "at": now - 1, "cap": 20.0, "spent": 20.0 })),
            (WARNING_META_KEY, Value::Null),
            ("agent:other", json!(1)),
        ]);
        assert_eq!(stale_keys(&meta, false, now), vec![TODAY_META_KEY, STOPPED_META_KEY], "a null key is already gone");
        assert!(stale_keys(&meta_of(&[]), false, now).is_empty());
    }

    #[test]
    fn on_a_route_only_a_stop_or_warning_from_an_earlier_utc_day_goes() {
        let now = 20_000 * DAY_MS + 5_000;
        let yesterday = 20_000 * DAY_MS - 1;
        let meta = meta_of(&[
            (TODAY_META_KEY, json!({ "day": 19_999, "spent": 20.0, "cap": 20.0 })),
            (STOPPED_META_KEY, json!({ "at": yesterday, "cap": 20.0, "spent": 20.0 })),
            (WARNING_META_KEY, json!({ "at": yesterday, "cap": 20.0, "spent": 16.0 })),
        ]);
        assert_eq!(stale_keys(&meta, true, now), vec![STOPPED_META_KEY, WARNING_META_KEY], "the chip's figure is day-gated by its reader");
        let today = meta_of(&[(STOPPED_META_KEY, json!({ "at": 20_000 * DAY_MS, "cap": 20.0, "spent": 20.0 })), (WARNING_META_KEY, json!({ "cap": 20.0 }))]);
        assert!(stale_keys(&today, true, now).is_empty(), "this UTC day's stop stays, and a card with no time is left alone");
    }

    #[test]
    fn agents_list_shows_spend_for_an_agent_on_a_route_and_nothing_for_any_other() {
        let store = Store::open_in_memory().unwrap();
        for (id, slug) in [("view-def", "view-agent"), ("plain-def", "plain-agent")] {
            let mut def = crate::backend::storage::agents::test_agent_def(id, slug, "claude", "host", 1, "");
            def.slug = slug.to_string();
            store.agent_def_insert(&mut def).unwrap();
        }
        launch::set_choice(&store, "view-def", "claude", "openrouter", "").unwrap();
        let model = catalog::route("openrouter").unwrap().model("deepseek/deepseek-v4.1-flash-1017").unwrap();
        let used = TokenCounts { input: 1, ..Default::default() };
        let now = agentmux_common::time::now_ms();
        spend::record("view-agent", "view-agent", "openrouter", model, &used, Some(4.5), now);
        let defs = store.agent_def_list().unwrap();
        let shown = view(&store, &store, &Default::default(), &defs, "view-def").expect("an agent on a route");
        assert_eq!((shown["spent_usd"].as_f64(), shown["cap_usd"].as_f64(), shown["stopped"].as_bool()), (Some(4.5), Some(cap::DEFAULT_AGENT_CAP_USD), Some(false)));
        assert!(view(&store, &store, &Default::default(), &defs, "plain-def").is_none(), "a login agent has no spend line");
        spend::record("view-agent", "view-agent", "openrouter", model, &used, Some(cap::DEFAULT_AGENT_CAP_USD - 4.5), now);
        assert_eq!(view(&store, &store, &Default::default(), &defs, "view-def").unwrap()["stopped"], json!(true));
    }
}
