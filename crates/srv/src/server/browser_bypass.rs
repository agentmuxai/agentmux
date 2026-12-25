// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Bypass: the person lets the agent driving a browser pane act without
//! asking first, on the site(s) the pane is on, for a time they choose
//! (docs/specs/SPEC_BROWSER_PANE_BYPASS_2026_10_16.md).
//!
//! A grant lives only here, in memory: srv restarting ends every grant, and
//! the pane's `browser:bypass` meta key (srv-only, like `browser:attention`)
//! only mirrors it for the header strip. Only the person grants one: through
//! the host (`/api/v1/host/browser_bypass`, the Bypass button) or by answering
//! an agent's `request_bypass` banner, which also arrives only through the
//! host. An agent may end its own grant, never start one.
//!
//! A grant is for one pane (and the popup windows its page opens; a popup
//! pane has its own header and its own grant), one agent (the owner
//! when it was granted), the sites the person was shown, and a time limit.
//! Take over, closing the pane, a change of owner and the time limit end it,
//! and so do [`IDLE_LIMIT`] minutes without a `Browser` call from its agent
//! on the pane: a hung or stopped agent doesn't keep one alive. While the
//! person has paused the pane (`browser_actions`), both clocks stand still:
//! the agent can't call then, so it isn't going quiet.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use crate::server::browser_actions::{How, Kind};
use crate::server::browser_powers::{self, Power};
use crate::server::AppState;

/// Block meta key the browser pane's header reads.
pub(crate) const BYPASS_META_KEY: &str = "browser:bypass";

/// The durations the person can pick, in minutes. 60 is the default.
pub(crate) const CHOICES_MINUTES: [u64; 3] = [15, 60, 240];
pub(crate) const DEFAULT_MINUTES: u64 = 60;

/// After the person says No to an agent's request, the agent may not ask
/// again on that pane for this long.
pub(crate) const REQUEST_COOLDOWN: Duration = Duration::from_secs(10 * 60);

/// A grant ends after this long without a `Browser` call from its agent on
/// the pane ([`touch`]), with [`IDLE_REASON`]. Time the pane spends waiting
/// on the person (a hand-off, a question) doesn't count: the agent is waiting
/// for them then, not stuck.
pub(crate) const IDLE_LIMIT: Duration = Duration::from_secs(15 * 60);
pub(crate) const IDLE_REASON: &str = "no activity for 15 minutes";
const TIME_UP_REASON: &str = "its time ran out";

#[derive(Debug, Clone)]
pub(crate) struct Grant {
    /// Distinguishes this grant from a later one on the same pane, so an old
    /// expiry timer can't end a new grant.
    pub id: String,
    pub agent: String,
    /// The bound sites, in `allowed_origins` normal form.
    pub origins: Vec<String>,
    /// What the person allowed: committing clicks always, and any more they were shown.
    pub powers: Vec<Power>,
    pub minutes: u64,
    pub expires: Instant,
    /// For the header's countdown: milliseconds since the Unix epoch.
    pub expires_at_ms: i64,
    /// The agent's last `Browser` call on the pane, or the grant itself.
    last_active: Instant,
    /// Since when the person has paused the pane: the time limit and the
    /// idle limit stand still until they resume, then both move later by
    /// the paused time.
    pub paused_at: Option<Instant>,
    /// The standing row this grant was made from (`browser_standing`), for a
    /// grant that has no time limit: revoking the row ends it.
    pub standing: Option<String>,
}

impl Grant {
    fn live(&self) -> bool {
        self.paused_at.is_some() || Instant::now() < self.expires
    }

    /// Time left on the clock, which stands still while the pane is paused.
    fn left(&self, now: Instant) -> Duration {
        self.expires.saturating_duration_since(self.paused_at.unwrap_or(now))
    }

    pub(crate) fn minutes_left(&self) -> u64 {
        self.left(Instant::now()).as_secs().div_ceil(60)
    }

    /// Stop (`hold`) or restart the grant's clocks at `now`. Resuming moves
    /// its end and its idle deadline later by the paused time. Returns
    /// whether anything changed.
    fn hold(&mut self, hold: bool, now: Instant) -> bool {
        match (hold, self.paused_at) {
            (true, None) if now < self.expires => self.paused_at = Some(now),
            (false, Some(at)) => {
                (self.expires, self.expires_at_ms) =
                    crate::server::browser_actions::resumed_clock(self.expires, self.expires_at_ms, at, now);
                self.last_active += now.saturating_duration_since(at);
                self.paused_at = None;
            }
            _ => return false,
        }
        true
    }

    /// Cut the time left to `minutes` when it is longer: a grant lasts what an agent asked for, or less. A
    /// grant with no time limit (a standing row) is never cut. Returns the minutes it had left, when cut.
    fn shorten(&mut self, minutes: u64, now: Instant) -> Option<u64> {
        let dur = Duration::from_secs(minutes * 60);
        if self.standing.is_some() || self.left(now) <= dur {
            return None;
        }
        let was = self.minutes_left();
        self.expires = self.paused_at.unwrap_or(now) + dur;
        // The clock stands at the pause; resuming moves the end later by the time paused so far.
        let paused_for = self.paused_at.map_or(Duration::ZERO, |at| now.saturating_duration_since(at));
        self.expires_at_ms = chrono::Utc::now().timestamp_millis() - paused_for.as_millis() as i64 + dur.as_millis() as i64;
        self.minutes = minutes;
        Some(was)
    }

    pub(crate) fn allows(&self, power: Power) -> bool {
        self.powers.contains(&power)
    }

    /// Does this grant already give what a request for `power` asks? A grant
    /// that lets the terminal run freely covers a request to use it with a
    /// question per line (the laxer one holds the stricter).
    pub(crate) fn satisfies(&self, power: Power) -> bool {
        match power {
            Power::TerminalAsk => self.allows_terminal(),
            p => self.allows(p),
        }
    }

