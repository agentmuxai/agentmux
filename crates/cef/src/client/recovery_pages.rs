// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Free functions for crash / low-memory recovery pages and the URL/budget
//! helpers they rely on. Extracted verbatim from client/mod.rs.

use std::collections::VecDeque;
use std::sync::Arc;
use std::time::Instant;

use cef::{Browser, CefString};

use crate::state::AppState;

use super::host_page::{card_style, CardStyle};
use super::{CRASH_BUDGET_WINDOW, MEMORY_PAUSE_BUDGET, MEMORY_PAUSE_WINDOW};

const CRASH_LOOP_STYLE: CardStyle = CardStyle {
    class: "box",
    max_width_px: 560,
    heading: "#f38ba8",
    reason: true,
    detail_code: None,
    own: ".countdown { color: #a6adc8; font-size: 13px; margin-top: 16px; }\n\
          .countdown span { color: #f9e2af; font-weight: 600; }\n",
    actions: false,
    button_extra: " margin-top: 16px;",
    primary: false,
    footer: true,
};

const MEMORY_PAUSED_STYLE: CardStyle = CardStyle {
    class: "box",
    max_width_px: 560,
    heading: "#f9e2af",
    reason: true,
    detail_code: None,
    own: "strong { color: #f9e2af; }\n",
    actions: true,
    button_extra: "",
    primary: true,
    footer: true,
};

const CRASH_RECOVERY_STYLE: CardStyle = CardStyle {
    class: "recovery",
    max_width_px: 540,
    heading: "#f9e2af",
    reason: true,
    detail_code: Some("#f38ba8"),
    own: "",
    actions: true,
    button_extra: " transition: background 0.1s, border-color 0.1s;",
    primary: true,
    footer: true,
};

/// Terminal "give up" page rendered when a browser exceeds `CRASH_BUDGET`
/// renderer crashes within `CRASH_BUDGET_WINDOW`. Unlike the normal recovery
/// page, this one has NO reload button and NO `frame.load_url` target — it
/// only offers Quit. That's the whole point: navigating away from it cannot
/// re-enter `on_render_process_terminated` and restart the loop.
///
/// Auto-closes after `CRASH_LOOP_AUTO_CLOSE_SECS` so the dead window doesn't
/// linger in the host's window registry indefinitely. When `window.close()`
/// fires, the existing `on_before_close` path runs and `ReportWindowClosed`
/// → launcher → `Event::WindowInstanceReleased` chain decrements the
/// user-visible window count (fix for #1117 follow-up "decouple window count
/// from window lifecycle"). A visible countdown gives the user time to read
/// the message; clicking "Close this window" (or any keystroke / mouse
/// activity) cancels the auto-close so it's never surprising.
pub(crate) fn crash_loop_terminal_page(reason: &str, error_code: i32, crashes_in_window: usize) -> String {
    use crate::client::helpers::html_escape;
    const CRASH_LOOP_AUTO_CLOSE_SECS: u32 = 30;
    format!(
        r#"<!DOCTYPE html>
<html lang="en"><head><meta charset="utf-8"><title>AgentMux — Crash loop</title>
<style>
{style}</style></head>
<body><div class="box" role="alertdialog">
<div class="icon">🛑</div>
<h1>Window stopped recovering</h1>
<p class="reason">Reason: {reason_safe}</p>
<p>This window crashed {crashes_in_window} times within {window_secs} seconds.
Auto-recovery is disabled to prevent a crash loop.</p>
<p>Your other AgentMux windows and your saved sessions are not affected —
they remain available. Close this window and open a fresh one to continue.</p>
<button onclick="location.href='agentmux-recovery-page:close'">Close this window</button>
<p class="countdown">Auto-closing in <span id="countdown">{auto_close_secs}</span> s
(any keypress or click cancels)</p>
<div class="footer">error_code={error_code}</div>
</div>
<script>
// Auto-close so the dead window doesn't linger in the host window
// registry — when window.close() fires, on_before_close runs the
// normal ReportWindowClosed → WindowInstanceReleased chain and the
// UI window count snaps to the live count. Any user interaction
// cancels (so the message stays readable as long as the user wants).
let secs = {auto_close_secs};
const el = document.getElementById('countdown');
let cancelled = false;
const cancel = () => {{ cancelled = true; el.parentElement.style.display = 'none'; }};
document.addEventListener('keydown', cancel, {{ once: true }});
document.addEventListener('mousedown', cancel, {{ once: true }});
const tick = () => {{
    if (cancelled) return;
    secs -= 1;
    if (secs <= 0) {{ location.href='agentmux-recovery-page:close'; return; }}
    el.textContent = String(secs);
    setTimeout(tick, 1000);
}};
setTimeout(tick, 1000);
</script>
</body></html>"#,
        style = card_style(&CRASH_LOOP_STYLE),
        reason_safe = html_escape(reason),
        window_secs = CRASH_BUDGET_WINDOW.as_secs(),
        crashes_in_window = crashes_in_window,
        error_code = error_code,
        auto_close_secs = CRASH_LOOP_AUTO_CLOSE_SECS,
    )
}

