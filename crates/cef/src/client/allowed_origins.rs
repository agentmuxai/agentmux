// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Keeping an agent's browser pane on the sites it was opened for
//! (SPEC_BROWSER_PANE_ALLOWED_ORIGINS_2026_10_09.md §6). srv sends each
//! limited pane's list with the owned-pane set (`AppState::allowed_origins`);
//! `on_before_browse` and `on_before_popup` run synchronously on the UI thread
//! and can't wait for the person, so a navigation or popup off the list is
//! cancelled here and reported to srv, which asks in the pane. On Allow srv
//! sends the longer list and loads the address again.

use cef::*;
use parking_lot::Mutex;

use super::AgentMuxHandler;

/// The sites each limited pane may go to, as srv last sent them with the
/// owned-pane set, and the panes with an off-list report on its way to srv:
/// one at a time per pane, so a page retrying in a loop can't start a thread
/// per try.
#[derive(Default)]
pub struct SiteLimits {
    pub lists: Mutex<std::collections::HashMap<String, Vec<String>>>,
    pub reports: Mutex<std::collections::HashSet<String>>,
    /// Panes whose list came with `browser_pane_create`, and when. srv's push
    /// can be taken before it records the pane; such a push mustn't wipe the
    /// early copy, so it is kept until a push covers the pane, or for
    /// `EARLY_LIST_GRACE`.
    pub early: Mutex<std::collections::HashMap<String, std::time::Instant>>,
    /// The address the host last stopped in each pane or popup window, so the
    /// ERR_ABORTED that follows can be told from any other abort
    /// (`show_stopped_page`).
    pub stopped: Mutex<std::collections::HashMap<String, String>>,
    /// When srv last answered a report for each pane with "load it after
    /// all": the loop guard (`note_settled`).
    pub settled: Mutex<std::collections::HashMap<String, Vec<std::time::Instant>>>,
    /// Panes whose reports are muted until the instant: the loop guard tripped.
    pub muted: Mutex<std::collections::HashMap<String, std::time::Instant>>,
    /// The panes srv's last push confirmed are not limited, to tell a pane newly
    /// confirmed from one a push repeats.
    pub confirmed: Mutex<std::collections::HashSet<String>>,
    /// The sites of frames that srv was asked about for each pane (or is
    /// being), so a snapshot that sees the same blocked frame again doesn't
    /// ask again, whatever the person answered (`report_frame_sites`).
    pub frame_asked: Mutex<std::collections::HashMap<String, std::collections::HashSet<String>>>,
}

const EARLY_LIST_GRACE: std::time::Duration = std::time::Duration::from_secs(30);

/// Panes and popup windows `SiteLimits::stopped` remembers at once; past it the
/// notes start over (a stopped page is then not shown for the ones forgotten).
const MAX_STOPPED: usize = 64;

impl SiteLimits {
    /// `pane`'s list, if it has one. An early copy srv never confirmed ends
    /// after `EARLY_LIST_GRACE` here, without waiting for srv's next push: a
    /// pane taken over (or never created) must not stay limited until then.
    pub fn list(&self, pane: &str) -> Option<Vec<String>> {
        // `lists` before `early`, the order `replace_lists` takes them in:
        // the two run on different threads.
        let mut lists = self.lists.lock();
        let mut early = self.early.lock();
        if early.get(pane).is_some_and(|at| at.elapsed() >= EARLY_LIST_GRACE) {
            early.remove(pane);
            lists.remove(pane);
            return None;
        }
        lists.get(pane).cloned()
    }
}

/// Replace the lists with srv's (`allowed`), keeping each early copy srv's
/// push doesn't cover yet.
#[cfg(test)]
pub(crate) fn replace_lists(limits: &SiteLimits, allowed: std::collections::HashMap<String, Vec<String>>) {
    replace_lists_confirmed(limits, allowed, &[]);
}

/// `replace_lists`, with the panes srv has confirmed are not limited: their
/// early copy (a list the block still carried, from before srv lost its own
/// record, say at a restart) goes at once instead of lasting out
/// `EARLY_LIST_GRACE`, which stopped every navigation of such a pane again and
/// again (srv answering each report with "load it").
pub(crate) fn replace_lists_confirmed(limits: &SiteLimits, allowed: std::collections::HashMap<String, Vec<String>>, unlimited: &[String]) {
    // `lists` before `early`, as everywhere both are held.
    let mut lists = limits.lists.lock();
    let mut early = limits.early.lock();
    let mut next = allowed;
    // The loop guard belongs to one stale state: when srv's answer for a pane
    // changes (a list that differs from the host's, or the pane newly confirmed
    // unlimited), what the guard counted no longer applies and the person must be
    // asked again. A push that repeats what the host holds changes nothing: srv
    // pushes before every answer, and that must not reset the count.
    {
        let mut settled = limits.settled.lock();
        let mut muted = limits.muted.lock();
        let mut confirmed = limits.confirmed.lock();
        let changed = next
            .iter()
            .filter(|(pane, list)| lists.get(*pane) != Some(*list))
            .map(|(pane, _)| pane)
            .chain(unlimited.iter().filter(|pane| !confirmed.contains(*pane)));
        for pane in changed {
            settled.remove(pane);
            muted.remove(pane);
        }
        *confirmed = unlimited.iter().cloned().collect();
        let now = std::time::Instant::now();
        muted.retain(|_, until| *until > now);
    }
    early.retain(|pane, at| {
        if next.contains_key(pane) || at.elapsed() >= EARLY_LIST_GRACE || unlimited.contains(pane) {
            return false;
        }
        if let Some(list) = lists.get(pane) {
            next.insert(pane.clone(), list.clone());
        }
        true
    });
    // A pane srv no longer limits has no frames left to ask about.
    limits.frame_asked.lock().retain(|pane, _| next.contains_key(pane));
    *lists = next;
}