    /// May the agent type in a web terminal at all, whether or not each line asks?
    pub(crate) fn allows_terminal(&self) -> bool {
        self.allows(Power::Terminal) || self.allows(Power::TerminalAsk)
    }

    /// Does each line need the person's Run it? The stricter power wins when a
    /// grant carries both.
    pub(crate) fn asks_each_line(&self) -> bool {
        self.allows(Power::TerminalAsk)
    }

    /// Is `url` on the sites this grant is bound to? A page with no web
    /// origin (`about:blank`, `data:`) never is.
    pub(crate) fn covers(&self, url: &str) -> bool {
        agentmux_common::allowed_origins::target_origin(url).is_some()
            && agentmux_common::allowed_origins::allows(&self.origins, url)
    }
}

/// A grant, and the srv state it was made with: [`forget`]'s callers have
/// none of their own, and it still takes the header strip down through it.
struct Live {
    grant: Grant,
    state: Option<AppState>,
}

#[derive(Default)]
struct Table {
    grants: HashMap<String, Live>,
    declined: HashMap<String, Instant>,
}

fn table() -> std::sync::MutexGuard<'static, Table> {
    static T: OnceLock<Mutex<Table>> = OnceLock::new();
    T.get_or_init(Default::default).lock().unwrap_or_else(|p| p.into_inner())
}

/// Round `asked` to one of [`CHOICES_MINUTES`]: the nearest one not longer
/// than asked, and never past the longest. None gives the default.
pub(crate) fn clamp_minutes(asked: Option<u64>) -> u64 {
    let Some(asked) = asked else { return DEFAULT_MINUTES };
    CHOICES_MINUTES
        .iter()
        .rev()
        .find(|m| **m <= asked)
        .copied()
        .unwrap_or(CHOICES_MINUTES[0])
}

/// An agent asked for `minutes` while `pane` already holds its live grant: cut the grant to that when it has
/// longer left, so it lasts what was asked or less. Returns the grant as it is now and the minutes it had
/// left, when it was cut.
pub(crate) fn shorten(state: &AppState, pane: &str, agent: &str, minutes: u64) -> Option<(Grant, u64)> {
    let (g, was) = {
        let mut t = table();
        let live = t.grants.get_mut(pane)?;
        if !live.grant.live() || !live.grant.agent.eq_ignore_ascii_case(agent) {
            return None;
        }
        let was = live.grant.shorten(minutes, Instant::now())?;
        (live.grant.clone(), was)
    };
    publish(state, pane, strip_value(&g));
    let detail = format!("cut from {was} to {minutes} min, as the agent asked");
    crate::server::browser_actions::note(pane, agent, Kind::AutoApproveOn).detail(&detail).how(How::Allowed).record(state);
    // The watcher sleeps until the old end: a new one wakes at the new end (the old one finds the grant gone).
    tokio::spawn(watch(state.clone(), pane.to_string(), g.id.clone(), IDLE_LIMIT));
    Some((g, was))
}

/// The live grant on `pane` for `agent`, if any. An expired one is dropped
/// here, without waiting for its timer.
pub(crate) fn active_for(pane: &str, agent: &str) -> Option<Grant> {
    let g = {
        let mut t = table();
        let g = t.grants.get(pane)?.grant.clone();
        if !g.live() {
            t.grants.remove(pane);
            return None;
        }
        g
    };
    // Asked with the table unlocked: the rows have a lock of their own, held while a grant is made from one.
    if g.standing.as_deref().is_some_and(|row| crate::server::browser_standing::outlived_row(row, &g.origins, &g.powers)) {
        forget(pane, "its standing grant was revoked or changed");
        return None;
    }
    g.agent.eq_ignore_ascii_case(agent).then_some(g)
}

/// Does `pane` hold a live grant, whoever's?
pub(crate) fn active_for_any(pane: &str) -> bool {
    table().grants.get(pane).is_some_and(|l| l.grant.live())
}

/// Is the live grant on `pane` one made from a standing row?
pub(crate) fn is_standing(pane: &str) -> bool {
    table().grants.get(pane).is_some_and(|l| l.grant.standing.is_some() && l.grant.live())
}

/// Did the person decline a request on `pane` too recently for another?
pub(crate) fn cooling_down(pane: &str) -> Option<Duration> {
    let mut t = table();
    let at = *t.declined.get(pane)?;
    let left = REQUEST_COOLDOWN.checked_sub(at.elapsed());
    if left.is_none() {
        t.declined.remove(pane);
    }
    left
}

pub(crate) fn note_declined(pane: &str) {
    table().declined.insert(pane.to_string(), Instant::now());
}

/// Record a grant on `pane` for `agent` over `origins`, show it in the
/// pane's header, log it (`how`: the person's header button, or their answer
/// to the agent's request), and end it when its time is up or its agent goes
/// quiet. Replaces any grant the pane had.
pub(crate) fn grant(
    state: &AppState,
    pane: &str,
    agent: &str,
    origins: Vec<String>,
    powers: Vec<Power>,
    minutes: u64,
    how: How,
) -> Grant {
    grant_watched(state, pane, agent, origins, powers, minutes, how, IDLE_LIMIT)
}

/// A grant with no time limit, made from the person's standing row `row_id`
/// when `agent` works on a pane showing a site the row names. It ends like
/// any other (Stop, Take over, the pane closing, going idle), and when the row
/// is revoked or changed. After going idle or a changed row the next call makes
/// it again; after the person's Stop it doesn't, until they turn it on again
/// (`browser_standing::stop_by_person`).
pub(crate) fn grant_standing(
    state: &AppState,
    pane: &str,
    agent: &str,
    origins: Vec<String>,
    powers: Vec<Power>,
    row_id: &str,
) -> Grant {
    grant_made(state, pane, agent, origins, powers, Some(row_id.to_string()), 0, How::Allowed, IDLE_LIMIT)
}