/// Where a recovery page goes to have its window closed: the host cancels the load and closes it. `window.close()`
/// does nothing on these pages, which are a second history entry in a window no script opened.
pub(crate) const CLOSE_WINDOW_URL: &str = "agentmux-recovery-page:close";

/// From `RequestHandler::on_before_browse`: a recovery page asks for its window to be closed. True (cancel the
/// navigation) when this was it. Only a host-made `data:` page may ask, not the frontend or a web page.
pub(crate) fn close_requested(
    state: &Arc<AppState>,
    browser: Option<&Browser>,
    frame: Option<&cef::Frame>,
    request: Option<&cef::Request>,
) -> bool {
    use cef::{ImplFrame, ImplRequest};
    if !request.is_some_and(|r| CefString::from(&r.url()).to_string() == CLOSE_WINDOW_URL) {
        return false;
    }
    if !frame.is_some_and(|f| f.is_main() == 1 && CefString::from(&f.url()).to_string().starts_with("data:")) {
        return false;
    }
    if let Some(label) = browser.cloned().and_then(|mut b| super::window_label_for_state(state, &mut b)) {
        let state = Arc::clone(state);
        std::thread::spawn(move || {
            tracing::info!(label = %label, "[recovery] the page asked for its window to be closed");
            if let Err(e) = crate::commands::window::close_window(&state, &serde_json::json!({ "label": label })) {
                tracing::warn!(label = %label, error = %e, "[recovery] the window could not be closed");
            }
        });
    }
    true
}

/// True when `url` is on the same origin as `base_url` (i.e. a live app URL we
/// can safely reuse for recovery). The boundary check after the prefix guards
/// against a port that is a numeric prefix of another (e.g. `:5173` matching
/// `:51730`): the char following the origin must be a path/query/fragment
/// separator or end-of-string. `base_url` is an origin with no path
/// (`http://127.0.0.1:<port>` or `http://localhost:<port>`).
pub(crate) fn url_on_origin(url: &str, base_url: &str) -> bool {
    url.strip_prefix(base_url).is_some_and(|rest| {
        rest.is_empty()
            || rest.starts_with('/')
            || rest.starts_with('?')
            || rest.starts_with('#')
    })
}

/// Build the navigation URL a crash-recovery / low-memory page sends the user
/// back to. Carries `ipc_port` (the host injects the token when the page loads,
/// ipc_credentials.rs) and — critically — the window's `windowLabel` when known, so a recovered secondary window doesn't
/// reinitialize as `main` (creation.rs adds the same `windowLabel` param on
/// first load; the frontend defaults a missing label to `main`). codex P2 #1229.
pub(crate) fn recovery_navigation_url(
    base_url: &str,
    ipc_port: u16,
    window_label: Option<&str>,
) -> String {
    let sep = if base_url.contains('?') { "&" } else { "?" };
    match window_label {
        Some(lbl) => format!("{base_url}{sep}ipc_port={ipc_port}&windowLabel={lbl}"),
        None => format!("{base_url}{sep}ipc_port={ipc_port}"),
    }
}