/// A pane's site list as its block carries it (`browser:allowed_origins`,
/// which only srv writes), passed with `browser_pane_create` so the host has
/// it before the pane's first load: srv's own push can come after it. Only
/// fills a gap: a list srv already sent wins, and its next push replaces this.
pub(crate) fn limit_before_create(limits: &SiteLimits, pane: &str, list: Option<&serde_json::Value>) {
    let Some(entries) = list.and_then(|v| v.as_array()) else { return };
    let entries: Vec<String> = entries.iter().filter_map(|v| v.as_str().map(str::to_string)).collect();
    if let Ok(list) = agentmux_common::allowed_origins::parse_list(&entries) {
        let mut lists = limits.lists.lock();
        if !list.is_empty() && !lists.contains_key(pane) {
            lists.insert(pane.to_string(), list);
            limits.early.lock().insert(pane.to_string(), std::time::Instant::now());
        }
    }
}

/// The pane `browser` belongs to, and the id srv knows it by: a pane is both;
/// a popup window belongs to its opener and is known by its label.
pub(crate) fn pane_and_target(state: &std::sync::Arc<crate::state::AppState>, browser: &Browser) -> Option<(String, String)> {
    if let Some(block) = crate::browser_pane::callbacks::resolve_pane_block_id(state, browser) {
        return Some((block.clone(), block));
    }
    if state.popup_openers.lock().is_empty() {
        return None;
    }
    let label = state
        .list_browsers()
        .into_iter()
        .find(|(_, b)| {
            let b = b.clone();
            let mut other: cef::Browser = browser.clone();
            b.is_same(Some(&mut other)) != 0
        })
        .map(|(label, _)| label)?;
    let opener = state.popup_openers.lock().get(&label).cloned()?;
    Some((opener, label))
}

impl AgentMuxHandler {
    /// The pane whose site list governs `browser`, and the id srv loads in on
    /// Allow: a pane is both; a popup window is governed by its opener and
    /// loaded by its label.
    pub(super) fn limited_pane_of(&self, browser: &Browser) -> Option<(String, String)> {
        pane_and_target(&self.state, browser)
    }

    /// Is `url` off the site list srv sent for `pane`? False when the pane
    /// has no list.
    fn off_list(&self, pane: &str, url: &str) -> bool {
        self.state
            .site_limits
            .list(pane)
            .is_some_and(|list| !agentmux_common::allowed_origins::allows(&list, url))
    }

    /// `on_before_browse`, main frame: true (cancel) when `browser` is a
    /// limited pane, or a popup window of one, and `url` is off its list.
    pub(super) fn stop_off_list_navigation(&self, browser: &Browser, url: &str) -> bool {
        if self.state.site_limits.lists.lock().is_empty() || is_our_page(url) {
            return false;
        }
        let Some((pane, target)) = self.limited_pane_of(browser) else { return false };
        if !self.off_list(&pane, url) {
            return false;
        }
        tracing::info!(pane = %pane, target = %target, url = %url, "browser pane: stopped a navigation off its allowed sites");
        {
            let mut stopped = self.state.site_limits.stopped.lock();
            if stopped.len() >= MAX_STOPPED {
                stopped.clear();
            }
            stopped.insert(target.clone(), url.to_string());
        }
        report_off_list(&self.state, &pane, &target, url, "navigate", None);
        // A navigation that was cancelled never reaches a load end: it is not a page on its way, and a `wait`
        // must not take the page left in place for one (its timing entry would stand until it went stale).
        crate::browser_pane::open_timing::forget(&target);
        true
    }

    /// The abort of a navigation `stop_off_list_navigation` cancelled just
    /// reached `on_load_error`. When the frame has no document to leave in
    /// place (the first load of a popup pane, or of a pane, was the one
    /// stopped), put the stopped page there, so a pane whose sign-in went off
    /// its list never stays grey (#18229). The banner still asks the person.
    pub(super) fn on_aborted(&self, browser: Option<&Browser>, frame: Option<&mut Frame>, is_main_frame: bool, failed_url: &str) {
        if let (true, true, Some(browser), Some(frame)) = (self.is_browser_pane, is_main_frame, browser, frame) {
            self.show_stopped_page(browser, frame, failed_url);
        }
    }

    /// A popup asked for by one of our own pages (the stopped page's link) goes
    /// to the system browser, whatever the pane's list says.
    pub(super) fn popup_from_our_page(&self, browser: &Browser, url: &str) -> bool {
        let ours = super::navigation::on_marked_page(browser);
        if ours {
            super::lifecycle::open_popup_in_system_browser(url);
        }
        ours
    }

    fn show_stopped_page(&self, browser: &Browser, frame: &mut Frame, failed_url: &str) {
        let Some((pane, target)) = self.limited_pane_of(browser) else { return };
        if self.state.site_limits.stopped.lock().remove(&target).as_deref() != Some(failed_url) {
            return;
        }
        let current = crate::browser_pane::callbacks::main_frame_url(browser);
        if !super::stopped_page::has_no_document(&current, failed_url) {
            return;
        }
        let sites = self.state.site_limits.list(&pane).unwrap_or_default();
        let html = super::stopped_page::render_stopped_html(failed_url, &sites);
        tracing::info!(pane = %pane, url = %failed_url, "browser pane: nothing to show where a navigation was stopped, showing the stopped page");
        super::navigation::load_html_page(frame, &html, failed_url);
    }

