// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What each Browser tool sends to srv and what it tells the agent back, pinned against a
//! stand-in srv, so `call` can be split into one function per tool without changing either.

use super::super::test_stub::{stub_srv, Fixture, StubSrv};
use super::*;

async fn call_tool(srv: &StubSrv, tool: &str, args: Value) -> Result<String> {
    let fx = Fixture::new(srv);
    call(tool, &args, &fx.cx()).await
}

/// One call: the request it sends (path, and the fields of the body named here) and the text it returns.
struct Case {
    tool: &'static str,
    args: Value,
    reply: Value,
    path: &'static str,
    sent: Value,
    says: &'static [&'static str],
}

fn ok(data: Value) -> Value {
    json!({ "ok": true, "data": data })
}

fn cases() -> Vec<Case> {
    let c = |tool, args, reply, path, sent, says| Case { tool, args, reply, path, sent, says };
    vec![
        c(
            "OpenBrowser",
            json!({ "url": "https://a.example", "split": "right", "title": "T" }),
            ok(json!({ "pane": "p1" })),
            "/api/v1/ui/browser/open",
            json!({ "url": "https://a.example", "split": "right", "title": "T" }),
            &["Opened a browser pane at \"https://a.example\".", "Its pane id is p1"],
        ),
        c(
            "OpenBrowser",
            json!({ "url": "https://a.example", "allowed_origins": ["https://a.example"], "profile": "incognito" }),
            ok(json!({ "pane": "p2", "browsing_as": "incognito" })),
            "/api/v1/ui/browser/open",
            json!({ "allowed_origins": ["https://a.example"], "profile": "incognito" }),
            &["limited to allowed_origins", "It browses Incognito"],
        ),
        c(
            "OpenBrowser",
            json!({ "url": "https://a.example", "floating": false }),
            ok(json!({ "pane": "p3" })),
            "/api/v1/ui/browser/open",
            json!({ "url": "https://a.example", "floating": false }),
            &["Its pane id is p3"],
        ),
        c(
            "BrowserSnapshot",
            json!({ "pane": "p1" }),
            ok(json!({ "url": "https://x.example", "refs": 3, "snapshot": "page body" })),
            "/api/v1/ui/browser/snapshot",
            json!({ "pane": "p1" }),
            &["Page https://x.example (3 references).", "untrusted", "---\npage body"],
        ),
        c(
            "BrowserSnapshot",
            json!({}),
            ok(json!({ "url": "https://x.example", "refs": 0, "snapshot": "", "woke_from_sleep": true })),
            "/api/v1/ui/browser/snapshot",
            json!({}),
            &["asleep to save memory"],
        ),
        c(
            "BrowserFind",
            json!({ "name": "Save", "role": "button", "exact": true }),
            ok(json!({})),
            "/api/v1/ui/browser/find",
            json!({ "role": "button", "name": "Save", "exact": true }),
            &["Save"],
        ),
        c(
            "BrowserClick",
            json!({ "ref": "e1" }),
            ok(json!({})),
            "/api/v1/ui/browser/act",
            json!({ "ref": "e1", "action": "click" }),
            &["BrowserClick e1"],
        ),
        c(
            "BrowserFill",
            json!({ "ref": "e2", "text": "hi" }),
            ok(json!({})),
            "/api/v1/ui/browser/act",
            json!({ "ref": "e2", "action": "fill", "text": "hi" }),
            &["BrowserFill e2"],
        ),
        c(
            "BrowserSelect",
            json!({ "ref": "e3", "option": "two" }),
            ok(json!({})),
            "/api/v1/ui/browser/act",
            json!({ "ref": "e3", "action": "select", "option": "two" }),
            &["BrowserSelect e3"],
        ),
        c(
            "BrowserCheck",
            json!({ "ref": "e4", "checked": false }),
            ok(json!({})),
            "/api/v1/ui/browser/act",
            json!({ "ref": "e4", "action": "check", "checked": false }),
            &["BrowserCheck e4"],
        ),
        c(
            "BrowserSetFiles",
            json!({ "ref": "e5", "paths": ["/w/a.txt"] }),
            ok(json!({ "after": "a.txt" })),
            "/api/v1/ui/browser/set_files",
            json!({ "ref": "e5", "paths": ["/w/a.txt"] }),
            &["Browser set_files e5: done. The file input now holds: \"a.txt\""],
        ),
        c(
            "BrowserWaitFor",
            json!({ "text": "Done", "timeout_seconds": 2.5 }),
            ok(json!({})),
            "/api/v1/ui/browser/wait_for",
            json!({ "text": "Done", "timeout_ms": 2500 }),
            &[],
        ),
        c(
            "BrowserHandoff",
            json!({ "reason": "log in", "timeout_minutes": 5 }),
            ok(json!({ "answer": "done" })),
            "/api/v1/ui/browser/handoff",
            json!({ "reason": "log in", "timeout_minutes": 5 }),
            &["The user clicked Done."],
        ),
        c(
            "BrowserHandoff",
            json!({ "reason": "log in", "floating": true }),
            ok(json!({ "answer": "done", "float": { "floated": true } })),
            "/api/v1/ui/browser/handoff",
            json!({ "reason": "log in", "floating": true }),
            &["The user clicked Done."],
        ),
        c(
            "BrowserHandoff",
            json!({ "reason": "log in", "floating": true }),
            ok(json!({ "answer": "done", "float": { "floated": false, "why": "FLOATER_LIMIT: you have 4 floating panes open" } })),
            "/api/v1/ui/browser/handoff",
            json!({ "reason": "log in", "floating": true }),
            &["The user clicked Done.", "The pane was not floated: FLOATER_LIMIT"],
        ),
        c(
            "BrowserHandoff",
            json!({ "reason": "log in", "floating": true }),
            ok(json!({ "waiting": true, "request": "h-1", "pane": "p1", "question": "log in", "float": { "floated": false, "why": "the handoff is for a popup window" } })),
            "/api/v1/ui/browser/handoff",
            json!({ "reason": "log in", "floating": true }),
            &["Waiting for the person", "The pane was not floated: the handoff is for a popup window"],
        ),
        c(
            "BrowserHandoff",
            json!({ "reason": "log in" }),
            ok(json!({ "answer": "cancelled" })),
            "/api/v1/ui/browser/handoff",
            json!({ "reason": "log in" }),
            &["The user clicked Cancel."],
        ),
        c(
            "BrowserRequestBypass",
            json!({ "reason": "bulk edit", "minutes": 5, "powers": ["click"] }),
            ok(json!({ "answer": "declined" })),
            "/api/v1/ui/browser/request_bypass",
            json!({ "reason": "bulk edit", "minutes": 5, "powers": ["click"] }),
            &["The user said No."],
        ),
        c(
            "BrowserEndBypass",
            json!({}),
            ok(json!({ "ended": true })),
            "/api/v1/ui/browser/end_bypass",
            json!({}),
            &["Auto-approve stopped: committing clicks ask the user again."],
        ),
        c(
            "BrowserEndBypass",
            json!({}),
            ok(json!({ "ended": true, "held_off": true })),
            "/api/v1/ui/browser/end_bypass",
            json!({}),
            &["Auto-approve stopped: committing clicks ask the user again.", "standing grant for you will not answer them either"],
        ),
        c(
            "BrowserEndBypass",
            json!({}),
            ok(json!({ "ended": false, "held_off": true })),
            "/api/v1/ui/browser/end_bypass",
            json!({}),
            &["No auto-approve was on for you right now.", "will not answer committing clicks on that pane"],
        ),
        c(
            "BrowserEndBypass",
            json!({}),
            ok(json!({ "ended": false })),
            "/api/v1/ui/browser/end_bypass",
            json!({}),
            &["There was no auto-approve on that pane for you to stop."],
        ),
        c("BrowserLog", json!({}), ok(json!({})), "/api/v1/ui/browser/actions", json!({}), &[]),
        c(
            "BrowserNavigate",
            json!({ "url": "https://b.example" }),
            ok(json!({})),
            "/api/v1/ui/browser/navigate",
            json!({ "url": "https://b.example" }),
            &["Navigated to \"https://b.example\""],
        ),
        c("BrowserBack", json!({}), ok(json!({})), "/api/v1/ui/browser/back", json!({}), &["Browser back ok"]),
        c("BrowserForward", json!({}), ok(json!({})), "/api/v1/ui/browser/forward", json!({}), &["Browser forward ok"]),
        c(
            "BrowserReload",
            json!({ "ignore_cache": true }),
            ok(json!({})),
            "/api/v1/ui/browser/reload",
            json!({ "ignore_cache": true }),
            &["Browser reload ok"],
        ),
        c(
            "BrowserEval",
            json!({ "script": "1+1" }),
            ok(json!({ "text": "2", "type": "number", "cut": false })),
            "/api/v1/ui/browser/eval",
            json!({ "script": "1+1" }),
            &["2"],
        ),
        c(
            "BrowserWatch",
            json!({ "seconds": 2 }),
            ok(json!({ "ms": 2001, "frames": 120, "calls": { "traced": true, "list": [] } })),
            "/api/v1/ui/browser/watch",
            json!({ "seconds": 2.0 }),
            &["Watched 2 s, 120 frames."],
        ),
        c(
            "BrowserDispatchKey",
            json!({ "key": "Enter", "selector": "#q" }),
            ok(json!({})),
            "/api/v1/ui/browser/dispatch_key",
            json!({ "key": "Enter", "selector": "#q" }),
            &[],
        ),
        c(
            "BrowserTerminal",
            json!({ "text": "ls", "enter": true, "keys": ["Tab"], "until_text": "$", "timeout_seconds": 90 }),
            ok(json!({})),
            "/api/v1/ui/browser/terminal",
            json!({ "text": "ls", "enter": true, "keys": ["Tab"], "until_text": "$", "timeout_seconds": 60 }),
            &[],
        ),
        c(
            "BrowserFocusElement",
            json!({ "selector": "#q" }),
            ok(json!({})),
            "/api/v1/ui/browser/focus_element",
            json!({ "selector": "#q" }),
            &["Focused \"#q\""],
        ),
        c(
            "BrowserFocusInfo",
            json!({}),
            ok(json!({ "focused": { "tag": "input" } })),
            "/api/v1/ui/browser/focus_info",
            json!({}),
            &["\"tag\": \"input\""],
        ),
    ]
}