/// Record a memory-pause for `now` into `hist`, pruning entries older than
/// `MEMORY_PAUSE_WINDOW` first, and return whether we are still within
/// `MEMORY_PAUSE_BUDGET`. Extracted from `on_render_process_terminated` so the
/// bounded-recovery logic — the part that must converge on the give-up page
/// under *total* commit exhaustion rather than loop forever — is unit-testable
/// without a live CEF browser. (SPEC_GATED_RENDERER_RECOVERY §6.B.)
pub(crate) fn record_memory_pause(hist: &mut VecDeque<Instant>, now: Instant) -> bool {
    while hist.front().is_some_and(|t| now.duration_since(*t) > MEMORY_PAUSE_WINDOW) {
        hist.pop_front();
    }
    hist.push_back(now);
    hist.len() <= MEMORY_PAUSE_BUDGET
}

/// Low-memory "paused" page — shown when a renderer is OOM-terminated while the
/// system commit limit is exhausted (SPEC_GATED_RENDERER_RECOVERY §6.B). Unlike
/// the give-up page this state is RECOVERABLE: all durable state lives in the
/// sidecar, so "Resume" navigates to the live app URL and re-projects
/// everything — losing nothing. The Resume is manual and memory-guided: an
/// automatic retry before commit recovers would just re-OOM, so we tell the
/// user to free memory first (host-driven, memory-gated auto-resume is Phase
/// 1b). `app_url` is the live frontend URL Resume navigates to (spawns a fresh
/// renderer); it already carries the ipc_token, same as the recovery page.
pub(crate) fn memory_paused_page(reason: &str, error_code: i32, commit_free_mb: u64, app_url: &str) -> String {
    use crate::client::helpers::{html_escape, js_string_literal};
    format!(
        r#"<!DOCTYPE html>
<html lang="en"><head><meta charset="utf-8"><title>AgentMux — Low memory</title>
<style>
{style}</style></head>
<body><div class="box" role="alertdialog">
<div class="icon">⏳</div>
<h1>Paused — system memory low</h1>
<p class="reason">Reason: {reason_safe}</p>
<p>This window paused because the system ran out of memory
(only {commit_free_mb} MB of commit was free). <strong>Your work is safe</strong> —
everything is saved in the background and will be restored exactly when this
window resumes.</p>
<p><strong>Free some memory first</strong> — close other AgentMux windows or
other apps — then click Resume. Resuming before memory recovers will just
pause again.</p>
<div class="actions">
<button id="amx-resume" class="primary">Resume</button>
<button id="amx-quit">Quit this window</button>
</div>
<div class="footer">error_code={error_code} · commit_free={commit_free_mb}MB</div>
</div>
<script>
(function(){{
  var r = document.getElementById('amx-resume');
  if (r) r.addEventListener('click', function () {{ location.href = {app_url_js}; }});
  var q = document.getElementById('amx-quit');
  if (q) q.addEventListener('click', function () {{ location.href='agentmux-recovery-page:close'; }});
}})();
</script>
</body></html>"#,
        style = card_style(&MEMORY_PAUSED_STYLE),
        reason_safe = html_escape(reason),
        commit_free_mb = commit_free_mb,
        error_code = error_code,
        app_url_js = js_string_literal(app_url),
    )
}