    /// Whether a popup stops here: it came from one of our own pages, or off its opener's site list.
    pub(super) fn popup_stopped_here(
        &self,
        browser: Option<&Browser>,
        opener: Option<&str>,
        url: &str,
        asked: super::popup_route::Asked,
        user_gesture: bool,
        opener_url: &str,
        native_replay: bool,
    ) -> bool {
        browser.is_some_and(|b| self.popup_from_our_page(b, url))
            || opener.is_some_and(|o| self.stop_off_list_popup(o, browser, url, asked, user_gesture, opener_url, native_replay))
    }

    /// `on_before_popup`: true (cancel) when `opener` is limited and `url` is
    /// off its list. The site joins the list at srv, and the popup is opened
    /// again from the report thread (`replay_stopped_popup`), so no one has
    /// to click its link a second time.
    pub(super) fn stop_off_list_popup(
        &self,
        opener: &str,
        browser: Option<&Browser>,
        url: &str,
        asked: super::popup_route::Asked,
        user_gesture: bool,
        opener_url: &str,
        native_replay: bool,
    ) -> bool {
        if !self.off_list(opener, url) {
            return false;
        }
        let replay = PopupReplay {
            browser: browser.cloned(),
            opener_url: opener_url.to_string(),
            user_gesture,
            asked: replay_asked(asked),
            native: native_replay,
        };
        report_off_list(&self.state, opener, opener, url, "popup", Some(replay));
        true
    }
}

/// Is `url` one of the pages the host loads itself (the load-error page, the
/// stopped page)? A `data:` address carrying the failed-address marker; it has
/// no web origin, so the list would stop it, and the pane would never show why.
/// A page can't navigate its own top frame to a `data:` address, so only the
/// host puts one there.
fn is_our_page(url: &str) -> bool {
    super::navigation::error_page_failed_url(url).is_some()
}

/// How many times srv may answer a pane's reports with "load it" inside
/// `SETTLED_WINDOW` before the host stops reporting it.
const MAX_SETTLED: usize = 3;
const SETTLED_WINDOW: std::time::Duration = std::time::Duration::from_secs(10);
/// How long a pane's reports stay muted once the guard trips.
const MUTE_FOR: std::time::Duration = std::time::Duration::from_secs(60);

/// Note that srv just answered a report for `pane` with "load it after all".
/// True when that is the `MAX_SETTLED`th inside `SETTLED_WINDOW`: srv loads the
/// address, the list stops it, and the two go round (a stale list on one side).
/// The list is never dropped here: only srv says a pane isn't limited.
fn note_settled(limits: &SiteLimits, pane: &str, now: std::time::Instant) -> bool {
    let mut settled = limits.settled.lock();
    let times = settled.entry(pane.to_string()).or_default();
    times.retain(|t| now.saturating_duration_since(*t) < SETTLED_WINDOW);
    times.push(now);
    let looping = times.len() >= MAX_SETTLED;
    if looping {
        settled.remove(pane);
        limits.muted.lock().insert(pane.to_string(), now + MUTE_FOR);
    }
    looping
}

/// Is `pane`'s reporting muted at `now`? An expired mute is forgotten.
fn is_muted(limits: &SiteLimits, pane: &str, now: std::time::Instant) -> bool {
    let mut muted = limits.muted.lock();
    match muted.get(pane) {
        Some(until) if *until > now => true,
        Some(_) => {
            muted.remove(pane);
            false
        }
        None => false,
    }
}

/// What the host does once srv has answered a report, or failed to.
#[derive(Debug, PartialEq, Eq)]
enum AfterReport {
    /// srv is asking the person: further attempts wait for its push.
    Asking,
    /// srv loaded it again, or the pane already says why it stopped.
    Settled,
    /// Nothing in the pane says why: the host shows its own notice, so a
    /// stopped navigation never ends in a blank pane with no word
    /// (REPORT_BROWSER_PANE_BLANK_AFTER_BLOCKED_SIGN_IN_REDIRECT_RCA_2026_10_16.md §6.2).
    Notice,
}

/// Did srv answer with "load it after all"? The only answer the loop guard counts:
/// a question, a busy pane or a notice is srv speaking in the pane, not a replay.
fn was_replayed(answer: &Result<serde_json::Value, String>) -> bool {
    answer.as_ref().is_ok_and(|d| d.get("settled").and_then(|v| v.as_str()) == Some("replayed"))
}

fn after_report(answer: &Result<serde_json::Value, String>) -> AfterReport {
    let Ok(data) = answer else { return AfterReport::Notice };
    if data.get("asked").and_then(|v| v.as_bool()) == Some(true) {
        return AfterReport::Asking;
    }
    match data.get("settled").and_then(|v| v.as_str()) {
        Some("replayed" | "asking" | "busy" | "notice") => AfterReport::Settled,
        _ => AfterReport::Notice,
    }
}

/// The pane's own notice that a navigation was stopped, for when srv
/// couldn't show one: a line in the pane's banner area, from the host alone.
fn local_notice(state: &crate::state::AppState, pane: &str, url: &str, why: &str) {
    let sites = state.site_limits.lists.lock().get(pane).cloned().unwrap_or_default();
    let payload = serde_json::json!({ "block_id": pane, "url": url, "sites": sites, "why": why });
    if !crate::events::emit_browser_pane_event(state, pane, "browser-pane-notice", &payload) {
        tracing::warn!(pane = %pane, "couldn't show the pane why a navigation stopped");
    }
}

