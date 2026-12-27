// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! `Browser` `eval`: a script of the agent's that only reads (docs/specs/SPEC_BROWSER_PANE_SCRIPTS_TO_DEBUG_A_PAGE_2026_12_26.md
//! §2, §4). The browser runs it in the mode that stops a script at the first thing that would change or send anything
//! (`throwOnSideEffect`), in a script world made for this one read: the script sees what is on the page and how it is laid out,
//! and not the page's variables. In that world cookies and stored values are closed, in the page and in every frame the script
//! can reach (`scripts/read_guard.js`), and no script runs while a secret field holds something.

use std::sync::Arc;

use axum::extract::State;
use axum::http::StatusCode;
use axum::Json;
use serde::Deserialize;
use serde_json::{json, Value};

use super::cdp::CdpSession;
use super::page_gate::{self, PAGE_LEFT};
use super::secret::words_of;
use super::snapshot::{self, DomFacts};
use super::types::ApiResponse;
use crate::state::AppState;

const GUARD: &str = include_str!("scripts/read_guard.js");
/// How long a script may run.
const LIMIT_MS: u32 = 2_000;
/// The longest script that is run, and the longest answer that is given, in characters.
pub(super) const MAX_SCRIPT: usize = 8_000;
const MAX_ANSWER: usize = 32_000;
/// How often a read is started again because the page changed right before it.
const TRIES: u32 = 3;
/// What `read_guard.js` throws when the page changed since it was prepared.
const PAGE_CHANGED: &str = "AgentMux: the page changed";

/// What an agent is told when the browser stopped its script.
const STOPPED: &str = "stopped: the script would change or send something, or the browser can't tell that it wouldn't. Nothing was changed. getElementById, closest, matches, matchMedia, timers and var are stopped too: use querySelector, const and let, and Browser watch for what moves";

#[derive(Debug, Deserialize)]
pub struct ReadReq {
    pub block_id: String,
    pub script: String,
}

/// `POST /agentmux/browser/eval`: `{ text, type, cut, frames }`, `{ exception, ... }` with what the script threw, or
/// `{ stopped, ... }` with AgentMux's own words when it gave no answer for another reason.
pub async fn read_route(State(state): State<Arc<AppState>>, Json(req): Json<ReadReq>) -> (StatusCode, Json<ApiResponse<Value>>) {
    match run(&state, &req).await {
        Ok(data) => (StatusCode::OK, Json(ApiResponse::ok(data))),
        Err(e) => super::act::fail(e),
    }
}

pub(crate) async fn run(state: &Arc<AppState>, req: &ReadReq) -> Result<Value, String> {
    if req.script.chars().count() > MAX_SCRIPT {
        return Err(format!("eval is refused: the script is longer than {MAX_SCRIPT} characters"));
    }
    let mut cdp = super::routes::open_dedicated_pane(state, &req.block_id, "eval").await?;
    let _turn = page_gate::take_turn(&req.block_id, "eval")?;
    let page = page_gate::admit(state, &mut cdp, &req.block_id, "eval").await?;
    let answer = read(&mut cdp, &req.script).await?;
    page_gate::still(state, &mut cdp, &req.block_id, "eval", &page).await?;
    let mut data = answer.into_data();
    data["frames"] = json!(super::frames::sites_of_frames(&mut cdp).await);
    Ok(data)
}

/// How a script ended.
#[derive(Debug, PartialEq)]
enum Answer {
    Value { text: String, kind: String },
    /// The script's own words, or the page's.
    Threw(String),
    /// AgentMux's words: nothing of the page is in them.
    Stopped(String),
}

impl Answer {
    fn into_data(self) -> Value {
        match self {
            Answer::Value { text, kind } => {
                let (text, cut) = shown(&text);
                json!({ "text": text, "type": kind, "cut": cut })
            }
            Answer::Threw(why) => json!({ "exception": shown(&why).0 }),
            Answer::Stopped(why) => json!({ "stopped": why }),
        }
    }
}

/// `text` without the keys and tokens that say what they are, cut to [`MAX_ANSWER`]; and whether it was cut.
fn shown(text: &str) -> (String, bool) {
    // A little more than is given, so that a key at the cut is still whole when it is looked for.
    let head: String = text.chars().take(MAX_ANSWER + 4_000).collect();
    let clean = agentmux_common::redact::redact_token_shapes(&head);
    let out: String = clean.chars().take(MAX_ANSWER).collect();
    let cut = text.chars().nth(MAX_ANSWER).is_some();
    (out, cut)
}