/// The page a window shows after its renderer died and is within the crash
/// budget: the reason, the error text when there is one, Reload and Quit.
///
/// Plain HTML+CSS, no JS dependencies beyond a single click handler, so it
/// renders even if the frontend bundle is dead. The Reload button navigates
/// directly to the real app URL (NOT location.reload() — that would just
/// re-render the same data: URL). CEF will spawn a fresh renderer subprocess
/// for the navigation.
///
/// The recovery page's URL carries no token: the host injects the
/// credentials when the app page it navigates to starts loading.
pub(crate) fn crash_recovery_page(reason: &str, error_code: i32, detail: &str, app_url: &str) -> String {
    use crate::client::helpers::{html_escape, js_string_literal};
    let detail_block = if detail.is_empty() {
        String::new()
    } else {
        format!("<p class=\"detail\"><code>{}</code></p>", html_escape(detail))
    };
    format!(
        r#"<!DOCTYPE html>
<html lang="en">
<head>
    <meta charset="utf-8">
    <title>AgentMux — Recovery</title>
    <style>
{style}    </style>
</head>
<body>
    <div class="recovery" role="alertdialog" aria-labelledby="title">
        <div class="icon">⚠</div>
        <h1 id="title">AgentMux hit a problem</h1>
        <p class="reason">Reason: {reason_safe}</p>
        {detail_block}
        <p>Your open sessions are saved on disk. Reloading will bring you back where you left off.</p>
        <div class="actions">
            <button class="primary" id="reload-btn">Reload window</button>
            <button onclick="location.href='agentmux-recovery-page:close'">Quit</button>
        </div>
        <div class="footer">error_code={error_code}</div>
    </div>
    <script>
        // The Reload button navigates to the live app URL (not
        // location.reload, which would just re-render this data: page).
        // The URL is injected by the host at HTML-build time.
        document.getElementById('reload-btn').addEventListener('click', function() {{
            location.href = {app_url_js};
        }});
    </script>
</body>
</html>"#,
        style = card_style(&CRASH_RECOVERY_STYLE),
        reason_safe = html_escape(reason),
        detail_block = detail_block,
        error_code = error_code,
        app_url_js = js_string_literal(app_url),
    )
}

/// The page a browser pane or popup shows after its renderer died. `address` is where the page was, which Reload opens
/// again; empty when it had none yet. It speaks of the page only: AgentMux's own windows and pages don't come into it.
pub(crate) fn web_page_crash_page(reason: &str, error_code: i32, address: &str) -> String {
    use crate::client::helpers::{html_escape, js_string_literal};
    let reload = if address.is_empty() {
        String::new()
    } else {
        format!(
            r#"<div class="actions"><button class="primary" id="reload-btn">Reload page</button></div>
<script>document.getElementById('reload-btn').addEventListener('click', function () {{ location.href = {}; }});</script>"#,
            js_string_literal(address)
        )
    };
    format!(
        r#"<!DOCTYPE html>
<html lang="en"><head><meta charset="utf-8"><title>This page stopped working</title>
<style>
{style}</style></head>
<body><div class="recovery" role="alertdialog" aria-labelledby="title">
<div class="icon">⚠</div>
<h1 id="title">This page stopped working</h1>
<p class="reason">Reason: {reason_safe}</p>
{reload}
<div class="footer">error_code={error_code}</div>
</div>
</body></html>"#,
        style = card_style(&CRASH_RECOVERY_STYLE),
        reason_safe = html_escape(reason),
    )
}

#[cfg(test)]
mod gated_recovery_tests {
    use super::{crash_loop_terminal_page, crash_recovery_page, memory_paused_page, record_memory_pause, url_on_origin};
    use crate::client::host_page::assert_matches_golden;
    use crate::client::{MEMORY_PAUSE_BUDGET, MEMORY_PAUSE_WINDOW, RESUME_FLOOR_MB};
    use std::collections::VecDeque;
    use std::time::{Duration, Instant};

    #[test]
    fn memory_paused_page_resume_button_has_working_handler() {
        // Regression for the inert-Resume bug: js_string_literal() returns a
        // DOUBLE-quoted JS string and is a <script>-context literal; embedding it
        // in a double-quoted onclick="..." attribute terminated the attribute
        // early, so Resume did nothing and the window wedged. The handler must be
        // wired in a <script> block instead.
        let url = "http://127.0.0.1:63627/?ipc_port=63627&windowLabel=abc";
        let html = memory_paused_page("out of memory", -1, 100, url);

        // The broken antipattern must be gone.
        assert!(
            !html.contains("onclick=\"location.href"),
            "Resume must not use an inline onclick with a double-quoted URL"
        );
        // The handler is attached by id via addEventListener.
        assert!(html.contains("addEventListener"), "handler should use addEventListener");
        assert!(html.contains("id=\"amx-resume\""), "Resume button needs its id");
        // The app URL must appear as a valid JS string literal in script context
        // (js_string_literal escapes & -> \\u0026 and wraps in double quotes).
        assert!(
            html.contains(
                "location.href = \"http://127.0.0.1:63627/?ipc_port=63627\\u0026windowLabel=abc\""
            ),
            "Resume must navigate to the app URL as a valid JS string literal"
        );
    }

