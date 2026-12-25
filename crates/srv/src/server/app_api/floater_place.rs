// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What an agent asked for a floating pane, checked here, resolved by the window
//! (docs/specs/SPEC_AGENT_PANE_PLACEMENT_FLOATING_2026_11_22.md §2.1, §3).
//!
//! srv cannot reach a window's screen, so the request goes to the caller's own window in the
//! `openfloatingpane` event and the window answers with `pane.floatplaced`, the same request, wait and
//! answer shape `block.reveal` uses. This module checks the arguments, fills the defaults (a browser's
//! size and place), builds the event's `place` and holds the waits.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use crate::backend::mps_events::FloaterPlace;
use crate::backend::rpc_types::{CommandPaneOpenData, Placed};

/// How long an open waits for its window to say where it put the pane. A window that is hidden or still
/// starting answers late: the open then says `queued`.
pub(crate) const WAIT: Duration = Duration::from_secs(5);

/// The most floating panes one agent has open at a time.
pub(crate) const MAX_FLOATERS: usize = 4;

/// A floating browser an agent opens with no size: 1040 x 760 CSS pixels, at most 90% of the work area, flush right.
const BROWSER_WIDTH: f64 = 1040.0;
const BROWSER_HEIGHT: f64 = 760.0;
const BROWSER_MAX_SHARE: f64 = 0.9;
const BROWSER_SPOT: &str = "right";

/// The named places in the work area.
pub(crate) const SPOTS: [&str; 9] =
    ["center", "right", "left", "top", "bottom", "top-right", "top-left", "bottom-right", "bottom-left"];

/// Copies the floating-pane request of `from` onto `to`, for a request that was rebuilt from a fixed field list.
pub(crate) fn carry_over(from: &CommandPaneOpenData, to: &mut CommandPaneOpenData) {
    to.floating = from.floating;
    to.width = from.width.clone();
    to.height = from.height.clone();
    to.spot = from.spot.clone();
    to.x = from.x;
    to.y = from.y;
}

/// Whether the request names any placement.
pub(crate) fn names_placement(cmd: &CommandPaneOpenData) -> bool {
    cmd.width.is_some() || cmd.height.is_some() || cmd.spot.is_some() || cmd.x.is_some() || cmd.y.is_some()
}

/// One size argument: a positive number of CSS pixels, or a share of the work area (`"60%"`).
fn check_size(name: &str, v: &serde_json::Value) -> Result<(), String> {
    let bad = || format!("INVALID_ARG: {name} is a number of CSS pixels (such as 900) or a share of the work area (such as \"60%\"), not {v}");
    match v {
        serde_json::Value::Number(n) => n.as_f64().filter(|f| f.is_finite() && *f > 0.0).map(|_| ()).ok_or_else(bad),
        serde_json::Value::String(s) => {
            let share = s.trim().strip_suffix('%').and_then(|n| n.trim().parse::<f64>().ok());
            share.filter(|p| p.is_finite() && *p > 0.0 && *p <= 100.0).map(|_| ()).ok_or_else(bad)
        }
        _ => Err(bad()),
    }
}

/// The placement arguments, checked. They place a floating pane, so without `floating: true` they are refused,
/// and the text says what to add.
pub(crate) fn check(cmd: &CommandPaneOpenData) -> Result<(), String> {
    if !names_placement(cmd) {
        return Ok(());
    }
    if cmd.floating != Some(true) {
        return Err("INVALID_ARG: width, height, spot, x and y place a floating pane: add floating: true".to_string());
    }
    if let Some(w) = &cmd.width {
        check_size("width", w)?;
    }
    if let Some(h) = &cmd.height {
        check_size("height", h)?;
    }
    if let Some(spot) = cmd.spot.as_deref() {
        if !SPOTS.contains(&spot) {
            return Err(format!("INVALID_ARG: spot {spot:?} is not one of {}", SPOTS.join(", ")));
        }
    }
    match (cmd.x, cmd.y) {
        (Some(_), None) | (None, Some(_)) => {
            return Err("INVALID_ARG: x and y go together: give both, or use spot (x and y win over spot)".to_string())
        }
        (Some(x), Some(y)) if !(x.is_finite() && y.is_finite()) => return Err("INVALID_ARG: x and y are numbers of CSS pixels".to_string()),
        _ => {}
    }
    Ok(())
}