fn grant_watched(
    state: &AppState,
    pane: &str,
    agent: &str,
    origins: Vec<String>,
    powers: Vec<Power>,
    minutes: u64,
    how: How,
    idle: Duration,
) -> Grant {
    grant_made(state, pane, agent, origins, powers, None, clamp_minutes(Some(minutes)), how, idle)
}

/// Stands in for "no limit" on a standing grant's clock: far enough that no
/// pane outlives it, so the time-limit code needs no second case.
const NO_LIMIT: Duration = Duration::from_secs(10 * 365 * 24 * 3600);

fn grant_made(
    state: &AppState,
    pane: &str,
    agent: &str,
    origins: Vec<String>,
    powers: Vec<Power>,
    standing: Option<String>,
    minutes: u64,
    how: How,
    idle: Duration,
) -> Grant {
    let dur = if standing.is_some() { NO_LIMIT } else { Duration::from_secs(minutes * 60) };
    let now = Instant::now();
    let g = Grant {
        id: uuid::Uuid::new_v4().to_string(),
        agent: agent.to_string(),
        origins,
        powers,
        minutes,
        expires: now + dur,
        expires_at_ms: chrono::Utc::now().timestamp_millis() + dur.as_millis() as i64,
        last_active: now,
        // Granted on a paused pane: its clocks start on resume.
        paused_at: crate::server::browser_actions::is_paused(pane).then_some(now),
        standing,
    };
    {
        let mut t = table();
        t.declined.remove(pane);
        t.grants.insert(pane.to_string(), Live { grant: g.clone(), state: Some(state.clone()) });
    }
    tracing::info!(
        pane = %pane, agent = %agent, sites = g.origins.len(), minutes,
        "[browser-bypass] granted: the agent acts without asking"
    );
    publish(state, pane, strip_value(&g));
    let how_long = if g.standing.is_some() { "always".to_string() } else { format!("{minutes} min") };
    let detail = format!("{how_long} on {} ({})", g.origins.join(", "), browser_powers::names(&g.powers).join(", "));
    crate::server::browser_actions::note(pane, agent, Kind::AutoApproveOn).detail(&detail).how(how).record(state);
    tokio::spawn(watch(state.clone(), pane.to_string(), g.id.clone(), idle));
    g
}

/// Stop (`hold`) or restart `pane`'s grant clocks: the person paused or
/// resumed the pane. The watcher needs no word: it finds the new deadlines
/// when it next wakes, which is never later than they are.
pub(crate) fn hold_clock(state: &AppState, pane: &str, hold: bool) {
    let g = {
        let mut t = table();
        let Some(l) = t.grants.get_mut(pane) else { return };
        if !l.grant.hold(hold, Instant::now()) {
            return;
        }
        l.grant.clone()
    };
    publish(state, pane, strip_value(&g));
}

/// "Pause all agent browsing" was turned on or off: hold every grant's clock
/// whose pane is paused now, and restart the rest.
pub(crate) fn hold_all(state: &AppState) {
    let panes: Vec<String> = table().grants.keys().cloned().collect();
    for pane in panes {
        hold_clock(state, &pane, crate::server::browser_actions::is_paused(&pane));
    }
}

/// A `Browser` call from `agent` on `target` (a pane, or a popup window,
/// whose grant is its opener's): it keeps that agent's grant there alive.
/// Every agent browser call resolves its pane through
/// `ui_handlers::target_block_id`, which calls this.
pub(crate) fn touch(target: &str, agent: &str) {
    let pane = crate::server::ui_handlers::banner_for(target).0;
    if let Some(l) = table().grants.get_mut(&pane).filter(|l| l.grant.agent.eq_ignore_ascii_case(agent)) {
        l.grant.last_active = Instant::now();
    }
}

