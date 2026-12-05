// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What the host refuses in a browser pane an agent drives, told to the agent
//! (docs/reports/REPORT_AGENTS_AND_OS_PROMPTS_2026_11_07.md §3, tier 1): a page's link to a program on the
//! computer (`mailto:`, `zoommtg:`), and a site whose certificate is not trusted. Both were already
//! refused; the agent only saw a page that did nothing or an error page. Now its next `Browser` call says
//! what was refused and what to do. Only the scheme or the host goes up, never a path or a query, which
//! can carry a token. The person's own panes are not touched.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use cef::*;

/// A page that keeps trying (a redirect loop to `mailto:`) is told once, then again after it has been quiet this long.
const EVERY: Duration = Duration::from_secs(5);

static LAST: Mutex<Option<HashMap<(String, &'static str), Instant>>> = Mutex::new(None);

/// What of `url` is safe to tell: for a link to a program its scheme, for a certificate error its host.
fn shown(kind: &str, url: &str) -> String {
    let u = url.trim();
    if kind == "external_protocol" {
        return u.split(':').next().unwrap_or("").to_ascii_lowercase();
    }
    let rest = u.split("://").nth(1).unwrap_or(u);
    rest.split(['/', '?', '#']).next().unwrap_or("").rsplit('@').next().unwrap_or("").to_string()
}

/// Whether `kind` for `target` may be told now; records that it was.
fn due(target: &str, kind: &'static str, now: Instant) -> bool {
    let mut guard = LAST.lock().unwrap_or_else(|e| e.into_inner());
    let map = guard.get_or_insert_with(HashMap::new);
    map.retain(|_, at| now.saturating_duration_since(*at) < EVERY);
    map.insert((target.to_string(), kind), now).is_none()
}

/// Tell srv that `kind` (`external_protocol` or `certificate_error`) was refused for `url` in the pane
/// `browser` belongs to, if an agent drives it.
pub(super) fn tell(state: &Arc<crate::state::AppState>, browser: &Browser, kind: &'static str, url: &str) {
    let Some((_pane, target)) = super::jsdialog::driven(state, browser) else { return };
    if !due(&target, kind, Instant::now()) {
        return;
    }
    tracing::info!(target = %target, kind, "browser pane: refused something in an agent-driven pane and told the agent");
    super::jsdialog::notify(state, serde_json::json!({ "target": target, "notice": kind, "message": shown(kind, url) }));
}

/// What to run when a sign-in prompt for `host` in the pane `block_id` times out unanswered: if an agent drives the
/// pane, it is told, since it would otherwise see only a page that failed to load. Only the host goes up.
pub(super) fn on_auth_expired(state: &Arc<crate::state::AppState>, block_id: &str, host: &str) -> Box<dyn FnOnce() + Send> {
    let (state, block_id, host) = (state.clone(), block_id.to_string(), host.to_string());
    Box::new(move || {
        if super::jsdialog::driven_pane(&state, &block_id) {
            tracing::info!(target = %block_id, "browser pane: a sign-in prompt timed out in an agent-driven pane and the agent was told");
            super::jsdialog::notify(&state, serde_json::json!({ "target": block_id, "notice": "auth_expired", "message": host }));
        }
    })
}

/// Whether an agent drives the pane `block_id` and hasn't handed it to the person.
pub(crate) fn drives(state: &Arc<crate::state::AppState>, block_id: &str) -> bool {
    super::jsdialog::driven_pane(state, block_id)
}

/// The site a sign-in prompt is for and its realm's name, in the words the agent reads: `host:port (realm "name")`. Only
/// the site and the name the server gave its realm go up (control characters out, clipped); never a credential, a path
/// or a query.
fn auth_words(host: &str, port: i32, realm: &str) -> String {
    let site = if port > 0 { format!("{host}:{port}") } else { host.to_string() };
    let realm = agentmux_common::plain_label::plain(realm, 80);
    if realm.is_empty() {
        site
    } else {
        format!("{site} (realm \"{realm}\")")
    }
}

/// Tell the agent that drives the pane `block_id` what is happening to a sign-in prompt (HTTP Basic or Digest) its page
/// raised: `auth_required` (nothing saved could answer it), `auth_waiting_approval` (a saved one waits for the person's
/// yes), `auth_answered`, `auth_refused` (the site refused the saved one) and `auth_denied`. Without this the pane stays
/// blank and looks like a page still loading. A pane the person drives is not told anything.
///
/// The notice also carries the prompt's origin, its realm and whether it is a proxy's, so srv can say why nothing answered
/// it (`auth_required`): the site and the name the server gave its realm, no user name and no secret.
pub(crate) fn auth_notice(state: &Arc<crate::state::AppState>, block_id: &str, kind: &'static str, origin: &str, host: &str, port: i32, realm: &str, is_proxy: bool) {
    if !drives(state, block_id) || !due(block_id, kind, Instant::now()) {
        return;
    }
    tracing::info!(target = %block_id, kind, "browser pane: a sign-in prompt in an agent-driven pane, the agent was told");
    super::jsdialog::notify(state, serde_json::json!({ "target": block_id, "notice": kind, "message": auth_words(host, port, realm), "origin": origin, "realm": realm, "proxy": is_proxy }));
}

/// [`tell`] for a navigation the handler cancels: returns 1, `on_before_browse`'s "cancel".
pub(super) fn refused(
    state: &Arc<crate::state::AppState>,
    browser: Option<&Browser>,
    kind: &'static str,
    url: &str,
) -> ::std::os::raw::c_int {
    if let Some(b) = browser {
        tell(state, b, kind, url);
    }
    1
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_scheme_or_the_host_is_told() {
        assert_eq!(shown("external_protocol", "MAILTO:someone@example.com?subject=secret"), "mailto");
        assert_eq!(shown("external_protocol", "zoommtg://zoom.us/join?confno=123&pwd=abc"), "zoommtg");
        assert_eq!(shown("certificate_error", "https://user:pw@expired.example:8443/path?token=abc#x"), "expired.example:8443");
        assert_eq!(shown("certificate_error", "https://self-signed.example/"), "self-signed.example");
    }

    #[test]
    fn a_sign_in_prompt_names_the_site_and_the_realm_and_nothing_else() {
        assert_eq!(auth_words("intranet.example", 8080, "staff"), "intranet.example:8080 (realm \"staff\")");
        assert_eq!(auth_words("intranet.example", 0, ""), "intranet.example");
        assert_eq!(auth_words("h", 443, "a\nb\u{7}c"), "h:443 (realm \"abc\")");
        // A direction override or a zero-width character can't reorder or hide what the agent reads.
        assert_eq!(auth_words("h", 443, "Ad\u{202E}min\u{200B}\u{2066}x"), "h:443 (realm \"Adminx\")");
        let long = "x".repeat(500);
        assert_eq!(auth_words("h", 1, &long).len(), "h:1 (realm \"\")".len() + 80);
    }

    #[test]
    fn a_page_that_keeps_trying_is_told_once_in_a_while() {
        let t0 = Instant::now();
        assert!(due("pane-notice-test", "external_protocol", t0));
        assert!(!due("pane-notice-test", "external_protocol", t0 + Duration::from_secs(1)), "again, too soon");
        assert!(due("pane-notice-test", "certificate_error", t0 + Duration::from_secs(1)), "another kind is its own");
        assert!(due("pane-notice-test-2", "external_protocol", t0 + Duration::from_secs(1)), "another pane is its own");
        assert!(due("pane-notice-test", "external_protocol", t0 + EVERY + Duration::from_secs(1)), "after the wait");
    }
}