    // What each page was before its style sheet moved to `host_page`: the same bytes outside the sheet, the
    // same rules inside it. The inputs carry what must be escaped, in markup and in script.
    const REASON: &str = r#"renderer <crashed> & "quit" it's"#;
    const APP_URL: &str = "http://127.0.0.1:63627/?ipc_port=63627&windowLabel=a'b</script>";

    #[test]
    fn the_crash_loop_page_is_its_golden_copy() {
        assert_matches_golden(
            &crash_loop_terminal_page(REASON, -1073741819, 4),
            include_str!("host_page_golden/crash_loop.html"),
        );
    }

    #[test]
    fn a_page_that_closes_its_window_asks_the_host() {
        for page in [
            crash_loop_terminal_page(REASON, 1, 4),
            memory_paused_page(REASON, 1, 1, APP_URL),
            crash_recovery_page(REASON, 1, "", APP_URL),
        ] {
            assert!(page.contains(super::CLOSE_WINDOW_URL) && !page.contains("window.close()"));
        }
    }

    #[test]
    fn the_low_memory_page_is_its_golden_copy() {
        assert_matches_golden(
            &memory_paused_page(REASON, -536870904, 137, APP_URL),
            include_str!("host_page_golden/memory_paused.html"),
        );
    }

    #[test]
    fn the_crash_recovery_page_is_its_golden_copy_with_and_without_an_error_text() {
        let with_text = crash_recovery_page(REASON, -1073741819, r#"status=<PROCESS_CRASHED> & "more""#, APP_URL);
        assert_matches_golden(&with_text, include_str!("host_page_golden/crash_recovery.html"));
        // Without an error text the page is the same, less the one element that shows it.
        let text_block = r#"<p class="detail"><code>status=&lt;PROCESS_CRASHED&gt; &amp; &quot;more&quot;</code></p>"#;
        assert!(with_text.contains(text_block));
        assert_eq!(crash_recovery_page(REASON, -1073741819, "", APP_URL), with_text.replace(text_block, ""));
    }

    // The Reload button goes to the app's address as a script string, and the error text is markup-escaped.
    #[test]
    fn the_crash_recovery_page_reloads_the_app_and_escapes_what_it_shows() {
        let html = crash_recovery_page("out of memory", 7, "<b>boom</b>", "http://127.0.0.1:1/?a=1&b=2");
        assert!(html.contains("<title>AgentMux — Recovery</title>"));
        assert!(html.contains(r#"location.href = "http://127.0.0.1:1/?a=1\u0026b=2";"#));
        assert!(html.contains("<p class=\"detail\"><code>&lt;b&gt;boom&lt;/b&gt;</code></p>"));
        assert!(html.contains("<div class=\"footer\">error_code=7</div>"));
        assert!(!crash_recovery_page("x", 7, "", "http://127.0.0.1:1/").contains("class=\"detail\""));
    }

    // The address carries the port and the window, never the token: the host injects that.
    #[test]
    fn the_recovery_url_has_no_token() {
        let with_label = super::recovery_navigation_url("http://127.0.0.1:63627", 63627, Some("window-1"));
        assert_eq!(with_label, "http://127.0.0.1:63627?ipc_port=63627&windowLabel=window-1");
        let bare = super::recovery_navigation_url("http://127.0.0.1:63627", 63627, None);
        assert_eq!(bare, "http://127.0.0.1:63627?ipc_port=63627");
        assert!(!with_label.contains("token") && !bare.contains("token"));
    }

    #[test]
    fn url_on_origin_matches_only_real_same_origin_urls() {
        let base = "http://localhost:5173";
        // Exact origin, origin + path / query / fragment — all reuse.
        assert!(url_on_origin("http://localhost:5173", base));
        assert!(url_on_origin("http://localhost:5173/", base));
        assert!(url_on_origin("http://localhost:5173/?windowLabel=w1&workspaceId=ws", base));
        assert!(url_on_origin("http://localhost:5173?ipc_port=1&ipc_token=t", base));
        assert!(url_on_origin("http://localhost:5173#/route", base));
        // Port that merely *extends* the base port must NOT match.
        assert!(!url_on_origin("http://localhost:51730/?x=1", base));
        // Different origin, and a non-http (data:) recovery page, must not match.
        assert!(!url_on_origin("http://127.0.0.1:5173/?x=1", base));
        assert!(!url_on_origin("data:text/html;base64,abc", base));
        // Prod origin behaves the same.
        let prod = "http://127.0.0.1:8080";
        assert!(url_on_origin("http://127.0.0.1:8080/?ipc_port=8080", prod));
        assert!(!url_on_origin("http://127.0.0.1:80801/", prod));
    }

    // A browser pane can't open AgentMux's own pages, so its crash page goes back to the site, and says nothing of
    // windows or sessions.
    #[test]
    fn a_crashed_web_page_reloads_the_address_it_was_on() {
        let html = super::web_page_crash_page("out of <memory>", 7, "https://example.com/x?a=1&b='</script>");
        assert!(html.contains(r#"location.href = "https://example.com/x?a=1\u0026b='\u003c/script\u003e";"#));
        assert!(html.contains("Reload page"));
        assert!(html.contains("out of &lt;memory&gt;"));
        assert!(!html.contains("AgentMux") && !html.contains("ipc_port") && !html.contains("window.close()"));
    }

    // Renderer gone before it had an address: nothing to reload, so no button that would only reload this page.
    #[test]
    fn a_web_page_that_had_no_address_offers_no_reload() {
        let html = super::web_page_crash_page("renderer process crashed", 7, "");
        assert!(!html.contains("reload-btn") && !html.contains("location.href"));
    }

    #[test]
    fn resume_floor_is_above_a_fresh_renderer_commit() {
        // A fresh renderer commits ~100-200 MB; the floor must leave margin so
        // a resume doesn't instantly re-OOM. Guards against an accidental
        // shrink that would make the gate useless.
        assert!(RESUME_FLOOR_MB >= 256, "RESUME_FLOOR_MB too low to be safe");
    }

    #[test]
    fn within_budget_until_exceeded_then_converges() {
        let mut hist: VecDeque<Instant> = VecDeque::new();
        let now = Instant::now();
        // The first MEMORY_PAUSE_BUDGET pauses stay within budget (pause path).
        for i in 0..MEMORY_PAUSE_BUDGET {
            assert!(
                record_memory_pause(&mut hist, now),
                "pause {} should be within budget",
                i + 1
            );
        }
        // The next one exceeds → falls through to the give-up path. This is the
        // total-exhaustion convergence guarantee (no infinite memory-pause loop).
        assert!(
            !record_memory_pause(&mut hist, now),
            "exceeding the budget must return false (fall through to give-up)"
        );
    }

    #[test]
    fn old_pauses_outside_the_window_are_pruned() {
        let mut hist: VecDeque<Instant> = VecDeque::new();
        let start = Instant::now();
        // Fill the budget at t=start.
        for _ in 0..MEMORY_PAUSE_BUDGET {
            record_memory_pause(&mut hist, start);
        }
        // Later than the window: all prior entries prune, so we're within budget
        // again — a window that recovered then hit pressure again is NOT treated
        // as a wedged loop.
        let later = start + MEMORY_PAUSE_WINDOW + Duration::from_secs(1);
        assert!(
            record_memory_pause(&mut hist, later),
            "pauses older than the window must be pruned, resetting the budget"
        );
        assert_eq!(hist.len(), 1, "only the recent pause should remain");
    }
}