/// What the watcher of grant `id` on `pane` does next.
#[derive(Debug, PartialEq)]
enum Due {
    /// The grant has ended or been replaced: stop watching.
    Gone,
    End(&'static str),
    /// Nothing yet: look again then.
    At(Instant),
}

/// Grant `id` on `pane` at `now`: past its time, or `idle` since its agent's
/// last `Browser` call there. `busy`: the pane waits on the person, which
/// counts as activity. A paused grant is never due.
fn due(pane: &str, id: &str, idle: Duration, now: Instant, busy: bool) -> Due {
    let mut t = table();
    let Some(g) = t.grants.get_mut(pane).map(|l| &mut l.grant).filter(|g| g.id == id) else {
        return Due::Gone;
    };
    if let Some(at) = g.paused_at {
        // Resuming moves both deadlines by the paused time, so neither can
        // come sooner than this much after now: look again then.
        let left = g.left(now).min((g.last_active + idle).saturating_duration_since(at));
        return Due::At(now + left.max(Duration::from_secs(1)));
    }
    if now >= g.expires {
        return Due::End(TIME_UP_REASON);
    }
    if busy {
        g.last_active = now;
    }
    let idle_at = g.last_active + idle;
    if now >= idle_at {
        return Due::End(IDLE_REASON);
    }
    Due::At(idle_at.min(g.expires))
}

/// One task per grant ends it on time or when its agent goes quiet. A
/// [`touch`] only moves the deadline: the task wakes at the old one, finds
/// the grant still in use, and sleeps until the new one.
async fn watch(state: AppState, pane: String, id: String, idle: Duration) {
    loop {
        let busy = crate::server::browser_attention::waiting_on_user(&pane).is_some();
        match due(&pane, &id, idle, Instant::now(), busy) {
            Due::Gone => return,
            Due::End(reason) => {
                end_if(&state, &pane, Some(&id), reason, true, How::TimedOut);
                return;
            }
            Due::At(at) => tokio::time::sleep_until(tokio::time::Instant::from_std(at)).await,
        }
    }
}

/// End `pane`'s grant, if it has one, and take the header strip down; with
/// `say_why`, the strip says why it ended instead (the person who ended it
/// themselves needs no note). Returns whether there was one. `how` is for
/// the action log: the agent's own stop is `Allowed`, the person's `ByUser`.
pub(crate) fn end(state: &AppState, pane: &str, reason: &str, say_why: bool, how: How) -> bool {
    end_if(state, pane, None, reason, say_why, how)
}

/// End every live grant made from standing row `row_id` (the row was revoked
/// or changed): each pane's strip comes down, and the agent's next call makes
/// a new grant from what the row says now, if it still says anything.
pub(crate) fn end_standing(state: &AppState, row_id: &str, reason: &str) -> usize {
    let panes: Vec<String> = table()
        .grants
        .iter()
        .filter(|(_, l)| l.grant.standing.as_deref() == Some(row_id))
        .map(|(p, _)| p.clone())
        .collect();
    panes.iter().filter(|p| end(state, p, reason, true, How::ByUser)).count()
}

/// End `pane`'s grant for callers that have no [`AppState`]: Take over,
/// closing the pane, a new owner. The strip is cleared through the state the
/// grant was made with, so it can't go on showing a grant that has ended.
pub(crate) fn forget(pane: &str, reason: &str) {
    let Some(live) = table().grants.remove(pane) else { return };
    tracing::info!(pane = %pane, reason = %reason, "[browser-bypass] ended");
    if let Some(state) = live.state {
        publish(&state, pane, Value::Null);
    }
}

fn end_if(state: &AppState, pane: &str, id: Option<&str>, reason: &str, say_why: bool, how: How) -> bool {
    let removed = {
        let mut t = table();
        match t.grants.get(pane) {
            Some(l) if id.is_none_or(|id| l.grant.id == id) => t.grants.remove(pane).map(|l| l.grant),
            _ => None,
        }
    };
    let Some(g) = removed else { return false };
    tracing::info!(pane = %pane, reason = %reason, "[browser-bypass] ended");
    // The note has no `expires_at`, so the header never takes it for a
    // grant; the next grant, or the host registering, replaces it.
    publish(state, pane, if say_why { json!({ "agent": g.agent, "ended": reason }) } else { Value::Null });
    crate::server::browser_actions::note(pane, &g.agent, Kind::AutoApproveOff).detail(reason).how(how).record(state);
    true
}

/// The header strip's copy of a live grant.
fn strip_value(g: &Grant) -> Value {
    let mut v = json!({
        "agent": g.agent, "origins": g.origins, "powers": browser_powers::names(&g.powers),
        "minutes": g.minutes, "expires_at": g.expires_at_ms,
    });
    if g.standing.is_some() {
        v["always"] = json!(true);
    }
    // Paused: the header shows the time left, which isn't running down.
    if g.paused_at.is_some() {
        v["paused_left"] = json!(g.left(Instant::now()).as_millis() as u64);
    }
    v
}

/// Write `value` as the header strip's `browser:bypass`.
fn publish(state: &AppState, pane: &str, value: Value) {
    let mut meta = crate::backend::obj::MetaMapType::new();
    meta.insert(BYPASS_META_KEY.to_string(), value);
    if let Err(e) = crate::server::http_shell::broadcast_meta_update(state, pane, &meta) {
        tracing::debug!(pane = %pane, error = %e, "[browser-bypass] header strip not updated");
    }
}

/// Clear every pane's strip. Called when the host registers: a grant never
/// survives srv restarting, and the strip, saved with the pane, must not
/// keep claiming one.
pub(crate) fn reset_strips(state: &AppState) {
    let live: Vec<String> = table().grants.keys().cloned().collect();
    let blocks = match state.mstore.get_all::<crate::backend::obj::Block>() {
        Ok(b) => b,
        Err(e) => {
            tracing::warn!(error = %e, "[browser-bypass] couldn't list panes to clear stale bypass strips");
            return;
        }
    };
    for b in blocks
        .into_iter()
        .filter(|b| !live.contains(&b.oid) && b.meta.get(BYPASS_META_KEY).is_some_and(|v| !v.is_null()))
    {
        publish(state, &b.oid, Value::Null);
    }
}

/// Does the committing click `what` (the approval's "Click \"…\"") spend
/// or move money? Those still ask under bypass (spec §11.2): the cost of a
/// mistake is money, and bulk jobs rarely pay. Matched by word stem
/// ("pay" covers payment, payments, paying), so it errs towards asking.
pub(crate) fn is_payment(what: &str) -> bool {
    let w = what.to_ascii_lowercase();
    let words: Vec<&str> = w.split(|c: char| !c.is_ascii_alphanumeric()).filter(|s| !s.is_empty()).collect();
    // A word starting with one of these: pay, payment, purchase, checkout,
    // transfer, donation, subscription, withdrawal, remittance, deposit, refund.
    const STEMS: [&str; 11] =
        ["pay", "purchas", "checkout", "transfer", "donat", "subscri", "withdraw", "remit", "deposit", "refund", "billing"];
    // Words a stem would get wrong ("payload"), or that only count whole.
    const NOT: [&str; 2] = ["payload", "payloads"];
    const WHOLE: [&str; 8] = ["buy", "buys", "order", "orders", "paid", "wire", "bid", "tip"];
    const PAIRS: [[&str; 2]; 6] =
        [["check", "out"], ["place", "order"], ["send", "money"], ["send", "funds"], ["add", "funds"], ["add", "money"]];
    words.iter().any(|x| !NOT.contains(x) && (STEMS.iter().any(|s| x.starts_with(s)) || WHOLE.contains(x)))
        || words.windows(2).any(|p| PAIRS.iter().any(|q| p == q))
}

/// A description that opens with one of these tells the person to pay.
const COMMANDS: [&str; 6] = ["pay", "buy", "confirm", "complete", "place", "make"];

/// The wallets and pay apps whose name ends in "Pay". A page of payment methods lists a row, tab or link for
/// each, and opening one pays nothing. Only these: any other name with "Pay" in it (an unknown brand, "Quick
/// Pay", "Approve Kakao Pay") asks, as it always did. Keep in step with `BRANDS` in `click_label.js`.
const BRANDS: [&str; 14] = [
    "apple pay", "google pay", "samsung pay", "amazon pay", "kakao pay", "naver pay", "toss pay", "cash app pay",
    "shop pay", "meta pay", "microsoft pay", "venmo pay", "link pay", "alipay",
];

/// Is `name`, whole, one of the [`BRANDS`]?
pub(crate) fn is_brand_pay(name: &str) -> bool {
    let name = name.split_whitespace().collect::<Vec<_>>().join(" ").to_ascii_lowercase();
    BRANDS.contains(&name.trim_end_matches(['.', '!']))
}

/// `name` without its plan names ("Pay-as-you-go", "Pay-per-use"): a `pay-as-` or `pay-per-` at the start
/// of a word and the letters, digits, `_` and `-` after it. Done as `click_label.js` does it, so both judge
/// the same text.
fn without_plans(name: &str) -> String {
    let lower = name.to_ascii_lowercase();
    let (bytes, mut out, mut i) = (lower.as_bytes(), String::new(), 0);
    let word = |b: u8| b.is_ascii_alphanumeric() || b == b'_';
    while i < name.len() {
        let at_word_start = i == 0 || !word(bytes[i - 1]);
        if at_word_start && (lower[i..].starts_with("pay-as-") || lower[i..].starts_with("pay-per-")) {
            let skip = lower[i..].bytes().take_while(|&b| word(b) || b == b'-').count();
            out.push(' ');
            i += skip;
        } else {
            let ch = name[i..].chars().next().unwrap_or(' ');
            out.push(ch);
            i += ch.len_utf8();
        }
    }
    out
}

/// The name in a click's `what` (`Click "Kakao Pay"`): what is between the first and the last quote.
fn quoted(what: &str) -> &str {
    match (what.find('"'), what.rfind('"')) {
        (Some(a), Some(b)) if b > a => &what[a + 1..b],
        _ => what,
    }
}

/// Does the committing click `what` (with the element's `description` under its name) spend or move
/// money? [`is_payment`] on both, except that a brand's name ("Kakao Pay") is not one: a payment-methods
/// page lists dozens, and a click on one opens its settings. Its description still counts when it opens
/// with a command ("Pay $20.00 now").
pub(crate) fn click_is_payment(what: &str, description: &str, submits: bool) -> bool {
    // A control that submits a form is judged on its name as it is: a checkout's "Apple Pay" submit pays.
    if submits {
        return is_payment(what) || is_payment(description);
    }
    // A plan's name ("Pay-as-you-go", "Pay-per-use") is taken out as the page's script takes it out, and
    // what is left is judged: "Pay-as-you-go: Pay now" is still a command to pay.
    let name = without_plans(quoted(what)).split_whitespace().collect::<Vec<_>>().join(" ");
    if name.is_empty() || is_brand_pay(&name) {
        let first = description.split(|c: char| !c.is_ascii_alphanumeric()).find(|w| !w.is_empty()).unwrap_or("");
        return (COMMANDS.contains(&first.to_ascii_lowercase().as_str()) && is_payment(description))
            || outside_of(what).as_deref().is_some_and(is_payment);
    }
    // What `what` says outside the name (a frame from a payment site) is judged as it always was.
    is_payment(&name) || is_payment(description) || outside_of(what).as_deref().is_some_and(is_payment)
}

/// What `what` says around the quoted name: ` (in a frame from https://pay.example.com)`.
fn outside_of(what: &str) -> Option<String> {
    let (a, b) = (what.find('"')?, what.rfind('"')?);
    (b > a).then(|| format!("{} {}", &what[..a], &what[b + 1..]))
}

/// The sites a grant on `pane` binds to: the origin of the page it shows
/// (`url`, as the host reports it), and its site list if it has one.
pub(crate) fn origins_for(pane: &str, url: &str) -> Result<Vec<String>, String> {
    let origin = agentmux_common::allowed_origins::target_origin(url)
        .ok_or_else(|| "the pane isn't showing a web page; open the site first".to_string())?;
    let mut out = vec![origin];
    for o in crate::server::browser_allowlist::list_for(pane).unwrap_or_default() {
        if !out.contains(&o) {
            out.push(o);
        }
    }
    Ok(out)
}

/// A live grant on `pane` for `agent` over github.com, for other modules'
/// tests (no `AppState` needed).
#[cfg(test)]
pub(crate) fn tests_put(pane: &str, agent: &str) {
    tests::put(pane, agent, &["https://github.com"], 60);
}

/// A real grant (strip and watcher) that ends after `idle` without a
/// `Browser` call, for other modules' tests.
#[cfg(test)]
pub(crate) fn tests_grant_idle(state: &AppState, pane: &str, agent: &str, idle: Duration) -> Grant {
    grant_watched(state, pane, agent, vec!["https://github.com".to_string()], vec![Power::Clicks], 15, How::ByUser, idle)
}

#[cfg(test)]
mod tests {
    use super::*;

