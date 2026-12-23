// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What each agent has used through the gateway today, counted from the usage in each response times
//! the route's price table. The live table is in memory; once [`attach`] has been called every change is also
//! written to the history store (`storage::spend_day`) and the last two days are read back at start, so an srv
//! restart does not start the day again. The day is the UTC day.

use super::catalog::Model;
use crate::agents::types::TokenCounts;
use crate::backend::storage::spend_day::SpendDayRow;
use crate::backend::storage::store::Store;
use std::collections::{HashMap, HashSet};
use std::sync::{mpsc, Arc, Mutex, OnceLock};

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Spend {
    pub requests: u64,
    pub tokens: TokenCounts,
    pub cost_usd: f64,
}

/// One agent's day on one route, with the highest alert level already sent for the agent's day.
#[derive(Debug, Clone, Default)]
struct Day {
    spend: Spend,
    alerted: u8,
}

/// Agent, route and UTC day.
type DayKey = (String, String, i64);

fn table() -> &'static Mutex<HashMap<DayKey, Day>> {
    static TABLE: OnceLock<Mutex<HashMap<DayKey, Day>>> = OnceLock::new();
    TABLE.get_or_init(Default::default)
}

enum Write {
    Save(SpendDayRow),
    Clear(String, i64),
}

/// The writer thread's inbox, once [`attach`] has started it. A change is queued, not written, so a response
/// settling (on the stream's task) never waits on SQLite.
fn writer() -> &'static OnceLock<mpsc::Sender<Write>> {
    static WRITER: OnceLock<mpsc::Sender<Write>> = OnceLock::new();
    &WRITER
}

fn row_of(key: &DayKey, day: &Day) -> SpendDayRow {
    let t = &day.spend.tokens;
    SpendDayRow {
        agent_id: key.0.clone(),
        route: key.1.clone(),
        day: key.2,
        requests: day.spend.requests,
        input: t.input,
        output: t.output,
        cache_creation: t.cache_creation,
        cache_read: t.cache_read,
        cost_usd: day.spend.cost_usd,
        alerted: day.alerted,
    }
}

fn queue(write: Write) {
    if let Some(tx) = writer().get() {
        let _ = tx.send(write);
    }
}

/// Reads the last two days back from `store` into the live table, keeping what the table already holds.
/// Returns the number of rows read.
pub fn restore(store: &Store, now_ms: i64) -> usize {
    let rows = match store.spend_day_load(day(now_ms) - 1) {
        Ok(rows) => rows,
        Err(e) => {
            tracing::warn!(error = %e, "model gateway: the spend of earlier days could not be read; today starts at zero");
            return 0;
        }
    };
    let mut table = table().lock().unwrap();
    let n = rows.len();
    for r in rows {
        let spend = Spend {
            requests: r.requests,
            tokens: TokenCounts { input: r.input, output: r.output, cache_creation: r.cache_creation, cache_read: r.cache_read, ..Default::default() },
            cost_usd: r.cost_usd,
        };
        table.entry((r.agent_id, r.route, r.day)).or_insert(Day { spend, alerted: r.alerted });
    }
    n
}

/// Keeps the day's table in `store` from now on: reads the last two days, then writes each change from a thread of its own.
pub fn attach(store: Arc<Store>) {
    let restored = restore(&store, agentmux_common::time::now_ms());
    let (tx, rx) = mpsc::channel::<Write>();
    if writer().set(tx).is_err() {
        return;
    }
    tracing::info!(rows = restored, "model gateway: the day's spend is kept in the history store");
    let spawned = std::thread::Builder::new().name("gateway-spend".into()).spawn(move || {
        for write in rx {
            let done = match write {
                Write::Save(row) => store.spend_day_save(&row),
                Write::Clear(agent, d) => store.spend_day_clear(&agent, d).map(|_| ()),
            };
            if let Err(e) = done {
                tracing::warn!(error = %e, "model gateway: a day of spend was not written");
            }
        }
    });
    if let Err(e) = spawned {
        tracing::warn!(error = %e, "model gateway: the spend writer did not start; the day is kept in memory only");
    }
}