#[tokio::test]
async fn every_browser_tool_sends_the_request_it_did_and_says_what_it_said() {
    for case in cases() {
        let srv = stub_srv("200 OK", case.reply.clone());
        let said = call_tool(&srv, case.tool, case.args.clone()).await.unwrap_or_else(|e| panic!("{} {}: {e}", case.tool, case.args));
        let seen = srv.seen.lock().unwrap().clone();
        assert_eq!(seen.len(), 1, "{} {}: requests {seen:?}", case.tool, case.args);
        let (path, body) = &seen[0];
        assert_eq!(path, case.path, "{} {}", case.tool, case.args);
        for (key, want) in case.sent.as_object().unwrap() {
            assert_eq!(body.get(key), Some(want), "{} {}: body {body}", case.tool, case.args);
        }
        assert_eq!(body["agent_id"], "tester", "{} {}: body {body}", case.tool, case.args);
        for want in case.says {
            assert!(said.contains(want), "{} {}: said {said:?}, wanted {want:?}", case.tool, case.args);
        }
    }
}

#[tokio::test]
async fn a_tool_missing_what_it_needs_refuses_before_it_asks_srv() {
    let refusals = [
        ("OpenBrowser", json!({}), "missing required parameter: url"),
        ("OpenBrowser", json!({ "url": "https://a.example", "allowed_origins": "x" }), "allowed_origins must be a list of strings"),
        ("OpenBrowser", json!({ "url": "https://a.example", "profile": 3 }), "profile must be a string"),
        ("BrowserFind", json!({}), "missing required parameter: name"),
        ("BrowserClick", json!({}), "missing required parameter: ref"),
        ("BrowserFill", json!({ "ref": "e1" }), "missing required parameter: text"),
        ("BrowserSelect", json!({ "ref": "e1" }), "missing required parameter: option"),
        ("BrowserCheck", json!({ "ref": "e1" }), "missing required parameter: checked"),
        ("BrowserFill", json!({ "ref": "e1", "text": "a", "vault": "v" }), "vault is for fill"),
        ("BrowserSetFiles", json!({ "ref": "e1" }), "missing required parameter: paths"),
        ("BrowserWaitFor", json!({ "text": "a", "gone": "b" }), "give at most one of"),
        ("BrowserWaitFor", json!({ "text": "a", "state": "idle" }), "give at most one of"),
        ("BrowserWaitFor", json!({ "state": "soon" }), "until_state is"),
        ("BrowserHandoff", json!({}), "missing required parameter: reason"),
        ("BrowserRequestBypass", json!({}), "missing required parameter: reason"),
        ("BrowserNavigate", json!({}), "missing required parameter: url"),
        ("BrowserEval", json!({}), "missing required parameter: script"),
        ("BrowserWatch", json!({ "seconds": 30 }), "seconds from 1 to 10"),
        ("BrowserWatch", json!({ "seconds": "a while" }), "seconds from 1 to 10"),
        ("BrowserDispatchKey", json!({}), "requires exactly one of"),
        ("BrowserDispatchKey", json!({ "text": "a", "key": "b" }), "requires exactly one of"),
        ("BrowserTerminal", json!({}), "needs `text` to type"),
        ("BrowserFocusElement", json!({}), "missing required parameter: selector"),
    ];
    for (tool, args, wanted) in refusals {
        let srv = stub_srv("200 OK", ok(json!({})));
        let err = call_tool(&srv, tool, args.clone()).await.expect_err(&format!("{tool} {args} should refuse")).to_string();
        assert!(err.contains(wanted), "{tool} {args}: {err:?}, wanted {wanted:?}");
        assert!(srv.seen.lock().unwrap().is_empty(), "{tool} {args} asked srv");
    }
}