    pub(super) fn put(pane: &str, agent: &str, origins: &[&str], secs: u64) {
        let grant = Grant {
            id: format!("{pane}-id"),
            agent: agent.to_string(),
            origins: origins.iter().map(|s| s.to_string()).collect(),
            powers: vec![Power::Clicks],
            minutes: 1,
            expires: Instant::now() + Duration::from_secs(secs),
            expires_at_ms: 0,
            last_active: Instant::now(),
            paused_at: None,
            standing: None,
        };
        table().grants.insert(pane.to_string(), Live { grant, state: None });
    }

    #[test]
    fn a_pause_stops_both_clocks_and_resume_restarts_them() {
        let idle = IDLE_LIMIT;
        let t0 = Instant::now();
        // Paused right after the agent's last call, with 30 minutes left.
        put("bp-held", "naki", &["https://github.com"], 60);
        {
            let mut t = table();
            let g = &mut t.grants.get_mut("bp-held").unwrap().grant;
            g.last_active = t0;
            g.paused_at = Some(t0);
            g.expires = t0 + Duration::from_secs(30 * 60);
        }
        // Paused for longer than the idle limit: still not due.
        let later = t0 + idle + Duration::from_secs(120);
        assert!(matches!(due("bp-held", "bp-held-id", idle, later, false), Due::At(_)), "paused, so not due");
        assert!(active_for("bp-held", "naki").is_some(), "a paused grant stays");
        // Resume: the idle deadline is a whole quiet IDLE_LIMIT away again,
        // and the end the 30 minutes it had left.
        assert!(table().grants.get_mut("bp-held").unwrap().grant.hold(false, later));
        let g = active_for("bp-held", "naki").unwrap();
        assert_eq!(g.paused_at, None);
        assert_eq!(g.expires, later + Duration::from_secs(30 * 60));
        assert_eq!(due("bp-held", "bp-held-id", idle, later, false), Due::At(later + idle));
        assert!(matches!(due("bp-held", "bp-held-id", idle, later + idle - Duration::from_secs(1), false), Due::At(_)));
        assert_eq!(due("bp-held", "bp-held-id", idle, later + idle, false), Due::End(IDLE_REASON));
        forget("bp-held", "test");
    }

