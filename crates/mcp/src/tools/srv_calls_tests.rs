// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! How each tool that asks srv over HTTP words a failure, call by call: srv refusing, srv
//! answering something that is not JSON, and no srv at all. An agent reads these words and acts
//! on them, so they are pinned to the letter here before the calls move to one client, and the
//! client has to say the same.

use super::test_stub::{no_srv, stub_srv, stub_srv_after, stub_srv_saying, Fixture, StubSrv};
use super::*;

#[derive(Clone, Copy, PartialEq)]
enum Family {
    Memory,
    GlobalMemory,
    Accounts,
    Presets,
    History,
    PtyShell,
    Shell,
    Ui,
    Panes,
    Browser,
    Fleet,
    AgentsTool,
}

/// One call: its tool and arguments, the name its failure carries, the mark between the status
/// and srv's words, and whether it reads srv's answer when the call went through.
struct Call {
    family: Family,
    tool: &'static str,
    args: Value,
    label: &'static str,
    mark: &'static str,
    reads_the_answer: bool,
}

fn calls() -> Vec<Call> {
    use Family::*;
    let c = |family, tool, args, label, reads_the_answer| Call { family, tool, args, label, mark: "—", reads_the_answer };
    vec![
        c(Memory, "MemoryList", json!({}), "memory/list", true),
        c(Memory, "MemoryRead", json!({ "filename": "a.md" }), "memory/read", true),
        c(Memory, "MemoryWrite", json!({ "filename": "a.md", "content": "x" }), "memory/write", false),
        c(Memory, "MemoryHistory", json!({ "filename": "a.md" }), "memory/history", true),
        c(Memory, "MemoryHistorySearch", json!({ "query": "x" }), "memory/history/search", true),
        c(Memory, "MemoryDreamAll", json!({}), "memory/dream-all", true),
        c(Memory, "MemoryScore", json!({}), "memory/score", true),
        c(Memory, "MemoryDiff", json!({ "from_version_id": "v1", "to_version_id": "v2" }), "memory/diff", true),
        c(Memory, "MemoryRevert", json!({ "filename": "a.md", "target_version_id": "v1" }), "memory/revert", false),
        c(GlobalMemory, "GlobalMemoryList", json!({}), "globalmemory/list", true),
        c(GlobalMemory, "GlobalMemoryRead", json!({ "id": "e" }), "globalmemory/read", true),
        c(GlobalMemory, "GlobalMemoryWrite", json!({ "name": "N", "content": "C" }), "globalmemory/write", true),
        c(GlobalMemory, "GlobalMemoryReach", json!({ "id": "e", "reach": "fleet" }), "globalmemory/reach", false),
        c(GlobalMemory, "GlobalMemoryRemove", json!({ "id": "e" }), "globalmemory/remove", false),
        c(GlobalMemory, "GlobalMemoryHistory", json!({ "id": "e" }), "globalmemory/history", true),
        c(GlobalMemory, "GlobalMemoryDiff", json!({ "id": "e", "from_version_id": "a", "to_version_id": "b" }), "globalmemory/diff", true),
        c(GlobalMemory, "GlobalMemoryRevert", json!({ "id": "e", "version_id": "v" }), "globalmemory/revert", false),
        c(Accounts, "IdentityAccounts", json!({}), "identity/accounts", true),
        c(Accounts, "IdentityValidate", json!({ "account_id": "a" }), "identity/validate", true),
        c(Accounts, "IdentitySwitch", json!({ "account": "a" }), "identity/switch", true),
        // This one has always had a hyphen where the others have a dash.
        Call { mark: "-", ..c(Accounts, "IdentityCheckLimits", json!({}), "identity/check-limits", true) },
        c(Accounts, "IdentityInstallCard", json!({}), "identity/install-card", true),
        c(Presets, "PresetList", json!({}), "preset/list", true),
        c(Presets, "PresetGet", json!({ "name": "p" }), "preset/get", true),
        c(History, "GetAgentTranscript", json!({ "agent": "a" }), "transcript fetch", true),
        c(History, "ListConversations", json!({}), "conversations fetch", true),
        c(PtyShell, "PtyShell", json!({}), "ptyshell/create", true),
        c(PtyShell, "PtyShellInput", json!({ "shell_id": "s", "text": "ls" }), "ptyshell/input", true),
        c(PtyShell, "PtyShellResize", json!({ "shell_id": "s", "rows": 24, "cols": 80 }), "ptyshell/resize", true),
        c(PtyShell, "PtyShellRead", json!({ "shell_id": "s" }), "ptyshell/read", true),
        c(PtyShell, "PtyShellStatus", json!({ "shell_id": "s" }), "ptyshell/status", true),
        c(PtyShell, "PtyShellStop", json!({ "shell_id": "s" }), "ptyshell/stop", true),
        c(Shell, "Shell", json!({ "cmd": "ls" }), "shell/create", true),
        c(Shell, "ShellStop", json!({ "shell_id": "s" }), "shell/stop", true),
        c(Shell, "ShellInput", json!({ "shell_id": "s", "text": "y" }), "shell/input", true),
        c(Shell, "ShellStatus", json!({ "shell_id": "s" }), "shell/status", true),
        c(Ui, "UIScreenshot", json!({}), "screenshot", true),
        c(Ui, "UIRecord", json!({ "op": "start" }), "record", true),
        c(Ui, "UIClick", json!({ "selector": "#go" }), "click", false),
        c(Ui, "UIQuery", json!({ "selector": "#go" }), "query", true),
        c(Panes, "OpenEditor", json!({ "file": "/tmp/a.txt" }), "pane.open", true),
        c(Panes, "OpenMedia", json!({ "file": "/tmp/a.png" }), "pane.open", true),
        c(Panes, "OpenFiles", json!({ "path": "/tmp" }), "pane.open", true),
        c(Panes, "OpenAgent", json!({ "agent_id": "a" }), "agent open", true),
        c(Panes, "WhoAmI", json!({}), "self lookup", true),
        c(Panes, "Layout", json!({}), "Layout layout", true),
        c(Panes, "Layout", json!({ "query": "tabs" }), "Layout tabs", true),
        c(Panes, "SetActiveTab", json!({ "tab_id": "t" }), "set active tab", false),
        c(Panes, "NewTab", json!({ "name": "n" }), "new tab", false),
        c(Panes, "FocusWindow", json!({ "window_id": "w" }), "focus window", false),
        c(Panes, "RegisterDevServer", json!({ "project": "p", "port": 3000 }), "RegisterDevServer", true),
        c(Browser, "BrowserNavigate", json!({ "url": "https://example.com" }), "navigate", false),
        c(Browser, "BrowserBack", json!({}), "back", false),
        c(Browser, "BrowserForward", json!({}), "forward", false),
        c(Browser, "BrowserReload", json!({}), "reload", false),
        c(Browser, "BrowserEval", json!({ "script": "1" }), "eval", true),
        c(Browser, "BrowserWatch", json!({}), "watch", true),
        c(Browser, "BrowserFocusElement", json!({ "selector": "#a" }), "focus_element", false),
        c(Browser, "BrowserFocusInfo", json!({}), "focus_info", true),
        c(Browser, "BrowserShow", json!({ "pane": "b1" }), "Browser show", false),
        c(Browser, "BrowserHide", json!({ "pane": "b1" }), "Browser hide", false),
        c(Fleet, "FleetList", json!({}), "discovery", true),
        c(Fleet, "FleetBulkStop", json!({ "targets": ["b1"] }), "fleet bulk-stop", true),
        // This one has always had a hyphen where the others have a dash.
        Call { mark: "-", ..c(AgentsTool, "Agents", json!({ "action": "message_stats", "days": 3 }), "message stats", true) },
    ]
}