/// A floating browser an agent opens with no size is 1040 x 760 flush right, unless the request says otherwise;
/// each of width, height and the place keeps what the agent gave. Returns the share cap that goes with the default.
pub(crate) fn browser_defaults(cmd: &mut CommandPaneOpenData) -> Option<f64> {
    let sized = cmd.width.is_some() || cmd.height.is_some();
    if cmd.width.is_none() {
        cmd.width = Some(serde_json::json!(BROWSER_WIDTH));
    }
    if cmd.height.is_none() {
        cmd.height = Some(serde_json::json!(BROWSER_HEIGHT));
    }
    if cmd.spot.is_none() && cmd.x.is_none() {
        cmd.spot = Some(BROWSER_SPOT.to_string());
        cmd.floater_default_place = true;
    }
    (!sized).then_some(BROWSER_MAX_SHARE)
}

/// A browser open's floating arguments onto the pane request, checked, with a floating browser's defaults. The
/// opener is the caller's token's UID, as `pane.open` records an agent's pane; the signed id for a caller with none.
pub(crate) fn for_browser(
    cmd: &mut CommandPaneOpenData,
    req: &agentmux_common::api_types::UiBrowserOpenRequest,
    caller: Option<&crate::server::caller::Caller>,
) -> Result<(), String> {
    let place = &req.place;
    (cmd.width, cmd.height, cmd.spot, cmd.x, cmd.y) = (place.width.clone(), place.height.clone(), place.spot.clone(), place.x, place.y);
    cmd.opener = Some(caller.and_then(|c| c.uid()).map_or_else(|| req.auth.agent_id.clone(), str::to_string));
    cmd.floating = req.floating.filter(|f| *f);
    // A background session is a floating window no screen shows; `visible: false` wins over `floating: false`.
    if req.visible == Some(false) {
        if let Some(why) = background_refusal(BACKGROUND_PLATFORM) {
            return Err(why);
        }
        (cmd.floating, cmd.background) = (Some(true), true);
    }
    check(cmd)?;
    // A floating browser with no size is 1040 x 760 flush right, held to 90% of the work area.
    if cmd.floating == Some(true) {
        cmd.floater_max_share = browser_defaults(cmd);
    }
    Ok(())
}

/// `agent:floatbrowsers`: the person has chosen that every browser an agent opens floats, unless the open says where
/// it goes (docs/specs/SPEC_AGENT_PANE_PLACEMENT_FLOATING_2026_11_22.md §4, choice 1). Off by default.
pub(crate) const SETTING_FLOAT_BROWSERS: &str = "agent:floatbrowsers";

/// Whether a browser open floats by the setting: it is on, the open said nothing about `floating` (an explicit
/// `floating: false` keeps the browser docked) and named no split, and the agent has room under its cap of four.
/// A default never refuses an open: at the cap the browser opens docked, as it would with the setting off.
pub(crate) fn float_default(on: bool, asked: Option<bool>, split: bool, open: usize) -> bool {
    on && asked.is_none() && !split && open < MAX_FLOATERS
}

/// Whether the agent's own pane is in a tab that is behind another: its workspace is open in a window, and that window
/// shows another tab. A browser docked there is not shown to the person, and a click on it is refused (#49384). False
/// when the pane or its workspace is unknown, and when no window has the workspace open (nothing shows any tab).
pub(crate) fn own_tab_is_behind(mstore: &crate::backend::storage::store::Store, own: &str) -> bool {
    use crate::backend::obj::{Window, Workspace};
    let Some(target) = crate::backend::notify::router::resolve_click_target(mstore, own) else { return false };
    let Some(workspace) = target.workspace_id.and_then(|w| mstore.get::<Workspace>(&w).ok().flatten()) else { return false };
    !target.window_ids.is_empty()
        && target.window_ids.iter().any(|w| mstore.get::<Window>(w).ok().flatten().is_some())
        && !workspace.activetabid.is_empty()
        && workspace.activetabid != target.tab_id
}