    #[test]
    fn a_paused_grant_does_not_run_out() {
        put("bp-held-time", "naki", &["https://github.com"], 0);
        let now = Instant::now();
        table().grants.get_mut("bp-held-time").unwrap().grant.paused_at = Some(now);
        assert!(active_for("bp-held-time", "naki").is_some(), "a paused grant stays, though its time is past");
        let Due::At(at) = due("bp-held-time", "bp-held-time-id", IDLE_LIMIT, now, false) else { panic!("not ended") };
        assert_eq!(at, now + Duration::from_secs(1), "the watcher looks again rather than ending it");
        table().grants.get_mut("bp-held-time").unwrap().grant.paused_at = None;
        assert!(active_for("bp-held-time", "naki").is_none());
    }

    fn quiet_for(pane: &str, d: Duration) {
        table().grants.get_mut(pane).unwrap().grant.last_active = Instant::now() - d;
    }

    #[test]
    fn a_grant_ends_after_its_agent_goes_quiet() {
        let idle = Duration::from_secs(15 * 60);
        put("bp-idle", "naki", &["https://github.com"], 3600);
        let id = "bp-idle-id";
        // Fresh: look again when the idle limit would be reached.
        let Due::At(at) = due("bp-idle", id, idle, Instant::now(), false) else { panic!("not due yet") };
        assert!(at > Instant::now() + Duration::from_secs(14 * 60));
        quiet_for("bp-idle", idle + Duration::from_secs(1));
        assert_eq!(due("bp-idle", id, idle, Instant::now(), false), Due::End(IDLE_REASON));
        // Another grant's watcher, or one for a replaced grant, stops.
        assert_eq!(due("bp-idle", "an-older-grant", idle, Instant::now(), false), Due::Gone);
        assert_eq!(due("bp-none", id, idle, Instant::now(), false), Due::Gone);
        forget("bp-idle", "test");
    }

    #[test]
    fn a_browser_call_from_its_agent_keeps_a_grant_alive() {
        let idle = Duration::from_secs(15 * 60);
        put("bp-touch", "naki", &["https://github.com"], 3600);
        quiet_for("bp-touch", idle + Duration::from_secs(1));
        // Another agent's call doesn't count.
        touch("bp-touch", "korp");
        assert_eq!(due("bp-touch", "bp-touch-id", idle, Instant::now(), false), Due::End(IDLE_REASON));
        touch("bp-touch", "Naki");
        assert!(matches!(due("bp-touch", "bp-touch-id", idle, Instant::now(), false), Due::At(_)));
        forget("bp-touch", "test");
    }

    #[test]
    fn waiting_on_the_person_is_not_going_quiet() {
        let idle = Duration::from_secs(15 * 60);
        put("bp-busy", "naki", &["https://github.com"], 3600);
        quiet_for("bp-busy", idle + Duration::from_secs(60));
        // A hand-off is up: the agent waits for the person, it isn't stuck.
        assert!(matches!(due("bp-busy", "bp-busy-id", idle, Instant::now(), true), Due::At(_)));
        // And the wait counts as activity once it's over.
        assert!(matches!(due("bp-busy", "bp-busy-id", idle, Instant::now(), false), Due::At(_)));
        forget("bp-busy", "test");
    }

    #[test]
    fn the_time_limit_ends_a_grant_however_busy() {
        put("bp-time", "naki", &["https://github.com"], 0);
        assert_eq!(due("bp-time", "bp-time-id", Duration::from_secs(900), Instant::now(), true), Due::End(TIME_UP_REASON));
        forget("bp-time", "test");
    }

    #[test]
    fn asking_about_each_line_is_the_stricter_terminal_and_a_free_one_covers_a_request_for_it() {
        put("bp-ask", "naki", &["https://github.com"], 60);
        let power = |p: Power| table().grants.get_mut("bp-ask").unwrap().grant.powers.push(p);
        let g = || active_for("bp-ask", "naki").unwrap();
        assert!(!g().allows_terminal() && !g().asks_each_line());
        power(Power::Terminal);
        assert!(g().allows_terminal() && !g().asks_each_line(), "a free terminal runs without asking");
        assert!(g().satisfies(Power::TerminalAsk), "a request to use it with questions needs nothing more");
        power(Power::TerminalAsk);
        assert!(g().asks_each_line(), "both: the stricter wins");
        table().grants.get_mut("bp-ask").unwrap().grant.powers.retain(|p| *p != Power::Terminal);
        assert!(g().allows_terminal() && g().asks_each_line());
        assert!(!g().satisfies(Power::Terminal), "asking each line does not give the free terminal");
        forget("bp-ask", "test");
    }