/// Provider-reported spend per agent definition since its current process started (see
/// [`reset_session`]). An agent whose responses never carried a charge (not on
/// a route) has no entry, and keeps the price-table estimate.
fn sessions() -> &'static Mutex<HashMap<String, f64>> {
    static SESSIONS: OnceLock<Mutex<HashMap<String, f64>>> = OnceLock::new();
    SESSIONS.get_or_init(Default::default)
}

/// The agents whose responses have carried a provider charge: they are on a
/// route, so a response of theirs that reports none is priced by the route's
/// own table and still belongs in their session total.
fn routed() -> &'static Mutex<HashSet<String>> {
    static ROUTED: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
    ROUTED.get_or_init(Default::default)
}

/// The model an agent's last response was served by, with the window the catalog gives it: what a `result` frame's own
/// per-model figures are put right by.
fn last_models() -> &'static Mutex<HashMap<String, (String, u32)>> {
    static LAST: OnceLock<Mutex<HashMap<String, (String, u32)>>> = OnceLock::new();
    LAST.get_or_init(Default::default)
}

/// The cumulative provider total last put on a `result` frame, per agent: what
/// a frame's turn-scoped `cost_usd` is measured from.
fn last_totals() -> &'static Mutex<HashMap<String, f64>> {
    static LAST: OnceLock<Mutex<HashMap<String, f64>>> = OnceLock::new();
    LAST.get_or_init(Default::default)
}

/// Clears the provider-reported session total of the agent definition `def_id`: a new process
/// (spawn, restart, resume) starts its own, as the harness's own total does.
pub fn reset_session(def_id: &str) {
    sessions().lock().unwrap().remove(def_id);
    last_totals().lock().unwrap().remove(def_id);
    routed().lock().unwrap().remove(def_id);
    last_models().lock().unwrap().remove(def_id);
}

/// The provider-reported spend of the agent definition `def_id` since [`reset_session`], or `None`
/// when none of its responses reported a charge (the agent is not on a route).
pub fn session_usd(def_id: &str) -> Option<f64> {
    sessions().lock().unwrap().get(def_id).copied()
}

fn day(now_ms: i64) -> i64 {
    now_ms.div_euclid(86_400_000)
}

/// The cost of `tokens` on `model`: a cached read at the cache price, the rest of the input at the input price.
pub fn cost(model: &Model, tokens: &TokenCounts) -> f64 {
    let per_m = |n: u64, price: f64| n as f64 * price / 1_000_000.0;
    per_m(tokens.input, model.price_in)
        + per_m(tokens.cache_creation, super::catalog::cache_write_price(model))
        + per_m(tokens.cache_read, model.price_cache_read)
        + per_m(tokens.output, model.price_out)
}

/// Adds one response to the agent's day on `route` and returns that response's cost: the
/// provider's own charge when the response reported one (`actual`), else the
/// price table's estimate. The day is kept under `agent`, the routing id the caps and alerts
/// use; the session total under `def_id`, which is what a pane names its agent by.
pub fn record(agent: &str, def_id: &str, route: &str, model: &Model, tokens: &TokenCounts, actual: Option<f64>, now_ms: i64) -> f64 {
    let actual = actual.filter(|c| c.is_finite() && *c >= 0.0);
    let cost = actual.unwrap_or_else(|| cost(model, tokens));
    // A route agent's session total holds every response of its own, priced by
    // the provider where it said and by the route's table where it did not (an
    // interrupted stream, say); only a response that never saw a charge at all
    // leaves an agent off a route with no total.
    let on_route = match actual {
        Some(_) => {
            routed().lock().unwrap().insert(def_id.to_string());
            true
        }
        None => routed().lock().unwrap().contains(def_id),
    };
    if on_route {
        *sessions().lock().unwrap().entry(def_id.to_string()).or_insert(0.0) += actual.unwrap_or(cost);
    }
    last_models().lock().unwrap().insert(def_id.to_string(), (model.id.to_string(), model.context));
    add_to_day(agent, route, tokens, cost, now_ms);
    cost
}

/// Adds a call srv made itself to the agent's day on `route`, and returns its cost. Unlike [`record`] it is no part of the
/// agent's session: the total and the model figures of what the agent's own harness reports stay as they are.
pub fn record_call(agent: &str, route: &str, model: &Model, tokens: &TokenCounts, actual: Option<f64>, now_ms: i64) -> f64 {
    let cost = actual.filter(|c| c.is_finite() && *c >= 0.0).unwrap_or_else(|| cost(model, tokens));
    add_to_day(agent, route, tokens, cost, now_ms);
    cost
}