async fn run(call: &Call, srv: &StubSrv) -> Result<String> {
    let fx = Fixture::new(srv);
    let cx = fx.cx();
    match call.family {
        Family::Memory => memory::call(call.tool, &call.args, &cx).await,
        Family::GlobalMemory => global_memory::call(call.tool, &call.args, &cx).await,
        Family::Accounts => accounts::call(call.tool, &call.args, &cx).await,
        Family::Presets => presets::call(call.tool, &call.args, &cx).await,
        Family::History => history::call(call.tool, &call.args, &cx).await,
        Family::PtyShell => pty_shell::call(call.tool, &call.args, &cx).await,
        Family::Shell => shell::call(call.tool, &call.args, &cx).await,
        Family::Ui => ui::call(call.tool, &call.args, &cx).await,
        Family::Panes => panes::call(call.tool, &call.args, &cx).await,
        Family::Browser => browser::call(call.tool, &call.args, &cx).await,
        Family::Fleet => fleet::call(call.tool, &call.args, &cx).await,
        Family::AgentsTool => agents_tool::call(call.tool, &call.args, &cx).await,
    }
}

/// Srv's refusal: the call's name, the status as HTTP words it, the mark, and srv's body as it
/// came, whole and untrimmed.
#[tokio::test]
async fn a_refusal_from_srv_is_worded_as_it_always_was() {
    for call in calls() {
        let srv = stub_srv_saying("403 Forbidden", "  {\"error\": \"FORBIDDEN: not yours\"}\n".to_string());
        let err = run(&call, &srv).await.expect_err(call.tool).to_string();
        assert_eq!(err, format!("{} failed: HTTP 403 Forbidden {} {}", call.label, call.mark, "  {\"error\": \"FORBIDDEN: not yours\"}\n"), "{}", call.tool);
        // One request, to this agent's srv, with the instance key.
        let heads = srv.heads.lock().unwrap().clone();
        assert_eq!(heads.len(), 1, "{}", call.tool);
        assert!(heads[0].contains("\r\nx-authkey: key\r\n"), "{}: {}", call.tool, heads[0]);
    }
}