    #[test]
    fn a_grant_allows_only_the_powers_it_names() {
        put("bp-powers", "naki", &["https://github.com"], 60);
        let g = active_for("bp-powers", "naki").unwrap();
        assert!(g.allows(Power::Clicks));
        assert!(!g.allows(Power::Terminal), "a grant made for clicks does not carry the terminal");
        table().grants.get_mut("bp-powers").unwrap().grant.powers.push(Power::Terminal);
        assert!(active_for("bp-powers", "naki").unwrap().allows(Power::Terminal));
        forget("bp-powers", "test");
    }

    #[test]
    fn enter_and_space_need_their_own_power_and_a_covered_page() {
        put("bp-keys", "naki", &["https://github.com"], 60);
        let g = active_for("bp-keys", "naki").unwrap();
        assert!(!g.allows(Power::EnterSpace), "clicks alone don't press keys");
        table().grants.get_mut("bp-keys").unwrap().grant.powers.push(Power::EnterSpace);
        let g = active_for("bp-keys", "naki").unwrap();
        assert!(g.allows(Power::EnterSpace) && g.satisfies(Power::EnterSpace));
        assert!(!g.allows_terminal(), "the keys are not the terminal");
        assert!(g.covers("https://github.com/x") && !g.covers("https://evil.example/"));
        forget("bp-keys", "test");
    }

    #[test]
    fn a_held_file_chooser_needs_the_uploads_power_and_a_covered_page() {
        put("bp-up", "naki", &["https://github.com"], 60);
        assert!(!active_for("bp-up", "naki").unwrap().allows(Power::Uploads), "clicks alone don't fill a chooser");
        table().grants.get_mut("bp-up").unwrap().grant.powers.push(Power::Uploads);
        let g = active_for("bp-up", "naki").unwrap();
        assert!(g.allows(Power::Uploads) && !g.allows(Power::EnterSpace));
        assert!(g.covers("https://github.com/upload") && !g.covers("https://evil.example/"));
        forget("bp-up", "test");
    }

    #[test]
    fn a_grant_is_for_its_agent_only() {
        put("bp-agent", "naki", &["https://github.com"], 60);
        assert!(active_for("bp-agent", "Naki").is_some());
        assert!(active_for("bp-agent", "korp").is_none());
        forget("bp-agent", "test");
        assert!(active_for("bp-agent", "naki").is_none());
    }

    #[test]
    fn an_expired_grant_is_gone_without_its_timer() {
        put("bp-expired", "naki", &["https://github.com"], 0);
        assert!(active_for("bp-expired", "naki").is_none());
        assert!(!table().grants.contains_key("bp-expired"), "dropped when found expired");
    }

    #[test]
    fn a_grant_covers_only_its_sites() {
        put("bp-sites", "naki", &["https://github.com", "https://*.example.com"], 60);
        let g = active_for("bp-sites", "naki").unwrap();
        assert!(g.covers("https://github.com/example/repo/issues/1"));
        assert!(g.covers("https://docs.example.com/x"));
        assert!(!g.covers("https://accounts.google.com/o/oauth2"));
        assert!(!g.covers("http://github.com/"), "another scheme is another site");
        assert!(!g.covers("about:blank"), "a page with no origin is never covered");
        assert!(!g.covers("data:text/html,hi"));
        forget("bp-sites", "test");
    }

    #[test]
    fn durations_round_down_to_a_choice_and_cap() {
        assert_eq!(clamp_minutes(None), 60);
        assert_eq!(clamp_minutes(Some(15)), 15);
        assert_eq!(clamp_minutes(Some(30)), 15);
        assert_eq!(clamp_minutes(Some(60)), 60);
        assert_eq!(clamp_minutes(Some(90)), 60);
        assert_eq!(clamp_minutes(Some(10_000)), 240);
        assert_eq!(clamp_minutes(Some(1)), 15);
    }

    fn bare_grant(minutes: u64, standing: Option<String>) -> Grant {
        let now = Instant::now();
        let dur = if standing.is_some() { NO_LIMIT } else { Duration::from_secs(minutes * 60) };
        Grant {
            id: "g".into(),
            agent: "a".into(),
            origins: vec![],
            powers: vec![Power::Clicks],
            minutes,
            expires: now + dur,
            expires_at_ms: 0,
            last_active: now,
            paused_at: None,
            standing,
        }
    }

    #[test]
    fn an_ask_for_less_cuts_a_longer_grant_and_an_ask_for_more_does_not_stretch_it() {
        let now = Instant::now();
        let mut g = bare_grant(60, None);
        assert_eq!(g.shorten(15, now), Some(60), "a 60 minute grant asked for 15 is cut to 15");
        assert_eq!(g.minutes, 15);
        assert!((14..=15).contains(&g.minutes_left()), "{}", g.minutes_left());
        assert_eq!(g.shorten(60, now), None, "asking for more never stretches it");
        assert_eq!(g.shorten(15, now), None, "nor does asking for what is left");
        let mut always = bare_grant(0, Some("row".into()));
        assert_eq!(always.shorten(15, now), None, "a standing grant has no clock to cut");
        let mut paused = bare_grant(60, None);
        let ten_minutes_ago = now.checked_sub(Duration::from_secs(600)).unwrap_or(now);
        paused.paused_at = Some(ten_minutes_ago);
        // Paused ten minutes ago with sixty minutes then left: its clock stands at the pause.
        paused.expires = ten_minutes_ago + Duration::from_secs(3600);
        assert_eq!(paused.shorten(15, now), Some(60));
        assert!((14..=15).contains(&paused.minutes_left()));
        // The header's end is 15 minutes after the pause, which resuming moves later by the time paused.
        let end_in_ms = paused.expires_at_ms - chrono::Utc::now().timestamp_millis();
        let expected = 15 * 60_000 - now.saturating_duration_since(ten_minutes_ago).as_millis() as i64;
        assert!((end_in_ms - expected).abs() < 5_000, "{end_in_ms} vs {expected}");
    }