/// One more request of `cost` on the agent's day on `route`, saved.
fn add_to_day(agent: &str, route: &str, tokens: &TokenCounts, cost: f64, now_ms: i64) {
    let mut table = table().lock().unwrap();
    let day_now = day(now_ms);
    // This agent's old days go; another agent's are dropped when it records, and `today` never reads them.
    table.retain(|(a, _, d), _| a != agent || *d >= day_now - 1);
    let key = (agent.to_string(), route.to_string(), day_now);
    let entry = table.entry(key.clone()).or_default();
    entry.spend.requests += 1;
    entry.spend.tokens.input += tokens.input;
    entry.spend.tokens.output += tokens.output;
    entry.spend.tokens.cache_creation += tokens.cache_creation;
    entry.spend.tokens.cache_read += tokens.cache_read;
    entry.spend.cost_usd += cost;
    queue(Write::Save(row_of(&key, entry)));
}

/// Sets the agent's day on `route` to `spend`, for a spend counted somewhere else and read back whole (the DeepSeek
/// Harness's session logs): the row is replaced, not added to, and keeps the alert level already sent.
pub fn set_day(agent: &str, route: &str, spend: &Spend, now_ms: i64) {
    let mut table = table().lock().unwrap();
    let day_now = day(now_ms);
    table.retain(|(a, _, d), _| a != agent || *d >= day_now - 1);
    let key = (agent.to_string(), route.to_string(), day_now);
    let entry = table.entry(key.clone()).or_default();
    entry.spend = spend.clone();
    queue(Write::Save(row_of(&key, entry)));
}

/// `line`, a JSON frame from the harness, with a route agent's `result` totals
/// replaced by the provider's own charge: the harness prices its tokens with
/// Claude's rates, which on a route are wrong by orders of magnitude (#30143).
/// `total_cost_usd` becomes the session total, which the turn ledger takes the
/// rise of; `cost_usd` becomes this turn's rise, because the pane adds each
/// frame's value to its running total. `None` when the line is not a `result`
/// frame, reports no total, or the agent is not on a route (none of its
/// responses carried a charge). `agent` is the definition id the pane names its agent by.
pub fn rewrite_result_total(line: &str, agent: &str, on_route: bool) -> Option<String> {
    // An agent on a route that no response has settled for yet has spent nothing: the harness's own figure is no stand-in.
    let real = session_usd(agent).or(on_route.then_some(0.0))?;
    let mut frame: serde_json::Value = serde_json::from_str(line).ok()?;
    if frame.get("type").and_then(serde_json::Value::as_str) != Some("result") {
        return None;
    }
    let harness_total = frame.get("total_cost_usd")?.as_f64()?;
    frame["total_cost_usd"] = serde_json::json!(real);
    // `total_cost_usd` is the session total (the turn ledger takes its rise);
    // `cost_usd` is turn-scoped — the pane ADDS each frame's value, so it must
    // be the rise since the previous frame, never the cumulative total.
    let previous = last_totals().lock().unwrap().insert(agent.to_string(), real).unwrap_or(0.0);
    if frame.get("cost_usd").is_some() {
        frame["cost_usd"] = serde_json::json!((real - previous).max(0.0));
    }
    let model = last_models().lock().unwrap().get(agent).cloned();
    put_model_usage_right(&mut frame, harness_total, real, model.as_ref().map(|(id, window)| (id.as_str(), *window)));
    Some(frame.to_string())
}