/// Prepare a new script world and run `script` in it; again when the page changed in between.
async fn read(cdp: &mut CdpSession, script: &str) -> Result<Answer, String> {
    for _ in 0..TRIES {
        let name = format!("agentmux{}", uuid::Uuid::new_v4().simple());
        let world = prepared_world(cdp, &name).await?;
        let reply = cdp
            .call(
                "Runtime.evaluate",
                json!({
                    "expression": in_one_step(&name, script),
                    "contextId": world,
                    "returnByValue": true,
                    "throwOnSideEffect": true,
                    "timeout": LIMIT_MS,
                }),
            )
            .await;
        match answer_of(reply)? {
            // Stopped, but was it the script? The check alone tells.
            Some(Answer::Stopped(why)) if why == STOPPED && !runs(cdp, world, &name).await => {
                return Err("this page couldn't be checked for a reading script; use snapshot, find or watch".to_string());
            }
            Some(answer) => return Ok(answer),
            None => {}
        }
    }
    Err("the page kept adding frames or filling fields while the script was started, so it wasn't run; watch still works here, or try again".to_string())
}

/// Whether the check of `read_guard.js` alone gets through the browser's read-only mode.
async fn runs(cdp: &mut CdpSession, world: i64, name: &str) -> bool {
    let check = json!({ "expression": in_one_step(name, "1"), "contextId": world, "returnByValue": true, "throwOnSideEffect": true, "timeout": LIMIT_MS });
    !matches!(answer_of(cdp.call("Runtime.evaluate", check).await), Ok(Some(Answer::Stopped(why))) if why == STOPPED)
}

/// The check of `read_guard.js` and the script as one step: the page can't do anything between them. The script has a block of
/// its own, as declaring a name for the whole world counts as a change.
fn in_one_step(name: &str, script: &str) -> String {
    format!("\"use strict\";\n{name}();\n{{{script}\n}}")
}

/// A script world of the page's document with the guard of `read_guard.js` in it, under `name`.
async fn prepared_world(cdp: &mut CdpSession, name: &str) -> Result<i64, String> {
    let tree = cdp.call("Page.getFrameTree", json!({})).await?;
    let frame = tree.pointer("/frameTree/frame/id").and_then(Value::as_str).ok_or("the page has no main frame")?;
    let world = cdp.call("Page.createIsolatedWorld", json!({ "frameId": frame, "worldName": name })).await?;
    let id = world.get("executionContextId").and_then(Value::as_i64).ok_or("the page gave no script world")?;
    let guard = evaluate(cdp, id, &format!("({GUARD})({name:?})")).await?;
    if guard.get("many").and_then(Value::as_bool) != Some(false) {
        return Err("eval is refused on this page: too many of its fields hold something to check each".to_string());
    }
    if guard.get("unknown").and_then(Value::as_bool) != Some(false) {
        return Err("eval is refused on this page: it holds an embedded file that can't be checked; use snapshot, find or watch".to_string());
    }
    let fields = guard.get("fields").and_then(Value::as_array).ok_or("the page's fields couldn't be checked")?;
    if let Some(why) = fields.iter().map(DomFacts::from_described).find_map(|f| why_no_script(&f)) {
        return Err(format!(
            "eval is refused while a secret field on this page holds something ({why}): clear it if it is a field you can fill, or use snapshot, find or watch"
        ));
    }
    evaluate(cdp, id, &format!("{name}.allow()")).await?;
    Ok(id)
}

/// Why no script runs while this field holds something: what [`snapshot::secret_reason`] says of it. A form's hidden anti-forgery
/// token is named like a key, is in most forms, and nobody can clear it: its name and id count for nothing here.
fn why_no_script(field: &DomFacts) -> Option<&'static str> {
    let mut field = field.clone();
    if field.local_name == "input" && field.attr("type").eq_ignore_ascii_case("hidden") {
        for by in ["name", "id"] {
            if is_anti_forgery(field.attr(by)) {
                field.attrs.remove(by);
            }
        }
    }
    snapshot::secret_reason(&field)
}

/// Whether `name` is one that web frameworks give their anti-forgery token. Only these: any other token may be a key.
fn is_anti_forgery(name: &str) -> bool {
    let words = words_of(name);
    let words: Vec<&str> = words.iter().map(String::as_str).collect();
    name == "_token"
        || matches!(
            words.as_slice(),
            [.., "csrf" | "xsrf" | "authenticity" | "antiforgery" | "form", "token"] | [.., "request", "verification", "token"] | [.., "anti", "forgery", "token"]
        )
}