/// Re-ask a page to open a popup window it already asked for, posted when srv has put its site
/// on the pane's list after the host stopped the first ask. The popup features are what make the
/// replay arrive as a popup again (`Asked::Popup`): a sign-in provider's popup then routes to its
/// native window with its opener even without a gesture, exactly as a script's own OAuth popup
/// does today. Only used for those asks (`popup_replay_native`); every other ask replays at srv.
/// The task notes its own `(browser, url)` just before the `window.open` runs
/// (`note_pending_replay`), so the router can tell this replay from a page's own call.
wrap_task! {
    struct DeferredOpenPopupTask {
        browser: Browser,
        url: String,
    }

    impl Task {
        fn execute(&self) {
            let browser = self.browser.clone();
            if let Some(frame) = browser.main_frame() {
                note_pending_replay(browser.identifier(), &self.url);
                let code = format!("window.open({}, \"_blank\", \"popup\");", serde_json::to_string(&self.url).unwrap_or_else(|_| "\"\"".to_string()));
                frame.execute_java_script(Some(&CefString::from(code.as_str())), Some(&CefString::from("")), 0);
            }
        }
    }
}

/// The host's replays in flight, by the opener browser that runs them and what they open: the
/// mark that a `window.open` arriving right now is ours, not the page's. Noted just before the
/// replay's JavaScript runs, taken once by the `on_before_popup` it causes, and forgotten after
/// `REPLAY_MARKS_FOR` (a replay whose `window.open` never arrives leaves nothing behind).
static PENDING_REPLAYS: std::sync::LazyLock<Mutex<std::collections::HashMap<(i32, String), std::time::Instant>>> = std::sync::LazyLock::new(|| Mutex::new(std::collections::HashMap::new()));
const REPLAY_MARKS_FOR: std::time::Duration = std::time::Duration::from_secs(10);

fn note_pending_replay(browser_id: i32, url: &str) {
    let now = std::time::Instant::now();
    let mut marks = PENDING_REPLAYS.lock();
    marks.retain(|_, noted| now.saturating_duration_since(*noted) < REPLAY_MARKS_FOR);
    marks.insert((browser_id, url.to_string()), now);
}

/// Whether the popup `browser_id` is opening right now is a replay of ours, consuming the mark:
/// a second `on_before_popup` for the same address is the page's own call and is unmarked.
pub(super) fn take_pending_replay(browser_id: i32, url: &str) -> bool {
    let now = std::time::Instant::now();
    let mut marks = PENDING_REPLAYS.lock();
    marks.retain(|_, noted| now.saturating_duration_since(*noted) < REPLAY_MARKS_FOR);
    marks.remove(&(browser_id, url.to_string())).is_some()
}

/// How the page asked for a stopped popup, carried to its replay at srv.
fn replay_asked(asked: super::popup_route::Asked) -> &'static str {
    match asked {
        super::popup_route::Asked::Popup => "popup",
        super::popup_route::Asked::Window => "window",
        _ => "tab",
    }
}

/// Whether a stopped popup replays with the page's own `window.open` instead of as a pane at
/// srv: a sign-in provider's popup, or a click's tab ask on a provider's host. Both are the asks
/// a gesture-less replay still routes to a native window (with the popup features above they
/// arrive as `Asked::Popup`, and `route` sends a sign-in popup there whatever the gesture, or a
/// marked replay on a provider host), which keeps the opener a sign-in step reports back to: a
/// pane has no opener, and the step never finishes. The tab arm keeps the router's click-only
/// rule (`user_gesture`): a page's own gesture-less call to a provider host stops here too, and
/// must not gain its native window through the replay. The replay is marked when it runs
/// (`note_pending_replay`), so the router's provider-host arm sees only the host's own replay.
/// Every other ask replayed as JavaScript would arrive gesture-less and land in the system
/// browser or the opener's own frame, so it goes to srv with its first gesture.
pub(super) fn popup_replay_native(asked: super::popup_route::Asked, sign_in: bool, idp_host: bool, user_gesture: bool) -> bool {
    (asked == super::popup_route::Asked::Popup && sign_in) || (asked == super::popup_route::Asked::Tab && idp_host && user_gesture)
}

/// The `asked` srv's popup admission reads for a replayed popup: a window ask opens beside the
/// opener, anything else as a tab of it. A replay goes through srv with the gesture the popup
/// first had, because no gesture-less replay can be routed back to a native window: a script's
/// `window.open` arrives as a tab with no activation, which every route refuses or loads in the
/// opener's own frame.
fn replay_srv_asked(asked: &str) -> &'static str {
    if asked == "window" { "window" } else { "tab" }
}

/// What a stopped popup needs to be opened again once srv answers "load it
/// after all": how the page asked for it, the opener's address, and whether
/// the ask carried a user gesture.
struct PopupReplay {
    /// The opener's browser, for a sign-in popup's `window.open` replay.
    browser: Option<Browser>,
    opener_url: String,
    user_gesture: bool,
    asked: &'static str,
    /// Replay with `window.open` (see `popup_replay_native`); otherwise as a pane at srv.
    native: bool,
}