/// What a browser open that names no placement says when it floated because the agent's own tab is behind another.
const FLOATED_BECAUSE_BEHIND: &str = "your own tab is behind another one, so this browser opened floating: a pane the person sees without it taking their focus, where you can click. Pass split or floating: false to dock it in your tab instead";

/// Make a browser open float when it names no placement and either `agent:floatbrowsers` says so
/// ([`float_default`], and under the shared rate limit of an agent's floating opens) or the agent's own tab is behind
/// another (a docked browser would be in a tab nobody sees). A floating browser has its defaults. Whether it floated
/// only because the tab is behind is the `Ok` value, for the answer to say so. A background session is refused here
/// when it would pass a cap ([`background_limit`]) or the shared rate limit.
pub(crate) async fn float_by_setting(state: &crate::server::AppState, cmd: &mut CommandPaneOpenData, asked: Option<bool>) -> Result<bool, String> {
    let Some(agent) = cmd.opener.clone() else { return Ok(false) };
    if cmd.background {
        // Told early here; the open itself takes its place under the caps (`reserve_background`).
        drop(reserve_background(state, &agent).await?);
        return crate::server::deeplink_guard::check_place_rate(&agent).map(|()| false);
    }
    let on = state.config_watcher.get_settings().extra.get(SETTING_FLOAT_BROWSERS).and_then(serde_json::Value::as_bool).unwrap_or(false);
    let split = cmd.split_direction.as_deref().is_some_and(|d| !d.is_empty());
    // The cheap checks first: the rate limit counts only an open that goes on to float.
    if asked.is_some() || split || names_placement(cmd) {
        return Ok(false);
    }
    let behind = !on && cmd.split_reference_block_id.as_deref().is_some_and(|own| own_tab_is_behind(&state.mstore, own));
    if !on && !behind {
        return Ok(false);
    }
    let open = live_floaters(state, &agent).await.len();
    if float_default(true, asked, split, open) && crate::server::deeplink_guard::check_place_rate(&agent).is_ok() {
        cmd.floating = Some(true);
        cmd.floater_max_share = browser_defaults(cmd);
        return Ok(behind);
    }
    Ok(false)
}

/// The `data` of a browser open's answer: the pane, what it browses as, and for a floating open where its window went.
pub(crate) fn open_answer(result: &crate::backend::rpc_types::PaneOpenResult, browsing_as: &str, floated_behind: bool) -> serde_json::Value {
    let mut data = serde_json::json!({ "pane": result.block_id, "browsing_as": browsing_as });
    if floated_behind {
        data["floated_because"] = serde_json::json!(FLOATED_BECAUSE_BEHIND);
    }
    if let Some(placed) = &result.placed {
        data["placed"] = serde_json::json!(placed);
    }
    if result.queued {
        data["queued"] = serde_json::json!(true);
    }
    if crate::server::pane_openers::is_background(&result.block_id) {
        data["background"] = serde_json::json!(true);
    }
    data
}

/// The event's `place` for `cmd`, with the id the window answers with. `cascade` is how many floating panes the
/// agent already has open; it steps a window only when the agent named no place.
pub(crate) fn place_for(cmd: &CommandPaneOpenData, request_id: String, cascade: usize, max_share: Option<f64>) -> FloaterPlace {
    FloaterPlace {
        request_id,
        width: cmd.width.clone(),
        height: cmd.height.clone(),
        spot: cmd.spot.clone(),
        x: cmd.x,
        y: cmd.y,
        max_share,
        // A place the agent named is where it goes: only a window with no say in its place steps over.
        cascade: if (cmd.spot.is_some() || cmd.x.is_some()) && !cmd.floater_default_place { 0 } else { cascade.min(MAX_FLOATERS) as u32 },
        activate: false,
        background: cmd.background,
    }
}