/// An answer that is not JSON: a call that reads the answer says it could not, and a call that
/// only needs srv's yes goes through.
#[tokio::test]
async fn an_answer_that_is_not_json_fails_only_a_call_that_reads_it() {
    for call in calls() {
        let srv = stub_srv_saying("200 OK", "not json".to_string());
        let said = run(&call, &srv).await;
        if call.reads_the_answer {
            let err = said.expect_err(call.tool).to_string();
            assert!(err.starts_with("response parse failed: error decoding response body"), "{}: {err}", call.tool);
        } else {
            assert!(said.is_ok(), "{}: {said:?}", call.tool);
        }
    }
}

/// No srv at the address: the plain transport words, not the longer ones other tools use. In three tests, each its own
/// process under nextest: a refused connection takes about a second on Windows, and one test for the whole table
/// outgrows its time limit.
async fn no_srv_says_plain_words(part: usize) {
    for call in calls().into_iter().skip(part).step_by(3) {
        let err = run(&call, &no_srv()).await.expect_err(call.tool).to_string();
        assert!(err.starts_with("request failed: error sending request"), "{}: {err}", call.tool);
        assert!(!err.contains("AgentMux"), "{}: {err}", call.tool);
    }
}

#[tokio::test]
async fn no_srv_at_all_is_a_failed_request_in_plain_words() {
    no_srv_says_plain_words(0).await;
}

#[tokio::test]
async fn no_srv_at_all_is_a_failed_request_in_plain_words_second_third() {
    no_srv_says_plain_words(1).await;
}

#[tokio::test]
async fn no_srv_at_all_is_a_failed_request_in_plain_words_last_third() {
    no_srv_says_plain_words(2).await;
}

/// Presence and Identity answers carry the deferred shared-folder line when srv says it runs without the shared folder.
#[tokio::test]
async fn a_deferred_srv_appends_its_shared_folder_warning() {
    let warning = "running without your accounts: AgentMux 0.60.20 (stable) (pid 42) holds the shared folder. Update it.";
    {
        let srv = stub_srv("200 OK", json!({ "channel": "stable", "agents": [], "shared_folder_warning": warning }));
        let fx = Fixture::new(&srv);
        let said = fx.cx().append_shared_folder_warning("{\"ok\":true}".to_string()).await;
        assert_eq!(said, format!("{{\"ok\":true}}\n\nWarning: {warning}"));
    }
    {
        let srv = stub_srv("200 OK", json!({ "channel": "stable", "agents": [] }));
        let fx = Fixture::new(&srv);
        let said = fx.cx().append_shared_folder_warning("{\"ok\":true}".to_string()).await;
        assert_eq!(said, "{\"ok\":true}");
    }
}

/// A JSON string as the refusal's body keeps its quotes, as the other tests of these tools pin.
#[tokio::test]
async fn a_refusal_whose_body_is_a_json_string_keeps_its_quotes() {
    let call = &calls()[0];
    let err = run(call, &stub_srv("500 Internal Server Error", json!("boom"))).await.unwrap_err().to_string();
    assert_eq!(err, "memory/list failed: HTTP 500 Internal Server Error — \"boom\"");
}