/// Tell srv that `target` (a pane, or a popup window by its label) tried to
/// go to `url`, off the site list of `pane`, and was stopped; srv asks the
/// person (SPEC_BROWSER_PANE_ALLOWED_ORIGINS_2026_10_09.md §4). On its own
/// thread, since the caller is a CEF callback on the UI thread, and one at a
/// time per pane: srv asks one question at a time anyway. When srv can't be
/// told, or doesn't settle it, the pane shows the host's own notice.
fn report_off_list(state: &std::sync::Arc<crate::state::AppState>, pane: &str, target: &str, url: &str, kind: &str, replay: Option<PopupReplay>) {
    // The guard tripped: the navigation stays stopped (the pane shows why) and
    // srv is not asked again for a minute.
    if is_muted(&state.site_limits, pane, std::time::Instant::now()) {
        return;
    }
    if !state.site_limits.reports.lock().insert(pane.to_string()) {
        return;
    }
    let web_endpoint = state.backend_endpoints.lock().web_endpoint.clone();
    let auth_key = state.auth_key.lock().clone();
    let ipc_token = state.ipc_token.clone();
    let body = serde_json::json!({ "pane": pane, "target": target, "url": url, "kind": kind });
    let state = state.clone();
    let pane = pane.to_string();
    let spawned = std::thread::Builder::new().name("browser-off-list".into()).spawn({
        let (pane, url) = (pane.clone(), url.to_string());
        let state = state.clone();
        let replay = replay;
        move || {
            // While srv asks, the marker stays: the page's further attempts
            // are cancelled without another report, until a push from srv
            // shows the question is over (browser_api::routes::owned_panes).
            let answer = crate::client::backend_browser_navigation(&web_endpoint, &auth_key, &ipc_token, &body);
            match after_report(&answer) {
                AfterReport::Asking => return,
                AfterReport::Settled if was_replayed(&answer) && note_settled(&state.site_limits, &pane, std::time::Instant::now()) => {
                    // srv keeps saying "load it" and the list keeps stopping it: stop
                    // asking for a while, and show why.
                    tracing::warn!(pane = %pane, url = %url, "srv keeps loading an address the host's list keeps stopping; no longer reporting it");
                    local_notice(&state, &pane, &url, "AgentMux stopped this address again and again, so it paused for a minute. Try it again then, or open it in the system browser.");
                }
                AfterReport::Settled => {
                    // srv put the site on the list: a stopped popup now opens, instead of
                    // waiting for someone to click its link again.
                    if was_replayed(&answer) {
                        if let Some(replay) = &replay {
                            replay_stopped_popup(&state, &pane, &url, replay);
                        }
                    }
                }
                AfterReport::Notice => {
                    match &answer {
                        Err(e) => tracing::warn!(pane = %pane, error = %e, "couldn't tell srv about a navigation off the allowed sites"),
                        Ok(data) => tracing::info!(pane = %pane, answer = %data, "srv didn't settle a stopped navigation"),
                    }
                    local_notice(&state, &pane, &url, "AgentMux couldn't ask you about it.");
                }
            }
            state.site_limits.reports.lock().remove(&pane);
        }
    });
    if let Err(e) = spawned {
        tracing::warn!(error = %e, "couldn't start the browser-off-list thread");
        state.site_limits.reports.lock().remove(&pane);
        local_notice(&state, &pane, url, "AgentMux couldn't ask you about it.");
    }
}

/// Open a popup srv just allowed, as the page's own ask is answered now the
/// site is on the pane's list. A sign-in provider's popup (or its tab on a
/// provider's host) re-runs the page's `window.open`, marked as ours (with
/// popup features, so it arrives as a popup again and keeps its native window
/// and opener); every other ask goes through srv's
/// popup admission with the gesture it first had, so it opens as a pane (a
/// tab of the opener's pane, beside it for a window ask) owned by the
/// opener's agent, like one that was never stopped. Runs on the report
/// thread, which may ask srv and post to the UI thread.
fn replay_stopped_popup(state: &std::sync::Arc<crate::state::AppState>, opener: &str, url: &str, replay: &PopupReplay) {
    if replay.native {
        if let Some(browser) = &replay.browser {
            let mut task = DeferredOpenPopupTask::new(browser.clone(), url.to_string());
            cef::post_task(cef::ThreadId::UI, Some(&mut task));
            tracing::info!(opener = %opener, url = %url, "browser-pane sign-in popup re-opened with window.open after its site was allowed");
            return;
        }
    }
    let web_endpoint = state.backend_endpoints.lock().web_endpoint.clone();
    let auth_key = state.auth_key.lock().clone();
    let ipc_token = state.ipc_token.clone();
    let body = serde_json::json!({
        "opener": opener,
        "opener_url": replay.opener_url,
        "url": url,
        "user_gesture": replay.user_gesture,
        "asked": replay_srv_asked(replay.asked),
    });
    match crate::client::backend_browser_popup(&web_endpoint, &auth_key, &ipc_token, &body) {
        Ok(data) if data.get("admitted").and_then(|v| v.as_bool()) == Some(true) => {
            tracing::info!(opener = %opener, url = %url, "browser-pane stopped popup opened as a pane after its site was allowed");
        }
        Ok(data) => {
            tracing::info!(opener = %opener, url = %url, reason = %data.get("reason").and_then(|v| v.as_str()).unwrap_or(""), "browser-pane stopped popup not opened as a pane");
            super::lifecycle::open_popup_in_system_browser(url);
        }
        Err(e) => {
            tracing::warn!(opener = %opener, url = %url, error = %e, "couldn't ask srv about a stopped browser-pane popup");
            super::lifecycle::open_popup_in_system_browser(url);
        }
    }
}