/// The floating panes `agent` has open now: the ones its record names whose block is still there.
pub(crate) async fn live_floaters(state: &crate::server::AppState, agent: &str) -> Vec<String> {
    let named = crate::server::pane_openers::floaters_of(agent);
    let s = state.srv_state.lock().await;
    named.into_iter().filter(|b| s.blocks.contains_key(b)).collect()
}

/// Floating panes each agent is having made: past the cap check, not yet on its record.
fn reserved() -> std::sync::MutexGuard<'static, HashMap<String, usize>> {
    static HELD: OnceLock<Mutex<HashMap<String, usize>>> = OnceLock::new();
    HELD.get_or_init(Default::default).lock().unwrap_or_else(|e| e.into_inner())
}

/// A place under the cap held for one floating pane, given up when dropped: once the pane is on the agent's record,
/// or when making it failed.
pub(crate) struct Slot {
    agent: String,
}

impl Drop for Slot {
    fn drop(&mut self) {
        let mut held = reserved();
        if let Some(count) = held.get_mut(&self.agent) {
            *count -= 1;
            if *count == 0 {
                held.remove(&self.agent);
            }
        }
    }
}

/// Take a place under [`MAX_FLOATERS`] for `agent`, or the refusal. Counted and taken in one step, so opens that run
/// together can't all find room for one. The number is how many floaters are ahead of this one, open or being made.
pub(crate) async fn reserve(state: &crate::server::AppState, agent: &str) -> Result<(usize, Slot), String> {
    let s = state.srv_state.lock().await;
    let mut held = reserved();
    let mut open = crate::server::pane_openers::floaters_of(agent);
    open.retain(|b| s.blocks.contains_key(b));
    let coming = held.get(agent).copied().unwrap_or(0);
    if open.len() + coming >= MAX_FLOATERS {
        if coming == 0 {
            return Err(limit_text(&open));
        }
        let open = open.len();
        return Err(format!("FLOATER_LIMIT: you have {open} floating panes open and {coming} more being opened: dock or close one first"));
    }
    *held.entry(agent.to_string()).or_default() += 1;
    Ok((open.len() + coming, Slot { agent: agent.to_string() }))
}

/// Whether this system keeps a window placed above every display off every screen (checked on Windows and macOS).
pub(crate) const BACKGROUND_PLATFORM: bool = cfg!(any(windows, target_os = "macos"));

/// The refusal for a background session on a system that cannot keep its window off every screen, or none. Windows and macOS keep a
/// window placed above every display there (checked live on each); an X11 window manager may move it onto a screen (one did),
/// so a session is refused there until the window can be kept hidden by other means (the person would see a window the agent said was hidden).
pub(crate) fn background_refusal(supported: bool) -> Option<String> {
    (!supported).then(|| "BACKGROUND_UNAVAILABLE: a background session needs a window kept above every display, which this system may not allow; it works on Windows and macOS only for now. Open the page as a floating pane (floating: true) and Browser close it when you are done".to_string())
}

/// The most background browser sessions one agent holds, and the most on the machine
/// (docs/specs/SPEC_BACKGROUND_BROWSER_SESSIONS_2026_11_28.md §3).
pub(crate) const MAX_BACKGROUND_PER_AGENT: usize = 2;
pub(crate) const MAX_BACKGROUND_PER_MACHINE: usize = 6;

/// The background sessions whose block is still there, of `agent` or (with none) of every agent.
pub(crate) async fn live_background(state: &crate::server::AppState, agent: Option<&str>) -> Vec<String> {
    let named = match agent {
        Some(a) => crate::server::pane_openers::background_of(a),
        None => crate::server::pane_openers::all_background(),
    };
    let s = state.srv_state.lock().await;
    named.into_iter().filter(|b| s.blocks.contains_key(b)).collect()
}

/// The places taken for background sessions still being made: a number of its own, and the agent.
fn being_made() -> std::sync::MutexGuard<'static, Vec<(u64, String)>> {
    static MAKING: OnceLock<Mutex<Vec<(u64, String)>>> = OnceLock::new();
    MAKING.get_or_init(Default::default).lock().unwrap_or_else(|e| e.into_inner())
}