#[tokio::test]
async fn a_refusal_from_srv_names_the_tool_and_the_status() {
    let failures = [
        ("OpenBrowser", json!({ "url": "https://a.example" }), "Browser open failed: HTTP 500 Internal Server Error — \"boom\""),
        ("BrowserSnapshot", json!({}), "snapshot failed: HTTP 500 Internal Server Error — \"boom\""),
        ("BrowserFind", json!({ "name": "x" }), "find failed: HTTP 500 Internal Server Error — \"boom\""),
        ("BrowserClick", json!({ "ref": "e1" }), "BrowserClick e1 failed: HTTP 500 Internal Server Error — \"boom\""),
        ("BrowserSetFiles", json!({ "ref": "e1", "paths": ["/a"] }), "Browser set_files e1 failed: HTTP 500 Internal Server Error — \"boom\""),
        ("BrowserWaitFor", json!({ "text": "a" }), "Browser wait: HTTP 500 Internal Server Error — \"boom\""),
        ("BrowserHandoff", json!({ "reason": "r" }), "Browser handoff failed: HTTP 500 Internal Server Error — \"boom\""),
        ("BrowserRequestBypass", json!({ "reason": "r" }), "Browser request_auto_approve failed: HTTP 500 Internal Server Error — \"boom\""),
        ("BrowserEndBypass", json!({}), "Browser stop_auto_approve failed: HTTP 500 Internal Server Error — \"boom\""),
        ("BrowserLog", json!({}), "BrowserLog failed: HTTP 500 Internal Server Error — \"boom\""),
        ("BrowserNavigate", json!({ "url": "https://a.example" }), "navigate failed: HTTP 500 Internal Server Error — \"boom\""),
        ("BrowserBack", json!({}), "back failed: HTTP 500 Internal Server Error — \"boom\""),
        ("BrowserReload", json!({}), "reload failed: HTTP 500 Internal Server Error — \"boom\""),
        ("BrowserEval", json!({ "script": "1" }), "eval failed: HTTP 500 Internal Server Error — \"boom\""),
        ("BrowserWatch", json!({}), "watch failed: HTTP 500 Internal Server Error — \"boom\""),
        ("BrowserDispatchKey", json!({ "key": "a" }), "dispatch_key failed: HTTP 500 Internal Server Error — \"boom\""),
        ("BrowserTerminal", json!({ "text": "a" }), "Browser terminal failed: HTTP 500 Internal Server Error — \"boom\""),
        ("BrowserFocusElement", json!({ "selector": "#a" }), "focus_element failed: HTTP 500 Internal Server Error — \"boom\""),
        ("BrowserFocusInfo", json!({}), "focus_info failed: HTTP 500 Internal Server Error — \"boom\""),
    ];
    for (tool, args, wanted) in failures {
        let srv = stub_srv("500 Internal Server Error", json!("boom"));
        let err = call_tool(&srv, tool, args.clone()).await.expect_err(&format!("{tool} should fail")).to_string();
        assert!(err.contains(wanted), "{tool} {args}: {err:?}, wanted {wanted:?}");
    }
}