/// `frame`'s `modelUsage` entries, which the harness fills in from its own price table and its own idea of each model's window:
/// each entry's `costUSD` becomes its share of the provider's total (the harness's own split of its own figure, scaled to it),
/// and the served model's `contextWindow` is the catalog's when the harness reports a larger one. Nothing is read from them
/// here, but they are stored with the frame and shown wherever the frame is.
fn put_model_usage_right(frame: &mut serde_json::Value, harness_total: f64, real: f64, served: Option<(&str, u32)>) {
    let Some(usage) = frame.get_mut("modelUsage").and_then(serde_json::Value::as_object_mut) else { return };
    for (key, entry) in usage.iter_mut() {
        let Some(entry) = entry.as_object_mut() else { continue };
        if let Some(cost) = entry.get("costUSD").and_then(serde_json::Value::as_f64) {
            let share = if harness_total > 0.0 { cost / harness_total } else { 0.0 };
            entry.insert("costUSD".to_string(), serde_json::json!(real * share));
        }
        let Some((id, window)) = served else { continue };
        let is_served = |m: Option<&str>| m.is_some_and(|m| m.trim_end_matches("[1m]") == id);
        let too_big = entry.get("contextWindow").and_then(serde_json::Value::as_u64).is_some_and(|w| w > u64::from(window));
        if too_big && (is_served(Some(key)) || is_served(entry.get("canonicalModel").and_then(serde_json::Value::as_str))) {
            entry.insert("contextWindow".to_string(), serde_json::json!(window));
        }
    }
}

/// The agent's use so far today on `route` alone.
pub fn today_on(agent: &str, route: &str, now_ms: i64) -> Spend {
    let d = day(now_ms);
    table().lock().unwrap().get(&(agent.to_string(), route.to_string(), d)).map(|one| one.spend.clone()).unwrap_or_default()
}

/// The agent's use so far today, over every route it used.
pub fn today(agent: &str, now_ms: i64) -> Spend {
    let d = day(now_ms);
    let mut sum = Spend::default();
    for (_, one) in table().lock().unwrap().iter().filter(|((a, _, day), _)| a == agent && *day == d) {
        sum.requests += one.spend.requests;
        sum.cost_usd += one.spend.cost_usd;
        sum.tokens.input += one.spend.tokens.input;
        sum.tokens.output += one.spend.tokens.output;
        sum.tokens.cache_creation += one.spend.tokens.cache_creation;
        sum.tokens.cache_read += one.spend.tokens.cache_read;
    }
    sum
}

/// The agents that have a day of spend today.
pub fn agents_today(now_ms: i64) -> Vec<String> {
    let d = day(now_ms);
    let mut agents: Vec<String> = table().lock().unwrap().keys().filter(|(_, _, day)| *day == d).map(|(a, _, _)| a.clone()).collect();
    agents.sort();
    agents.dedup();
    agents
}

/// What every agent has spent on `route` so far today.
pub fn route_today_usd(route: &str, now_ms: i64) -> f64 {
    let d = day(now_ms);
    table().lock().unwrap().iter().filter(|((_, r, day), _)| r == route && *day == d).map(|(_, one)| one.spend.cost_usd).sum()
}

/// The highest alert level (0, 50, 80 or 100) already sent for the agent's day.
pub fn alerted(agent: &str, now_ms: i64) -> u8 {
    let d = day(now_ms);
    table().lock().unwrap().iter().filter(|((a, _, day), _)| a == agent && *day == d).map(|(_, one)| one.alerted).max().unwrap_or(0)
}

/// Records the alert level sent for the agent's day, on each of its rows so it survives a restart. A raised cap sets it
/// back down to where the day now stands.
pub fn set_alerted(agent: &str, level: u8, now_ms: i64) {
    let d = day(now_ms);
    let mut table = table().lock().unwrap();
    let mut any = false;
    for (key, one) in table.iter_mut().filter(|((a, _, day), _)| a == agent && *day == d) {
        one.alerted = level;
        queue(Write::Save(row_of(key, one)));
        any = true;
    }
    // An agent refused by its route's cap has spent nothing of its own today: its level lives on a row with no route.
    if !any && level > 0 {
        let key = (agent.to_string(), String::new(), d);
        let one = Day { alerted: level, ..Default::default() };
        queue(Write::Save(row_of(&key, &one)));
        table.insert(key, one);
    }
}