/// A place under the caps for a session being made. Held until the session is recorded (`pane_openers`), which counts it
/// from then on; dropped before that (the open failed), the place is free again.
#[derive(Debug)]
pub(crate) struct BackgroundSlot(u64);

impl BackgroundSlot {
    /// Take a place for `agent`: the slot, and how many places were taken before it, by the same agent and by all.
    fn take(agent: &str) -> (Self, usize, usize) {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let id = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let mut making = being_made();
        let (mine, all) = (making.iter().filter(|(_, a)| a.eq_ignore_ascii_case(agent)).count(), making.len());
        making.push((id, agent.to_string()));
        (Self(id), mine, all)
    }
}

impl Drop for BackgroundSlot {
    fn drop(&mut self) {
        being_made().retain(|(id, _)| *id != self.0);
    }
}

/// Take a place for a background session `agent` is about to make, or refuse when it would pass a cap. The place is taken
/// before the sessions are counted, so of two opens at once the later one always sees the earlier.
pub(crate) async fn reserve_background(state: &crate::server::AppState, agent: &str) -> Result<BackgroundSlot, String> {
    let (slot, mine_making, all_making) = BackgroundSlot::take(agent);
    let (mine, all) = (live_background(state, Some(agent)).await, live_background(state, None).await.len());
    background_limit(&mine, mine_making, all + all_making).map_or(Ok(slot), Err)
}

/// The refusal for a background session that would pass a cap, or none. `mine` are the agent's live sessions, `making` how
/// many more it is opening now, `all` everybody's of both kinds.
pub(crate) fn background_limit(mine: &[String], making: usize, all: usize) -> Option<String> {
    if mine.len() + making >= MAX_BACKGROUND_PER_AGENT {
        let opening = if making > 0 { format!(" and are opening {making} more") } else { String::new() };
        return Some(format!(
            "BACKGROUND_LIMIT: you hold {} background browser sessions ({}){opening}: Browser close one first, or Browser show it",
            mine.len(),
            mine.join(", ")
        ));
    }
    (all >= MAX_BACKGROUND_PER_MACHINE).then(|| format!("BACKGROUND_LIMIT: {all} background browser sessions are open on this machine, the most there can be: try again when one closes"))
}

/// The refusal for an agent that has [`MAX_FLOATERS`] floating panes open.
pub(crate) fn limit_text(open: &[String]) -> String {
    format!(
        "FLOATER_LIMIT: you have {} floating panes open ({}): dock or close one first",
        open.len(),
        open.join(", ")
    )
}

/// What the window said.
pub(crate) type Answer = Result<Placed, String>;

fn waiters() -> &'static Mutex<HashMap<String, tokio::sync::oneshot::Sender<Answer>>> {
    static W: OnceLock<Mutex<HashMap<String, tokio::sync::oneshot::Sender<Answer>>>> = OnceLock::new();
    W.get_or_init(Default::default)
}

/// Wait for the answer to the `openfloatingpane` that carries `request_id`: register before publishing.
pub(crate) fn expect(request_id: &str) -> tokio::sync::oneshot::Receiver<Answer> {
    let (tx, rx) = tokio::sync::oneshot::channel();
    waiters().lock().unwrap_or_else(|e| e.into_inner()).insert(request_id.to_string(), tx);
    rx
}

/// Stop waiting for `request_id` (its answer did not come in time).
pub(crate) fn forget(request_id: &str) {
    waiters().lock().unwrap_or_else(|e| e.into_inner()).remove(request_id);
}

/// A window's answer (`pane.floatplaced`). Whether a caller was still waiting for it.
pub(crate) fn answered(request_id: &str, answer: Answer) -> bool {
    let tx = waiters().lock().unwrap_or_else(|e| e.into_inner()).remove(request_id);
    tx.is_some_and(|tx| tx.send(answer).is_ok())
}

#[cfg(test)]
#[path = "tests/floater_place_tests.rs"]
mod tests;