#[tokio::test]
async fn a_name_that_is_not_a_browser_tool_is_not_in_the_family() {
    let srv = stub_srv("200 OK", ok(json!({})));
    assert!(call_tool(&srv, "BrowserNope", json!({})).await.is_err());
    assert!(srv.seen.lock().unwrap().is_empty());
}

#[test]
fn enter_taken_as_a_click_says_what_it_was_and_how_it_went() {
    let d = json!({
        "resolved": "Enter in a field of a form presses the form's default button",
        "after": { "tag": "button", "type": "submit" },
        "page": { "url": "https://a.example/done", "changed": true },
        "bypassed": true,
    });
    let said = key_result_text(Some(&d));
    assert!(said.starts_with("Pressed: Enter in a field of a form presses the form's default button."), "{said}");
    assert!(said.contains("without asking") && said.contains("https://a.example/done"), "{said}");
    let plain = key_result_text(Some(&json!({ "resolved": "Space on a checkbox presses it", "after": { "checked": true } })));
    assert!(plain.contains("\"checked\":true") && !plain.contains("without asking"), "{plain}");
}

#[test]
fn a_grant_with_enter_and_space_says_they_are_clicks_and_one_without_says_refused() {
    let with = json!({ "origins": ["https://a.example"], "minutes_left": 55, "powers": ["clicks", "enter_space"], "always": false });
    let said = granted_text(&with);
    assert!(said.contains("Enter and Space (action key) are taken as the click they are") && !said.contains("Enter/Space stay refused"), "{said}");
    let without = json!({ "origins": ["https://a.example"], "minutes_left": 55, "powers": ["clicks"], "always": false });
    assert!(granted_text(&without).contains("eval and Enter/Space stay refused"));
}