    #[test]
    fn payments_are_recognised() {
        for what in [
            "Click \"Pay now\"",
            "Click \"Buy\"",
            "Click \"Place order\"",
            "Click \"Check out\"",
            "Click \"Checkout\"",
            "Click \"Transfer funds\"",
            "Click \"Confirm payment\"",
            "Click \"Make a payment\"",
            "Click \"Submit payment\"",
            "Click \"Send money\"",
            "Click \"Withdraw\"",
            "Click \"Wire funds\"",
            "Click \"Purchase subscription\"",
            "Click \"Donate\"",
        ] {
            assert!(is_payment(what), "{what}");
        }
        for what in [
            "Click \"Delete draft\"",
            "Click \"Submit\"",
            "Click \"Send\"",
            "Click \"Send message\"",
            "Click \"Reorder list\"",
            "Click \"Payload settings\"",
            "Click \"Delete revision\"",
            "Click \"Confirm\"",
        ] {
            assert!(!is_payment(what), "{what}");
        }
    }

    #[test]
    fn a_brand_with_pay_in_its_name_is_not_a_payment_but_a_command_is() {
        for what in [
            "Click \"Kakao Pay\"",
            "Click \"Cash App Pay\"",
            "Click \"Apple Pay\"",
            "Click \"Google Pay\"",
            "Click \"Pay-as-you-go\"",
        ] {
            assert!(!click_is_payment(what, "", false), "{what}");
            assert!(!click_is_payment(what, "Accept payments from customers in Korea", false), "{what} with a description");
            assert!(click_is_payment(what, "", true), "{what} as a submit control");
        }
        for (what, description) in [
            ("Click \"Pay\"", ""),
            ("Click \"Pay now\"", ""),
            ("Click \"Pay $5.46\"", ""),
            ("Click \"Place order\"", ""),
            ("Click \"Confirm and Pay\"", ""),
            ("Click \"Click to Pay\"", ""),
            ("Click \"Pay with Apple Pay\"", ""),
            ("Click \"Kakao Pay\" (in a frame from https://pay.example.com)", ""),
            ("Click \"Confirm\" (in a frame from https://checkout.example.com)", ""),
            ("Click \"Unsubscribe Apple Pay\"", ""),
            ("Click \"Post Kakao Pay\"", ""),
            ("Click \"Publish Kakao Pay\"", ""),
            ("Click \"Kakao Pay $20\"", ""),
            ("Click \"Quick Pay\"", ""),
            ("Click \"Approve Kakao Pay\"", ""),
            ("Click \"Charge Apple Pay\"", ""),
            ("Click \"Bill Pay\"", ""),
            ("Click \"Pay-as-you-go:Pay now\"", ""),
            ("Click \"Pay-as-you-go: Pay now\"", ""),
            ("Click \"Pay-per-use - Pay $20\"", ""),
            ("Click \"Pay-as-you-go\"", "Pay now"),
            ("Click \"Confirm And Pay\"", ""),
            ("Click \"Proceed To Pay\"", ""),
            ("Click \"CLICK TO PAY\"", ""),
            ("Click \"Confirm Apple Pay\"", ""),
            ("Click \"Place Order And Pay\"", ""),
            ("Click \"Apple Pay\"", "Pay $20.00 now"),
            ("Click \"Continue\"", "Pay now"),
        ] {
            assert!(click_is_payment(what, description, false), "{what} / {description}");
        }
    }

    #[test]
    fn a_payment_under_a_grant_says_so_in_its_banner() {
        use crate::server::browser_bypass_routes::payment_exception;
        put("bp-pay-note", "korp", &["https://github.com"], 60);
        let ask = |what: &str| json!({ "what": what, "page": "https://github.com/a/b", "why": "its name says \"Pay\"" });
        let note = Some("auto-approve is on for this site, but a payment always asks");
        assert_eq!(payment_exception("bp-pay-note", "korp", &ask("Click \"Pay now\"")), note);
        assert_eq!(payment_exception("bp-pay-note", "korp", &ask("Click \"Kakao Pay\"")), None);
        let submit = json!({ "what": "Click \"Apple Pay\"", "page": "https://github.com/a/b", "action": "https://github.com/pay", "why": "it submits a form" });
        assert_eq!(payment_exception("bp-pay-note", "korp", &submit), note, "a checkout's submit control named Apple Pay pays");
        assert_eq!(payment_exception("bp-pay-note", "other", &ask("Click \"Pay now\"")), None, "another agent holds no grant");
        assert_eq!(payment_exception("bp-no-grant", "korp", &ask("Click \"Pay now\"")), None);
        let elsewhere = json!({ "what": "Click \"Pay now\"", "page": "https://example.org/x" });
        assert_eq!(payment_exception("bp-pay-note", "korp", &elsewhere), None, "off the granted sites auto-approve says nothing");
    }

    #[test]
    fn a_no_cools_down() {
        assert!(cooling_down("bp-cool").is_none());
        note_declined("bp-cool");
        assert!(cooling_down("bp-cool").is_some());
        table().declined.insert("bp-cool".into(), Instant::now() - REQUEST_COOLDOWN - Duration::from_secs(1));
        assert!(cooling_down("bp-cool").is_none());
    }
}