/// The two preset calls have no other test: what they ask srv and what they say back.
#[tokio::test]
async fn the_preset_calls_ask_what_they_did_and_say_what_srv_said() {
    for (tool, args, path) in [
        ("PresetList", json!({}), "/api/v1/agent/preset/list"),
        ("PresetGet", json!({}), "/api/v1/agent/preset/get?agent_id=tester"),
        ("PresetGet", json!({ "id": "i", "name": "p" }), "/api/v1/agent/preset/get?agent_id=tester&id=i&name=p"),
    ] {
        let srv = stub_srv("200 OK", json!({ "presets": ["a"] }));
        let fx = Fixture::new(&srv);
        let said = presets::call(tool, &args, &fx.cx()).await.unwrap();
        assert_eq!(said, "{\n  \"presets\": [\n    \"a\"\n  ]\n}", "{tool}");
        assert_eq!(srv.seen.lock().unwrap().clone(), vec![(path.to_string(), Value::Null)], "{tool}");
    }
}

/// A call srv may hold while it asks the person waits as long as the call says, not as long as
/// the client does for every other call.
#[tokio::test]
async fn a_call_with_its_own_limit_waits_longer_than_the_client_does() {
    use std::time::Duration;
    let srv = stub_srv_after(Duration::from_millis(400), "200 OK", json!({ "shell_id": "s-1" }).to_string());
    let fx = Fixture::new(&srv);
    let hasty = reqwest::Client::builder().timeout(Duration::from_millis(100)).build().unwrap();
    let cx = ToolCtx { client: &hasty, ..fx.cx() };

    let err = cx.post_as::<Value>("/api/v1/shell/create", &json!({}), "shell/create").await.unwrap_err().to_string();
    assert!(err.starts_with("request failed: "), "{err}");
    let said: Value = cx.post_as_within("/api/v1/shell/create", &json!({}), "shell/create", Duration::from_secs(10)).await.unwrap();
    assert_eq!(said, json!({ "shell_id": "s-1" }));
}

/// The `pins` read asks its own address and words srv's refusal like the other calls. It has its own test because
/// `calls()` also drives every row against a freshly closed port (`no_srv`); this read is checked against a live stub,
/// which pins the same words without another closed-port connection in that loop.
#[tokio::test]
async fn the_pins_read_asks_its_address_and_words_a_refusal() {
    let srv = stub_srv_saying("403 Forbidden", "{\"error\": \"pins: only the person\"}".to_string());
    let fx = Fixture::new(&srv);
    let err = agents_tool::call("Agents", &json!({ "action": "pins" }), &fx.cx()).await.unwrap_err().to_string();
    assert_eq!(err, "pins failed: HTTP 403 Forbidden — {\"error\": \"pins: only the person\"}");
    assert_eq!(srv.seen.lock().unwrap().first().map(|(path, _)| path.as_str()), Some("/api/v1/agent/pins"));
}

/// The two GETs whose query depends on the arguments ask the address they always did.
#[tokio::test]
async fn a_get_with_a_query_asks_the_address_it_always_did() {
    for (tool, args, address) in [
        ("Agents", json!({ "action": "message_stats" }), "/api/v1/message-stats"),
        ("Agents", json!({ "action": "message_stats", "days": 3 }), "/api/v1/message-stats?days=3"),
        ("Agents", json!({ "action": "pins" }), "/api/v1/agent/pins"),
        ("FleetList", json!({}), "/agentmux/discovery"),
        ("FleetList", json!({ "state": "working now", "limit": 5 }), "/agentmux/discovery?state=working+now&limit=5"),
    ] {
        let srv = stub_srv("200 OK", json!({}));
        let fx = Fixture::new(&srv);
        let cx = fx.cx();
        // Only the address matters here: what each tool makes of an empty answer is its own test's.
        let _ = if tool == "Agents" { agents_tool::call(tool, &args, &cx).await } else { fleet::call(tool, &args, &cx).await };
        let asked = srv.seen.lock().unwrap().first().map(|(path, _)| path.clone());
        assert_eq!(asked.as_deref(), Some(address), "{tool} {args}");
    }
}