#[test]
fn an_answer_says_when_a_longer_grant_was_cut_to_the_minutes_asked_for() {
    let cut = json!({ "origins": ["https://a.example"], "minutes": 15, "minutes_left": 15, "powers": ["clicks"], "always": false, "cut_from": 58 });
    let said = granted_text(&cut);
    assert!(said.starts_with("Auto-approve on for 15 more min"), "{said}");
    assert!(said.contains("already on this pane with 58 more min; it was cut to the 15 you asked for"), "{said}");
    let plain = json!({ "origins": ["https://a.example"], "minutes": 60, "minutes_left": 59, "powers": ["clicks"], "always": false, "cut_from": null });
    assert!(!granted_text(&plain).contains("was cut"));
}

#[test]
fn a_log_line_holds_no_secret_shape_the_page_put_in_a_click_name() {
    // The Log the agent reads: a click's name is page text, and may hold what the page hides.
    let text = log_text(&json!({
        "pane": "p1", "count": 1,
        "entries": [{ "ts": 3_723_000, "agent": "naki", "kind": "click", "target": "\"Copy sk_live_abcdefgh12\"", "detail": "ref e9", "how": "allowed" }],
    }));
    assert!(!text.contains("sk_live"), "{text}");
    assert!(text.contains("naki click") && text.contains("· ref e9 — allowed"), "{text}");
}

#[test]
fn a_page_address_with_a_sign_in_redirects_values_is_shown_without_them() {
    let redirect = "http://idp.test/authorize?client_id=c&state=S3CRET&nonce=N0NCE&code_challenge=CH&code=ONE";
    let moved = json!({ "data": { "after": null, "page": { "url": redirect, "title": "", "changed": true } } });
    let said = act_result_text("Browser click", "e2", &moved);
    assert!(said.contains("The page moved: it is now http://idp.test/authorize?.... Take a snapshot"), "{said}");
    let waited = wait_result_text(&json!({ "data": { "waited_ms": 5, "url": redirect } }));
    assert!(waited.contains("the page is http://idp.test/authorize?..."), "{waited}");
    let log = log_text(&json!({ "pane": "p1", "count": 1, "entries": [{ "ts": 1, "agent": "naki", "kind": "click", "url": redirect }] }));
    assert!(log.contains(" at http://idp.test/authorize?..."), "{log}");
    for said in [said, waited, log] {
        for value in ["S3CRET", "N0NCE", "code_challenge", "ONE"] {
            assert!(!said.contains(value), "{said}");
        }
    }
}