/// Zeroes the agent's day (a spend that was wrong): its rows are removed, here and in the store. Returns the
/// dollars that were counted.
pub fn reset_today(agent: &str, now_ms: i64) -> f64 {
    let d = day(now_ms);
    let mut removed = 0.0;
    // The clear is queued before the lock is let go, so a response settling at the same time cannot queue its row ahead of
    // it: the writer would then delete spend that is still counted here.
    let mut table = table().lock().unwrap();
    table.retain(|(a, _, day), one| {
        let gone = a == agent && *day == d;
        if gone {
            removed += one.spend.cost_usd;
        }
        !gone
    });
    queue(Write::Clear(agent.to_string(), d));
    drop(table);
    removed
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::model_gateway::catalog;

    #[test]
    fn a_cache_write_on_the_key_route_counts_at_its_real_rate_or_the_dearest_and_on_a_model_route_at_the_input_price() {
        let written = TokenCounts { cache_creation: 2_000_000, ..Default::default() };
        let sonnet = catalog::key_route_price("claude-sonnet-5-5");
        assert!((catalog::key_route_cost(sonnet, &written, Some((1_000_000, 1_000_000))) - 9.75).abs() < 1e-9, "3.75 for the five-minute write and 6.00 for the one-hour write");
        assert!((catalog::key_route_cost(sonnet, &written, None) - 12.0).abs() < 1e-9, "not told which kind: all at 2 times the 3.00 input price");
        assert!((cost(sonnet, &written) - 12.0).abs() < 1e-9, "the estimate never counts a key's cache write under");
        let cache_heavy = TokenCounts { input: 100, output: 1_000, cache_creation: 50_000, cache_read: 400_000 };
        let expected = 100.0 * 3.0 / 1e6 + 50_000.0 * 6.0 / 1e6 + 400_000.0 * 0.3 / 1e6 + 1_000.0 * 15.0 / 1e6;
        assert!((catalog::key_route_cost(sonnet, &cache_heavy, Some((0, 50_000))) - expected).abs() < 1e-9, "a cache-heavy turn counts its one-hour writes at 2 times input");
        let route = catalog::route("openrouter").unwrap().model("deepseek/deepseek-v4.1-flash-1017").unwrap();
        assert!((cost(route, &written) - 2.0 * route.price_in).abs() < 1e-9, "a model route counts a cache write at the input price");
    }

    #[test]
    fn a_response_is_priced_by_the_models_table_and_summed_per_agent_and_day() {
        let model = catalog::route("openrouter").unwrap().model("deepseek/deepseek-v4.1-flash-1017").unwrap();
        let used = TokenCounts { input: 1_000_000, output: 500_000, cache_read: 2_000_000, ..Default::default() };
        let one = record("spend-agent", "spend-agent", "openrouter", model, &used, None, 1_000);
        assert!((one - (0.15 + 0.30 + 0.006)).abs() < 1e-9, "{one}");
        record("spend-agent", "spend-agent", "openrouter", model, &used, None, 2_000);
        let sum = today("spend-agent", 3_000);
        assert_eq!((sum.requests, sum.tokens.output), (2, 1_000_000));
        assert!((sum.cost_usd - 2.0 * one).abs() < 1e-9);
        assert_eq!(session_usd("spend-agent"), None, "no provider charge reported: not a route agent");
        assert_eq!(today("spend-agent", 86_400_000 + 5), Spend::default(), "the next UTC day starts at zero");
        assert_eq!(today("spend-other", 3_000), Spend::default());
    }

    /// The provider's own charge, when the response reports one, is the cost
    /// (not the table's Claude-priced estimate) and is what a route agent's
    /// session total sums (issue #30143).
    #[test]
    fn a_providers_own_charge_is_used_and_summed_per_session() {
        let model = catalog::route("openrouter").unwrap().model("deepseek/deepseek-v4.1-flash-1017").unwrap();
        let used = TokenCounts { input: 1_000_000, ..Default::default() };
        let one = record("spend-route", "spend-route", "openrouter", model, &used, Some(0.004), 1_000);
        assert!((one - 0.004).abs() < 1e-12, "{one}");
        assert_eq!(session_usd("spend-route"), Some(0.004));
        record("spend-route", "spend-route", "openrouter", model, &used, Some(0.006), 2_000);
        assert!((session_usd("spend-route").unwrap() - 0.010).abs() < 1e-12);
        assert!((today("spend-route", 3_000).cost_usd - 0.010).abs() < 1e-12);
        // A route response that reported no charge (an interrupted stream) is
        // priced by the route's table and still counts, rather than vanishing
        // from the pane's session figure.
        let estimate = cost(model, &used);
        record("spend-route", "spend-route", "openrouter", model, &used, None, 3_000);
        let total = session_usd("spend-route").unwrap();
        assert!((total - (0.010 + estimate)).abs() < 1e-12, "{total}");
        reset_session("spend-route");
        assert_eq!(session_usd("spend-route"), None, "a new process starts its own total");
        record("spend-route", "spend-route", "openrouter", model, &used, None, 4_000);
        assert_eq!(session_usd("spend-route"), None, "and a costless response alone does not make one");
    }

    #[test]
    fn a_route_agents_result_totals_are_rewritten_to_the_providers_charge() {
        let model = catalog::route("openrouter").unwrap().model("deepseek/deepseek-v4.1-flash-1017").unwrap();
        let used = TokenCounts { input: 1_000_000, ..Default::default() };
        record("spend-rewrite", "spend-rewrite", "openrouter", model, &used, Some(0.0042), 1_000);
        let line = r#"{"type":"result","total_cost_usd":97.41,"cost_usd":97.41,"num_turns":1}"#;
        let out = rewrite_result_total(line, "spend-rewrite", false).expect("rewritten");
        let v: serde_json::Value = serde_json::from_str(&out).unwrap();
        assert_eq!(v["total_cost_usd"].as_f64(), Some(0.0042));
        assert_eq!(v["cost_usd"].as_f64(), Some(0.0042), "the first frame's turn cost is the whole total");
        // A second turn: the total is cumulative, the turn figure is the rise.
        record("spend-rewrite", "spend-rewrite", "openrouter", model, &used, Some(0.0058), 2_000);
        let out = rewrite_result_total(line, "spend-rewrite", false).expect("rewritten");
        let v: serde_json::Value = serde_json::from_str(&out).unwrap();
        let total = v["total_cost_usd"].as_f64().unwrap();
        assert!((total - 0.01).abs() < 1e-12, "{total}");
        let turn = v["cost_usd"].as_f64().unwrap();
        assert!((turn - 0.0058).abs() < 1e-12, "never the cumulative total: {turn}");
        assert_eq!(v["num_turns"].as_u64(), Some(1), "the rest of the frame is untouched");
        assert!(rewrite_result_total(r#"{"type":"assistant"}"#, "spend-rewrite", false).is_none(), "not a result frame");
        assert!(rewrite_result_total(line, "spend-estimate-only", false).is_none(), "no provider charge: unchanged");
    }

    /// The Bedrock case: the harness prices an id it does not know (and assumes 200K for it), and every figure it puts in the
    /// frame is its own. What the pane, the ledger and the audit read is the gateway's count.
    #[test]
    fn the_harnesss_per_model_figures_are_the_gateways_too() {
        let model = catalog::route("bedrock").unwrap().model("deepseek.v3.2").unwrap();
        let used = TokenCounts { input: 1_000_000, ..Default::default() };
        record("spend-usage", "spend-usage", "bedrock", model, &used, Some(0.21), 1_000);
        let line = r#"{"type":"result","total_cost_usd":1.31,"modelUsage":{"deepseek.v3.2":{"costUSD":1.0,"contextWindow":200000},"deepseek.v3.2[1m]":{"costUSD":0.31,"contextWindow":200000},"other":{"costUSD":0,"contextWindow":200000}}}"#;
        let out = rewrite_result_total(line, "spend-usage", true).unwrap();
        let v: serde_json::Value = serde_json::from_str(&out).unwrap();
        assert!((v["total_cost_usd"].as_f64().unwrap() - 0.21).abs() < 1e-12);
        let sum: f64 = ["deepseek.v3.2", "deepseek.v3.2[1m]", "other"].iter().map(|k| v["modelUsage"][k]["costUSD"].as_f64().unwrap()).sum();
        assert!((sum - 0.21).abs() < 1e-9, "the entries add up to the gateway's figure, not the harness's: {sum}");
        assert_eq!(v["modelUsage"]["deepseek.v3.2"]["contextWindow"].as_u64(), Some(164_000), "the catalog's window, not the harness's 200K");
        assert_eq!(v["modelUsage"]["deepseek.v3.2[1m]"]["contextWindow"].as_u64(), Some(164_000));
        assert_eq!(v["modelUsage"]["other"]["contextWindow"].as_u64(), Some(200_000), "a model that is not the route's is left");
    }

    #[test]
    fn a_route_agent_no_response_has_settled_for_shows_no_cost_of_the_harnesss() {
        let line = r#"{"type":"result","total_cost_usd":1.31,"modelUsage":{"m":{"costUSD":1.31}}}"#;
        assert!(rewrite_result_total(line, "spend-no-response", false).is_none(), "not on a route: the harness's figure stands");
        let v: serde_json::Value = serde_json::from_str(&rewrite_result_total(line, "spend-no-response", true).unwrap()).unwrap();
        assert_eq!((v["total_cost_usd"].as_f64(), v["modelUsage"]["m"]["costUSD"].as_f64()), (Some(0.0), Some(0.0)));
    }

    #[test]
    fn a_day_is_summed_over_routes_and_a_routes_over_agents_and_it_comes_back_from_the_store() {
        let model = catalog::route("openrouter").unwrap().model("deepseek/deepseek-v4.1-flash-1017").unwrap();
        let used = TokenCounts { input: 1_000_000, ..Default::default() };
        let now = agentmux_common::time::now_ms();
        record("spend-sum-a", "spend-sum-a", "route-x", model, &used, Some(1.5), now);
        record("spend-sum-a", "spend-sum-a", "route-y", model, &used, Some(0.5), now);
        record("spend-sum-b", "spend-sum-b", "route-x", model, &used, Some(2.0), now);
        assert!((today("spend-sum-a", now).cost_usd - 2.0).abs() < 1e-12, "both routes count for the agent");
        assert!((route_today_usd("route-x", now) - 3.5).abs() < 1e-12, "both agents count for the route");
        assert_eq!(alerted("spend-sum-a", now), 0);
        set_alerted("spend-sum-a", 50, now);
        assert_eq!(alerted("spend-sum-a", now), 50);
        assert!(agents_today(now).contains(&"spend-sum-a".to_string()));
        set_alerted("spend-sum-none", 100, now);
        assert_eq!(alerted("spend-sum-none", now), 100, "kept for an agent with no spend of its own");
        assert_eq!(today("spend-sum-none", now), Spend::default());

        // What was saved is what a restart reads back: the rows the table would write, loaded into a store.
        let store = Store::open(std::path::Path::new(":memory:")).unwrap();
        for (key, one) in table().lock().unwrap().iter().filter(|((a, _, _), _)| a == "spend-sum-a") {
            store.spend_day_save(&row_of(key, one)).unwrap();
        }
        table().lock().unwrap().retain(|(a, _, _), _| a != "spend-sum-a");
        assert_eq!(today("spend-sum-a", now), Spend::default());
        assert_eq!(restore(&store, now), 2);
        assert!((today("spend-sum-a", now).cost_usd - 2.0).abs() < 1e-12);
        assert_eq!(alerted("spend-sum-a", now), 50, "the alert already sent is not sent again after a restart");

        let removed = reset_today("spend-sum-a", now);
        assert!((removed - 2.0).abs() < 1e-12);
        assert_eq!(today("spend-sum-a", now), Spend::default());
        assert!((today("spend-sum-b", now).cost_usd - 2.0).abs() < 1e-12, "another agent's day is untouched");
    }

    #[test]
    fn a_days_spend_on_one_route_is_read_apart_from_the_agents_other_routes() {
        let now = 7_000_000_000;
        let model = catalog::route("openrouter").unwrap().model("deepseek/deepseek-v4.1-flash-1017").unwrap();
        let used = TokenCounts { input: 10, ..Default::default() };
        for _ in 0..3 {
            record("two-routes", "two-routes", "openrouter", model, &used, None, now);
        }
        set_day("two-routes", "dsh", &Spend { requests: 2, cost_usd: 0.5, ..Default::default() }, now);
        assert_eq!(today_on("two-routes", "dsh", now).requests, 2);
        assert_eq!(today_on("two-routes", "openrouter", now).requests, 3);
        assert_eq!(today("two-routes", now).requests, 5, "the day over every route is still the sum");
        assert_eq!(today_on("two-routes", "nowhere", now).requests, 0);
    }
}