/// The value of AgentMux's own expression in script world `world`.
async fn evaluate(cdp: &mut CdpSession, world: i64, expression: &str) -> Result<Value, String> {
    let reply = cdp.call("Runtime.evaluate", json!({ "expression": expression, "contextId": world, "returnByValue": true })).await?;
    if reply.get("exceptionDetails").is_some() {
        return Err("the page couldn't be prepared for a reading script; use snapshot, find or watch".to_string());
    }
    Ok(reply.pointer("/result/value").cloned().unwrap_or(Value::Null))
}

/// What the browser's reply to the script means. `None`: the page changed before the script began, so it didn't run.
fn answer_of(reply: Result<Value, String>) -> Result<Option<Answer>, String> {
    let reply = match reply {
        Ok(r) => r,
        Err(e) if page_gate::page_went(&e) => return Err(PAGE_LEFT.to_string()),
        Err(e) if e.contains("reference chain is too long") || e.contains("couldn't be returned by value") => {
            return Ok(Some(Answer::Stopped("the answer can't be sent: return text or numbers, not elements, functions or objects that hold each other".to_string())))
        }
        Err(e) if e.contains("xecution was terminated") => {
            return Ok(Some(Answer::Stopped(format!("stopped after {} seconds: the script didn't end", LIMIT_MS / 1000))))
        }
        Err(e) => return Err(e),
    };
    if let Some(thrown) = reply.get("exceptionDetails") {
        let said = thrown.pointer("/exception/description").or_else(|| thrown.get("text")).and_then(Value::as_str).unwrap_or("the script failed");
        if said.contains(PAGE_CHANGED) {
            return Ok(None);
        }
        return Ok(Some(match said {
            s if s.contains("Possible side-effect in debug-evaluate") => Answer::Stopped(STOPPED.to_string()),
            s => Answer::Threw(s.to_string()),
        }));
    }
    let result = reply.get("result").cloned().unwrap_or_default();
    let kind = result.get("subtype").or_else(|| result.get("type")).and_then(Value::as_str).unwrap_or("undefined").to_string();
    if kind == "promise" {
        return Ok(Some(Answer::Stopped("a reading script can't wait for anything, and this one returned a promise: return the value itself".to_string())));
    }
    let text = match (result.get("value"), result.get("unserializableValue").and_then(Value::as_str)) {
        (_, Some(n)) => n.to_string(),
        (Some(Value::String(s)), _) => s.clone(),
        (Some(v), _) => v.to_string(),
        (None, None) => kind.clone(),
    };
    Ok(Some(Answer::Value { text, kind }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn value(result: Value) -> Answer {
        answer_of(Ok(json!({ "result": result }))).unwrap().unwrap()
    }

    fn threw(description: &str) -> Option<Answer> {
        answer_of(Ok(json!({ "result": { "type": "object" }, "exceptionDetails": { "text": "Uncaught", "exception": { "description": description } } }))).unwrap()
    }

    #[test]
    fn a_text_comes_back_as_it_is_and_anything_else_as_json() {
        assert_eq!(value(json!({ "type": "string", "value": "a \"b\"" })), Answer::Value { text: "a \"b\"".into(), kind: "string".into() });
        assert_eq!(value(json!({ "type": "object", "value": { "a": [1, 2] } })), Answer::Value { text: "{\"a\":[1,2]}".into(), kind: "object".into() });
        assert_eq!(value(json!({ "type": "object", "subtype": "null", "value": null })), Answer::Value { text: "null".into(), kind: "null".into() });
        assert_eq!(value(json!({ "type": "undefined" })), Answer::Value { text: "undefined".into(), kind: "undefined".into() });
        assert_eq!(value(json!({ "type": "number", "unserializableValue": "NaN" })), Answer::Value { text: "NaN".into(), kind: "number".into() });
    }

    #[test]
    fn a_stopped_script_is_told_why_and_what_to_use_instead() {
        let Some(Answer::Stopped(why)) = threw("EvalError: Possible side-effect in debug-evaluate\n    at <anonymous>:1:1") else { panic!() };
        assert!(why.contains("Nothing was changed") && why.contains("querySelector") && !why.contains("EvalError"), "{why}");
        let Some(Answer::Threw(why)) = threw("TypeError: x is null") else { panic!() };
        assert_eq!(why, "TypeError: x is null");
        let Answer::Stopped(why) = value(json!({ "type": "object", "subtype": "promise", "value": {} })) else { panic!() };
        assert!(why.contains("can't wait"), "{why}");
    }

    #[test]
    fn what_a_script_throws_is_told_apart_from_agentmuxs_own_words() {
        let words = "stopped: the page's words";
        assert_eq!(threw(words).unwrap().into_data(), json!({ "exception": words }));
        let own = threw("EvalError: Possible side-effect in debug-evaluate").unwrap().into_data();
        assert_eq!(own, json!({ "stopped": STOPPED }));
    }

    #[test]
    fn a_page_that_changed_right_before_the_script_means_it_did_not_run() {
        assert_eq!(threw("Error: AgentMux: the page changed\n    at stop"), None);
    }

    #[test]
    fn a_forms_hidden_anti_forgery_token_does_not_stop_a_read_and_every_other_secret_does() {
        let field = |attrs: &[(&str, &str)]| {
            let flat: Vec<&str> = attrs.iter().flat_map(|(k, v)| [*k, *v]).collect();
            DomFacts::from_described(&json!({ "localName": "input", "attributes": flat }))
        };
        for name in ["_token", "authenticity_token", "__RequestVerificationToken", "csrf_token", "csrf-token", "csrfToken", "YII_CSRF_TOKEN", "XSRF-TOKEN", "form_token", "anti_forgery_token"] {
            assert_eq!(why_no_script(&field(&[("type", "hidden"), ("name", name)])), None, "{name}");
            assert_eq!(why_no_script(&field(&[("type", "HIDDEN"), ("name", name), ("id", name)])), None, "{name} as its id too");
            // One a person can type into is not the form's own.
            assert!(why_no_script(&field(&[("type", "text"), ("name", name)])).is_some_and(|w| w.contains("token")), "{name} shown");
        }
        for name in ["access_token", "refresh_token", "api_key", "token", "client_secret", "password", "otp", "card_number", "ssn", "platform_token"] {
            assert!(why_no_script(&field(&[("type", "hidden"), ("name", name)])).is_some(), "{name}");
        }
        for other in [("id", "api_key"), ("autocomplete", "one-time-code"), ("aria-label", "Password for the token"), (super::super::vault_fill::TAINT_ATTR, "1")] {
            assert!(why_no_script(&field(&[("type", "hidden"), ("name", "_token"), other])).is_some(), "{other:?}");
        }
        assert_eq!(why_no_script(&field(&[("name", "city")])), None);
    }

    #[test]
    fn a_page_that_was_left_has_no_answer() {
        for e in ["CDP Runtime.evaluate error: Inspected target navigated or closed", "CDP Runtime.evaluate error: Cannot find context with specified id"] {
            assert_eq!(answer_of(Err(e.into())), Err(PAGE_LEFT.to_string()));
        }
        assert_eq!(answer_of(Err("CDP timeout".into())), Err("CDP timeout".to_string()));
    }

    #[test]
    fn a_script_that_did_not_end_or_whose_answer_cannot_be_sent_is_told_so() {
        for (e, said) in [("CDP Runtime.evaluate error: Execution was terminated", "didn't end"), ("CDP Runtime.evaluate error: Object couldn't be returned by value", "can't be sent")] {
            let Ok(Some(Answer::Stopped(why))) = answer_of(Err(e.into())) else { panic!("{e}") };
            assert!(why.contains(said), "{why}");
        }
    }

    #[test]
    fn the_script_comes_after_the_check_in_a_block_of_its_own() {
        assert_eq!(in_one_step("agentmux1", "const a = 1; a // last"), "\"use strict\";\nagentmux1();\n{const a = 1; a // last\n}");
    }

    #[test]
    fn a_long_answer_is_cut_and_a_key_in_it_is_left_out_also_at_the_cut() {
        assert_eq!(shown("short"), ("short".to_string(), false));
        let (text, cut) = shown(&"é".repeat(MAX_ANSWER + 1));
        assert!(cut && text.chars().count() == MAX_ANSWER);
        let key = format!("ghp_{}", "a1B2".repeat(9));
        let (text, _) = shown(&format!("{} {key}", "x".repeat(MAX_ANSWER - 10)));
        assert!(!text.contains("ghp_"), "{}", &text[MAX_ANSWER - 20..]);
        assert!(!shown(&format!("token {key} end")).0.contains(&key));
    }
}