/// The first of `sites` srv hasn't been asked about for this pane, marked as
/// asked. One per call: srv asks one question at a time per pane, and the
/// rest are left for the next snapshot.
fn next_unasked_site(limits: &SiteLimits, pane: &str, sites: &[String]) -> Option<String> {
    let mut asked = limits.frame_asked.lock();
    let seen = asked.entry(pane.to_string()).or_default();
    let site = sites.iter().find(|s| !seen.contains(*s))?.clone();
    seen.insert(site.clone());
    Some(site)
}

/// A snapshot found frames from sites off `pane`'s list (spec §5.3): ask the
/// person, in the pane's banner, whether to allow the first one not asked
/// about yet. The frame's lines have no references until they answer Allow,
/// and the agent takes a new snapshot then. On its own thread, since the
/// caller is async and the post blocks. A question srv couldn't take (the
/// pane is already asking something, or srv wasn't reachable) is forgotten,
/// so a later snapshot asks again.
pub(crate) fn report_frame_sites(state: &std::sync::Arc<crate::state::AppState>, pane: &str, sites: &[String]) {
    let Some(site) = next_unasked_site(&state.site_limits, pane, sites) else { return };
    let web_endpoint = state.backend_endpoints.lock().web_endpoint.clone();
    let auth_key = state.auth_key.lock().clone();
    let ipc_token = state.ipc_token.clone();
    let body = serde_json::json!({ "pane": pane, "target": pane, "url": site, "kind": "frame" });
    let (state, pane) = (state.clone(), pane.to_string());
    let spawned = std::thread::Builder::new().name("browser-frame-site".into()).spawn({
        let (state, pane, site) = (state.clone(), pane.clone(), site.clone());
        move || {
            let answer = crate::client::backend_browser_navigation(&web_endpoint, &auth_key, &ipc_token, &body);
            if frame_question_lost(&answer) {
                tracing::info!(pane = %pane, site = %site, answer = ?answer, "srv didn't take the question about a frame's site; asking again at the next snapshot");
                forget_frame_site(&state.site_limits, &pane, &site);
            }
        }
    });
    if let Err(e) = spawned {
        tracing::warn!(error = %e, "couldn't start the browser-frame-site thread");
        forget_frame_site(&state.site_limits, &pane, &site);
    }
}

fn forget_frame_site(limits: &SiteLimits, pane: &str, site: &str) {
    if let Some(seen) = limits.frame_asked.lock().get_mut(pane) {
        seen.remove(site);
    }
}

/// Did the question about a frame's site not reach the person? srv asked
/// (`asking`) or found the site allowed already (`replayed`), or it isn't a
/// web site (`notice`): those are settled. Busy, nothing shown, or no answer:
/// not.
fn frame_question_lost(answer: &Result<serde_json::Value, String>) -> bool {
    match answer {
        Ok(d) => !matches!(d.get("settled").and_then(|v| v.as_str()), Some("asking" | "replayed" | "notice")),
        Err(_) => true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stopped_popup_is_replayed_through_srv_with_its_first_gesture() {
        use super::super::popup_route::Asked;
        assert_eq!(replay_asked(Asked::Popup), "popup");
        assert_eq!(replay_asked(Asked::Window), "window");
        assert_eq!(replay_asked(Asked::Tab), "tab");
        assert_eq!(replay_asked(Asked::Other), "tab", "anything else replays as a tab, as srv reads it");
        assert_eq!(replay_srv_asked("window"), "window", "a window ask opens beside the opener");
        assert_eq!(replay_srv_asked("popup"), "tab", "a popup ask opens as its tab");
        assert_eq!(replay_srv_asked("tab"), "tab");
        // The crux srv decides on: the replay carries the gesture the popup first had, and an
        // agent-owned opener's cross-site popup is then admitted. Without the gesture it would
        // be refused everywhere, which is why no gesture-less replay is attempted.
        let url = "https://verify.example.net/check";
        let opener_url = "https://support.example.com/case";
        assert!(agentmux_common::popup_rules::decide(url, opener_url, true, true, 0).is_ok(), "with its gesture, srv admits it as a pane");
        assert!(agentmux_common::popup_rules::decide(url, opener_url, false, true, 0).is_err(), "gesture-less, every route refuses it");
        // Only a sign-in provider's popup, or a tab on a provider's host, replays as JavaScript,
        // where the router sends it to a native window with no gesture at all (the replay's own
        // mark is what lets a tab keep its opener); a window ask is a pane beside the opener either way.
        assert!(popup_replay_native(Asked::Popup, true, true, false), "a sign-in popup keeps its native window and opener");
        assert!(!popup_replay_native(Asked::Popup, false, true, true), "an ordinary popup goes to srv as a pane, provider host or not");
        assert!(popup_replay_native(Asked::Tab, false, true, true), "a stopped click-tab on a provider's host replays to its native window");
        assert!(!popup_replay_native(Asked::Tab, false, true, false), "a script's gesture-less tab on a provider's host gains no window through the replay");
        assert!(!popup_replay_native(Asked::Tab, true, false, true), "a tab off a provider's host is a pane, sign-in shape or not");
        assert!(!popup_replay_native(Asked::Window, true, true, true), "a sign-in window is a pane beside the opener");
    }
    #[test]
    fn a_replay_mark_is_taken_once_by_the_browser_and_address_it_was_noted_for() {
        note_pending_replay(4242, "https://accounts.google.com/ServiceLogin?service=youtube");
        assert!(!take_pending_replay(4242, "https://accounts.google.com/other"), "another address is not the replay");
        assert!(!take_pending_replay(9999, "https://accounts.google.com/ServiceLogin?service=youtube"), "another browser is not the replay");
        assert!(take_pending_replay(4242, "https://accounts.google.com/ServiceLogin?service=youtube"), "the replay's own ask takes the mark");
        assert!(!take_pending_replay(4242, "https://accounts.google.com/ServiceLogin?service=youtube"), "a second ask for the same address is the page's own");
    }

    #[test]
    fn a_frames_site_is_asked_about_once_per_pane_and_one_at_a_time() {
        let limits = SiteLimits::default();
        let sites = vec!["https://a.example".to_string(), "https://b.example".to_string()];
        assert_eq!(next_unasked_site(&limits, "p1", &sites).as_deref(), Some("https://a.example"));
        assert_eq!(next_unasked_site(&limits, "p1", &sites).as_deref(), Some("https://b.example"), "the next one, on the next snapshot");
        assert_eq!(next_unasked_site(&limits, "p1", &sites), None, "all asked");
        assert_eq!(next_unasked_site(&limits, "p2", &sites).as_deref(), Some("https://a.example"), "another pane asks for itself");
        forget_frame_site(&limits, "p1", "https://a.example");
        assert_eq!(next_unasked_site(&limits, "p1", &sites).as_deref(), Some("https://a.example"), "a lost question is asked again");
    }

    #[test]
    fn a_question_srv_didnt_take_is_forgotten_and_a_settled_one_is_not() {
        let said = |s: &str| Ok(serde_json::json!({ "asked": s == "asking", "settled": s }));
        assert!(!frame_question_lost(&said("asking")));
        assert!(!frame_question_lost(&said("replayed")));
        assert!(!frame_question_lost(&said("notice")));
        assert!(frame_question_lost(&said("busy")));
        assert!(frame_question_lost(&said("unshown")));
        assert!(frame_question_lost(&Err("refused".to_string())));
    }

    #[test]
    fn frame_sites_of_a_pane_srv_stopped_limiting_are_dropped() {
        let limits = SiteLimits::default();
        let list = |s: &str| std::collections::HashMap::from([("p1".to_string(), vec![s.to_string()])]);
        replace_lists(&limits, list("https://a.example"));
        assert!(next_unasked_site(&limits, "p1", &["https://x.example".to_string()]).is_some());
        replace_lists(&limits, list("https://a.example"));
        assert!(limits.frame_asked.lock().contains_key("p1"), "a push that repeats the list keeps what was asked");
        replace_lists(&limits, std::collections::HashMap::new());
        assert!(limits.frame_asked.lock().is_empty());
    }

    #[test]
    fn the_hosts_own_pages_are_not_stopped_by_the_list_but_other_data_urls_are() {
        let ours = format!("data:text/html;base64,AAAA{}", super::super::navigation::failed_url_fragment("https://admin.microsoft.com/"));
        assert!(is_our_page(&ours));
        assert!(!is_our_page("data:text/html;base64,AAAA"));
        assert!(!is_our_page("https://admin.microsoft.com/"));
        // The list itself still refuses any data: address, ours included.
        assert!(!agentmux_common::allowed_origins::allows(&["https://mail.example.com".to_string()], &ours));
    }

    #[test]
    fn the_list_given_at_creation_fills_a_gap_and_never_replaces_srvs() {
        let limits = SiteLimits::default();
        limit_before_create(&limits, "p1", Some(&serde_json::json!(["example.com"])));
        assert_eq!(limits.lists.lock().get("p1").unwrap(), &vec!["https://example.com".to_string()]);
        // srv's list (here, after an Allow) is never replaced by it.
        limits.lists.lock().insert("p2".into(), vec!["https://a.example".into(), "https://b.example".into()]);
        limit_before_create(&limits, "p2", Some(&serde_json::json!(["a.example"])));
        assert_eq!(limits.lists.lock().get("p2").unwrap().len(), 2);
        // Nothing given, empty, or not a valid list: no entry.
        for v in [None, Some(serde_json::json!([])), Some(serde_json::json!(["ftp://x"])), Some(serde_json::json!("x"))] {
            limit_before_create(&limits, "p3", v.as_ref());
        }
        assert!(!limits.lists.lock().contains_key("p3"));
    }

    #[test]
    fn a_push_that_doesnt_cover_a_new_pane_keeps_its_early_list() {
        let limits = SiteLimits::default();
        limit_before_create(&limits, "new", Some(&serde_json::json!(["example.com"])));
        // srv's push, taken before it recorded the pane.
        replace_lists(&limits, std::collections::HashMap::from([("other".to_string(), vec!["https://o.example".to_string()])]));
        assert_eq!(limits.lists.lock().get("new").unwrap(), &vec!["https://example.com".to_string()]);
        // srv's next push covers it: srv's list wins, and the early copy is done.
        replace_lists(&limits, std::collections::HashMap::from([("new".to_string(), vec!["https://example.com".to_string(), "https://b.example".to_string()])]));
        assert_eq!(limits.lists.lock().get("new").unwrap().len(), 2);
        assert!(limits.early.lock().is_empty());
        // And a push without it after that drops it: the limit ended.
        replace_lists(&limits, std::collections::HashMap::new());
        assert!(!limits.lists.lock().contains_key("new"));
    }

    #[test]
    fn a_pane_srv_confirms_is_not_limited_loses_its_early_copy_at_once() {
        let limits = SiteLimits::default();
        limit_before_create(&limits, "stale", Some(&serde_json::json!(["example.com"])));
        limit_before_create(&limits, "fresh", Some(&serde_json::json!(["example.com"])));
        // srv's push doesn't cover either: both early copies stay (a new pane's list
        // may still be on its way), except the one srv has confirmed is not limited.
        replace_lists_confirmed(&limits, Default::default(), &["stale".to_string()]);
        assert!(limits.list("stale").is_none());
        assert!(limits.list("fresh").is_some());
        // A list srv itself sent is never dropped by the confirmation of another pane.
        replace_lists_confirmed(
            &limits,
            std::collections::HashMap::from([("owned".to_string(), vec!["https://o.example".to_string()])]),
            &["stale".to_string()],
        );
        assert!(limits.list("owned").is_some());
    }

    #[test]
    fn the_loop_guard_trips_on_the_third_load_it_inside_the_window_and_mutes_the_pane() {
        use std::time::{Duration, Instant};
        let limits = SiteLimits::default();
        let t0 = Instant::now();
        assert!(!note_settled(&limits, "p", t0));
        assert!(!note_settled(&limits, "p", t0 + Duration::from_millis(14)));
        assert!(note_settled(&limits, "p", t0 + Duration::from_millis(28)));
        // Muted for a while, not for good.
        assert!(is_muted(&limits, "p", t0 + Duration::from_secs(30)));
        assert!(!is_muted(&limits, "p", t0 + MUTE_FOR + Duration::from_secs(1)));
        assert!(!is_muted(&limits, "other", t0));
        // Answers spread over time never trip it: a person allowing sites one by one.
        let limits = SiteLimits::default();
        for i in 0..6 {
            assert!(!note_settled(&limits, "q", t0 + Duration::from_secs(i * 11)));
        }
    }

    #[test]
    fn only_a_replay_counts_for_the_guard() {
        use serde_json::json;
        assert!(was_replayed(&Ok(json!({ "asked": false, "settled": "replayed" }))));
        for settled in ["asking", "busy", "notice", "unshown"] {
            assert!(!was_replayed(&Ok(json!({ "settled": settled }))), "{settled}");
        }
        assert!(!was_replayed(&Err("connection refused".into())));
    }

    #[test]
    fn srv_limiting_or_clearing_a_pane_ends_its_mute() {
        use std::time::{Duration, Instant};
        let limits = SiteLimits::default();
        let t0 = Instant::now();
        for i in 0..3 {
            note_settled(&limits, "a", t0 + Duration::from_millis(i));
            note_settled(&limits, "b", t0 + Duration::from_millis(i));
        }
        assert!(is_muted(&limits, "a", t0 + Duration::from_secs(1)));
        assert!(is_muted(&limits, "b", t0 + Duration::from_secs(1)));
        // srv limits `a` again; `b` is newly confirmed unlimited: both may be asked about again.
        let a_list = std::collections::HashMap::from([("a".to_string(), vec!["https://a.example".to_string()])]);
        replace_lists_confirmed(&limits, a_list.clone(), &["b".to_string()]);
        assert!(!is_muted(&limits, "a", t0 + Duration::from_secs(1)));
        assert!(!is_muted(&limits, "b", t0 + Duration::from_secs(1)));
    }

    #[test]
    fn a_push_that_repeats_what_the_host_holds_does_not_reset_the_guard() {
        use std::time::{Duration, Instant};
        let limits = SiteLimits::default();
        let t0 = Instant::now();
        let a_list = std::collections::HashMap::from([("a".to_string(), vec!["https://a.example".to_string()])]);
        let unlimited = ["b".to_string()];
        replace_lists_confirmed(&limits, a_list.clone(), &unlimited);
        // srv pushes before each answer: the count builds up across the pushes and trips.
        assert!(!note_settled(&limits, "b", t0));
        replace_lists_confirmed(&limits, a_list.clone(), &unlimited);
        assert!(!note_settled(&limits, "b", t0 + Duration::from_millis(14)));
        replace_lists_confirmed(&limits, a_list.clone(), &unlimited);
        assert!(note_settled(&limits, "b", t0 + Duration::from_millis(28)));
        // A later repeat doesn't end the mute either.
        replace_lists_confirmed(&limits, a_list, &unlimited);
        assert!(is_muted(&limits, "b", t0 + Duration::from_secs(30)));
    }

    #[test]
    fn a_report_srv_didnt_settle_gets_the_hosts_own_notice() {
        use serde_json::json;
        // srv unreachable, or not JSON.
        assert_eq!(after_report(&Err("connection refused".into())), AfterReport::Notice);
        assert_eq!(after_report(&Ok(json!({ "asked": true, "settled": "asking" }))), AfterReport::Asking);
        for settled in ["replayed", "busy", "notice"] {
            assert_eq!(after_report(&Ok(json!({ "asked": false, "settled": settled }))), AfterReport::Settled, "{settled}");
        }
        // srv couldn't show its notice, or answered something unknown.
        assert_eq!(after_report(&Ok(json!({ "asked": false, "settled": "unshown" }))), AfterReport::Notice);
        assert_eq!(after_report(&Ok(json!({ "asked": false }))), AfterReport::Notice);
        assert_eq!(after_report(&Ok(serde_json::Value::Null)), AfterReport::Notice);
    }

    #[test]
    fn an_early_list_srv_never_confirms_ends_on_its_own() {
        let limits = SiteLimits::default();
        limit_before_create(&limits, "gone", Some(&serde_json::json!(["example.com"])));
        assert!(limits.list("gone").is_some());
        // Its grace ran out with no push from srv covering it.
        *limits.early.lock().get_mut("gone").unwrap() -= EARLY_LIST_GRACE;
        assert!(limits.list("gone").is_none());
        assert!(!limits.lists.lock().contains_key("gone"));
    }
}
