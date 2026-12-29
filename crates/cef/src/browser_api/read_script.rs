// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! `Browser` `eval`: a script of the agent's that only reads (docs/specs/SPEC_BROWSER_PANE_SCRIPTS_TO_DEBUG_A_PAGE_2026_12_26.md
//! §2, §4). The browser runs it in the mode that stops a script at the first thing that would change or send anything
//! (`throwOnSideEffect`), in a script world made for this one read: the script sees what is on the page and how it is laid out,
//! and not the page's variables. In that world cookies and stored values are closed, in the page and in every frame the script
//! can reach (`scripts/read_guard.js`), and no script runs while a secret field holds something.
//!
//! The browser's mode ends with the script. So nothing that could still run something comes out of it: the answer, or what the
//! script threw, is made into text in the same step, and a script that could leave something for later (`async`) isn't run.

use std::collections::HashMap;
use std::sync::{Arc, LazyLock};
use std::time::Duration;

use axum::extract::State;
use axum::http::StatusCode;
use axum::Json;
use parking_lot::Mutex;
use serde::Deserialize;
use serde_json::{json, Value};

use agentmux_common::shown_once::{looks_shown_once, may_be_shown_once};

use super::cdp::CdpSession;
use super::drawn::Drawn;
use super::page_gate::{self, PAGE_LEFT};
use super::secret::words_of;
use super::snapshot::{self, DomFacts};
use super::types::ApiResponse;
use super::whole_page;
use crate::state::AppState;

const GUARD: &str = include_str!("scripts/read_guard.js");
/// How long a script may run.
const LIMIT_MS: u32 = 2_000;
/// The longest script that is run, and the longest answer that is given, in characters.
pub(super) const MAX_SCRIPT: usize = 8_000;
const MAX_ANSWER: usize = 32_000;
/// How often a read is started again because the page changed right before it.
const TRIES: u32 = 3;
/// How long the parts of a read may take that are AgentMux's own.
#[derive(Clone, Copy)]
pub(crate) struct Limits {
    /// One look at the whole page. There is one before the script, again for each of [`TRIES`], and one after it.
    pub look: Duration,
    /// All of a read, with every try: less than the 30 seconds that the server waits for the answer.
    pub whole: Duration,
}
const LIMITS: Limits = Limits { look: Duration::from_secs(8), whole: Duration::from_secs(25) };
/// At which read of a pane, counted from the last time, the browser is asked to clean up.
const CLEAN_UP_EVERY: u32 = 20;
/// What `read_guard.js` throws when the page changed since it was prepared.
const PAGE_CHANGED: &str = "AgentMux: the page changed";

/// What an agent is told when the browser stopped its script.
const STOPPED: &str = "stopped: the script would change or send something, or the browser can't tell that it wouldn't. Nothing was changed. getElementById, closest, matches, matchMedia and timers are stopped too: use querySelector, const and let, and Browser watch for what moves";

const HAS_ASYNC: &str = "eval is refused: a reading script can't have an async function, as the browser goes on with it after the script. The word itself can be there as a name or a text, as in 'async', [async] or .async;";
/// Not which word, nor where: it may be a key.
const HOLDS_KEY: &str = "eval is refused on this page: it holds a Vault value or something that looks like a secret shown once, drawn or not; use snapshot, find or watch";
const TOO_SLOW: &str = "eval is refused on this page: AgentMux's check of the page took too long, so nothing of it is given; use snapshot, find or watch";
const NEVER_ENDED: &str = "stopped after 2 seconds: the script didn't end";
const NO_ANSWER: &str = "the script gave nothing back: a script of more than one statement needs return before its answer";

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
    run_within(state, req, LIMITS).await
}

pub(crate) async fn run_within(state: &Arc<AppState>, req: &ReadReq, limits: Limits) -> Result<Value, String> {
    if req.script.chars().count() > MAX_SCRIPT {
        return Err(format!("eval is refused: the script is longer than {MAX_SCRIPT} characters"));
    }
    if has_async(&req.script) {
        return Err(HAS_ASYNC.to_string());
    }
    let mut cdp = super::routes::open_dedicated_pane(state, &req.block_id, "eval").await?;
    let _turn = page_gate::take_turn(&req.block_id, "eval")?;
    let whole = checked_read(state, &mut cdp, req, limits.look);
    tokio::time::timeout(limits.whole, whole).await.unwrap_or_else(|_| Err(TOO_SLOW.to_string()))
}

/// The read of a pane whose turn was taken, with the checks before it and after it.
async fn checked_read(state: &Arc<AppState>, cdp: &mut CdpSession, req: &ReadReq, look: Duration) -> Result<Value, String> {
    let page = page_gate::admit(state, cdp, &req.block_id, "eval").await?;
    if clean_up_due(&req.block_id) {
        // Only makes the next reads faster: no reason to refuse this one when it fails.
        let _ = cdp.call("HeapProfiler.collectGarbage", json!({})).await;
    }
    let answer = read(cdp, &req.script, look).await?;
    page_gate::still(state, cdp, &req.block_id, "eval", &page).await?;
    let mut data = answer.into_data();
    data["frames"] = json!(super::frames::sites_of_frames(cdp).await);
    Ok(data)
}

/// The reads in each pane since its last clean-up.
static READS: LazyLock<Mutex<HashMap<String, u32>>> = LazyLock::new(Default::default);

/// Counts a read in pane `block_id`; whether the browser should clean up before it. Reads leave something behind that slows the
/// read-only mode down and goes only with the browser's own full clean-up, which can be long in coming. Measured on a page of 13,000
/// elements: 0.15 s in a new browser, 4.4 s after some 300 reads of other pages, 0.23 s after a clean-up, which took 0.1 s.
fn clean_up_due(block_id: &str) -> bool {
    let mut reads = READS.lock();
    let n = reads.entry(block_id.to_string()).or_default();
    *n += 1;
    let due = *n >= CLEAN_UP_EVERY;
    if due {
        reads.remove(block_id);
    }
    due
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
async fn read(cdp: &mut CdpSession, script: &str, look: Duration) -> Result<Answer, String> {
    for _ in 0..TRIES {
        let name = format!("agentmux{}", uuid::Uuid::new_v4().simple());
        let world = prepared_world(cdp, &name, look).await?;
        let (function, one_expression) = match function_of(cdp, world, script).await? {
            Ok(f) => f,
            Err(wrong) => return Ok(Answer::Threw(wrong)),
        };
        match answer_of(evaluate_reading(cdp, world, &in_one_step(&name, &function)).await)? {
            // Stopped, but was it the script? The check alone tells.
            Some(Answer::Stopped(why)) if why == STOPPED && !runs(cdp, world, &name).await => {
                return Err("this page couldn't be checked for a reading script; use snapshot, find or watch".to_string());
            }
            Some(Answer::Value { kind, .. }) if kind == "undefined" && !one_expression && !script.contains("return") => {
                return Ok(Answer::Stopped(NO_ANSWER.to_string()));
            }
            // Ended by the browser, but was it the script? The check alone, in half the time, tells.
            Some(Answer::Stopped(why)) if why == NEVER_ENDED && !checked_in_time(cdp, world, &name).await => return Err(TOO_SLOW.to_string()),
            Some(answer) => {
                // One that the page put there meanwhile, as `page_gate::still` asks for some of those that are drawn.
                no_secret(cdp, world, &name, look).await?;
                return Ok(answer);
            }
            None => {}
        }
    }
    Err("the page kept adding frames or filling fields while the script was started, so it wasn't run; watch still works here, or try again".to_string())
}

/// `expression` in script world `world`, stopped at the first thing that would change something, and after [`LIMIT_MS`].
async fn evaluate_reading(cdp: &mut CdpSession, world: i64, expression: &str) -> Result<Value, String> {
    evaluate_reading_for(LIMIT_MS, cdp, world, expression).await
}

async fn evaluate_reading_for(limit_ms: u32, cdp: &mut CdpSession, world: i64, expression: &str) -> Result<Value, String> {
    // Not by value: what an object does when it is read would run after the browser stopped looking. Only text is taken.
    let ask = json!({ "expression": expression, "contextId": world, "returnByValue": false, "throwOnSideEffect": true, "timeout": limit_ms });
    cdp.call("Runtime.evaluate", ask).await.map_err(|e| if page_gate::page_went(&e) { PAGE_LEFT.to_string() } else { e })
}

/// Whether the check of `read_guard.js` alone gets through the browser's read-only mode.
async fn runs(cdp: &mut CdpSession, world: i64, name: &str) -> bool {
    !matches!(answer_of(evaluate_reading(cdp, world, &in_one_step(name, "() => 1")).await), Ok(Some(Answer::Stopped(why))) if why == STOPPED)
}

/// Whether the check of `read_guard.js` alone ends in half of a script's time.
async fn checked_in_time(cdp: &mut CdpSession, world: i64, name: &str) -> bool {
    evaluate_reading_for(LIMIT_MS / 2, cdp, world, &in_one_step(name, "() => 1")).await.is_ok()
}

/// The check of `read_guard.js`, the script and the making of its answer as one step: the page can't do anything between them,
/// and the browser looks on until the answer is text. `answer` lets nothing out; should it once, what comes is left as it is.
fn in_one_step(name: &str, function: &str) -> String {
    format!("\"use strict\";\n{name}();\ntry {{ {name}.answer({function}) }} catch {{ '[\"stopped\",\"unsendable\",\"\"]' }}")
}

/// The script as a function, and whether it is one expression: that one's value, else what the script returns. The browser first
/// reads the same body in a function declaration and doesn't run it (`throw null` comes first). So no script closes the function
/// and goes on outside of it: after a declaration no comma can come, and after an arrow function in a call nothing but a comma or
/// the call's bracket. `Err` holds the browser's words on a script it can't read.
async fn function_of(cdp: &mut CdpSession, world: i64, script: &str) -> Result<Result<(String, bool), String>, String> {
    let one = script.trim_end_matches(|c: char| c == ';' || c.is_whitespace());
    let mut wrong = String::new();
    for (body, one_expression) in [(format!("return (\n{one}\n)"), true), (script.to_string(), false)] {
        let read = evaluate_reading(cdp, world, &format!("\"use strict\"; throw null; {{ function script() {{\n{body}\n}} }}")).await?;
        match syntax_error(&read) {
            None => return Ok(Ok((format!("() => {{\n{body}\n}}"), one_expression))),
            Some(said) => wrong = said,
        }
    }
    Ok(Err(wrong))
}

fn syntax_error(reply: &Value) -> Option<String> {
    let said = reply.pointer("/exceptionDetails/exception/description").and_then(Value::as_str)?;
    said.starts_with("SyntaxError").then(|| said.lines().next().unwrap_or(said).to_string())
}

/// Whether `script` can hold an async function: the browser goes on with what one answers after the script, unstopped. Its keyword
/// can't be written another way, and code from text is stopped. The word as a name or a text is told by what is right next to it.
fn has_async(script: &str) -> bool {
    let part_of_name = |c: char| c.is_alphanumeric() || c == '_' || c == '$';
    script.match_indices("async").any(|(at, word)| {
        let before = script[..at].chars().next_back();
        let after = script[at + word.len()..].chars().next();
        match (before, after) {
            (Some(b), _) if part_of_name(b) => false,
            (Some(b @ ('\'' | '"' | '`')), Some(a)) if a == b => false,
            (_, Some(a)) if part_of_name(a) => false,
            // None of these can come after the keyword: a function, a bracket or a name does, and a name can be a text or a number (`.5`).
            _ => script[at + word.len()..].trim_start().chars().next().is_some_and(|a| !matches!(a, ']' | '=' | ')' | ';' | ',' | '}' | ':')),
        }
    })
}

/// A script world of the page's document with the guard of `read_guard.js` in it, under `name`.
async fn prepared_world(cdp: &mut CdpSession, name: &str, look: Duration) -> Result<i64, String> {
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
    if let Some(why) = fields.iter().find_map(why_told_field) {
        return Err(format!(
            "eval is refused while a secret field on this page holds something ({why}): clear it if it is a field you can fill, or use snapshot, find or watch"
        ));
    }
    no_secret(cdp, id, name, look).await?;
    // Again, for functions of its own that never ran (see there).
    evaluate(cdp, id, &format!("({GUARD})({name:?}, true)")).await?;
    Ok(id)
}

/// [`why_no_script`] for a field as `read_guard.js` tells it. A dropdown in which nothing was chosen (`listed`) holds only what the
/// page wrote in it. One of expiry dates is in every card form, in whatever spelling, and says nothing of the person's.
fn why_told_field(told: &Value) -> Option<&'static str> {
    let field = DomFacts::from_described(told);
    let untouched = told.get("listed").and_then(Value::as_bool) == Some(true);
    if untouched && is_expiry(&field) {
        return None;
    }
    why_no_script(&field)
}

/// Whether all that a field is named for is a card's expiry.
fn is_expiry(field: &DomFacts) -> bool {
    use super::vault_slots as slot;
    let slots = slot::slots(field);
    slots.iter().all(|s| matches!(*s, slot::CARD_EXPIRY | slot::CARD_EXP_MONTH | slot::CARD_EXP_YEAR))
        && (!slots.is_empty() || snapshot::secret_reason(field).is_some_and(|why| why.ends_with("card expiry")))
}

/// Refuses a page that holds a secret a script could read: in the places a page shows one, drawn or not (`keys`), and wherever a
/// snapshot withholds one. The quick looks come first. A page that can't be judged, or not in time, is refused too.
async fn no_secret(cdp: &mut CdpSession, world: i64, name: &str, look: Duration) -> Result<(), String> {
    let looks = async {
        let keys = evaluate(cdp, world, &format!("{name}look.keys()")).await.map_err(left)?;
        let keys = Keys::of(&keys).ok_or("the page's text couldn't be checked for secrets")?;
        keys.refuse(None)?;
        let tree = evaluate(cdp, world, &format!("{name}look.tree()")).await.map_err(left)?;
        if whole_page::holds_secret(&tree)? {
            return Err(HOLDS_KEY.to_string());
        }
        let layout = whole_page::layout_of(cdp).await.map_err(left)?;
        keys.refuse(Some(&layout.drawn))?;
        if whole_page::snapshot_withholds(cdp, &layout).await.map_err(left)? {
            return Err(HOLDS_KEY.to_string());
        }
        Ok(())
    };
    tokio::time::timeout(look, looks).await.unwrap_or_else(|_| Err(TOO_SLOW.to_string()))
}

/// The words of the page that could be a key, from `keys` of `read_guard.js`, by where they are.
struct Keys<'a> {
    /// In code, in a box with a Copy button.
    words: Vec<&'a str>,
    /// Beside a Reveal or Show button: just text where, and as far as, it is drawn.
    beside: Vec<&'a str>,
    /// In an attribute, a read-only field or a template: never drawn text.
    held: Vec<&'a str>,
    /// In an attribute by which the page's own tests know an element: a name, unless it looks like a key.
    named: Vec<&'a str>,
    /// The Vault filled in something there.
    vault: bool,
}

impl<'a> Keys<'a> {
    fn of(told: &'a Value) -> Option<Self> {
        let list = |key: &str| told.get(key)?.as_array()?.iter().map(Value::as_str).collect::<Option<Vec<&str>>>();
        Some(Self { words: list("words")?, beside: list("beside")?, held: list("held")?, named: list("named")?, vault: told.get("vault")?.as_bool()? })
    }

    /// What isn't certainly drawn goes by the wide rule. Without `drawn`: what can be refused before the layout is known.
    fn refuse(&self, drawn: Option<&Drawn>) -> Result<(), String> {
        let why = if self.vault {
            "the Vault's"
        } else if self.held.iter().any(|w| may_be_shown_once(w)) {
            "held"
        } else if self.words.iter().chain(&self.named).any(|w| looks_shown_once(w)) {
            "shown"
        } else if drawn.is_some_and(|d| self.words.iter().any(|w| d.is_secret(w)) || self.beside.iter().any(|w| d.is_secret_beside(w))) {
            "not drawn"
        } else {
            return Ok(());
        };
        // Which kind of word, never the word.
        tracing::info!(kind = why, "[eval] refused: the page holds what looks like a secret shown once");
        Err(HOLDS_KEY.to_string())
    }
}

/// `error` of a call to the page, in the words for a page that went away when it did.
fn left(error: String) -> String {
    if page_gate::page_went(&error) { PAGE_LEFT.to_string() } else { error }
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
            [.., "csrf" | "xsrf" | "authenticity" | "antiforgery" | "form", "token"]
                | [.., "request", "verification", "token"]
                | [.., "anti", "forgery", "token"]
                | ["timestamp", "secret"]
                | ["wp", "login" | "createaccount" | "edit", "token"]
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

/// What the browser's reply to [`in_one_step`] means. `None`: the page changed before the script began, so it didn't run.
fn answer_of(reply: Result<Value, String>) -> Result<Option<Answer>, String> {
    let reply = match reply {
        Ok(r) => r,
        Err(e) if e.contains("xecution was terminated") => {
            return Ok(Some(Answer::Stopped(NEVER_ENDED.to_string())))
        }
        Err(e) => return Err(e),
    };
    // Not the script's: what it throws is caught and comes as text.
    if let Some(thrown) = reply.get("exceptionDetails") {
        let said = thrown.pointer("/exception/description").or_else(|| thrown.get("text")).and_then(Value::as_str).unwrap_or("");
        return match said {
            s if s.contains(PAGE_CHANGED) => Ok(None),
            s if s.contains("Possible side-effect in debug-evaluate") => Ok(Some(Answer::Stopped(STOPPED.to_string()))),
            _ => Err("the script couldn't be run on this page; use snapshot, find or watch".to_string()),
        };
    }
    let text = reply.pointer("/result/value").and_then(Value::as_str);
    let Some([how, what, text]) = text.and_then(|t| serde_json::from_str::<[String; 3]>(t).ok()) else {
        return Err("the script gave no answer that can be read".to_string());
    };
    Ok(Some(match (how.as_str(), what.as_str()) {
        ("value", kind) => Answer::Value { text, kind: kind.to_string() },
        ("threw", _) => Answer::Threw(text),
        ("stopped", "promise") => Answer::Stopped("a reading script can't wait for anything, and this one returned a promise: return the value itself".to_string()),
        _ => Answer::Stopped("the answer can't be sent: return text or numbers, not elements, functions or objects that hold each other".to_string()),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_for_a_pages_tests_goes_by_the_rule_for_what_is_drawn() {
        let told = |kind: &str, word: &str| {
            let mut told = json!({ "words": [], "beside": [], "held": [], "named": [], "vault": false });
            told[kind] = json!([word]);
            Keys::of(&told).unwrap().refuse(Some(&Drawn::default()))
        };
        assert_eq!(told("named", "made-up-name-of-a-button"), Ok(()));
        assert_eq!(told("named", "made_up_plain_silver_river"), Ok(()));
        assert!(told("named", "mAde-Up_0nce-4f8Zq2Lr7Vx").is_err());
        for kind in ["words", "beside", "held"] {
            assert!(told(kind, "made_up_plain_silver_river").is_err(), "{kind}");
        }
        assert!(Keys::of(&json!({ "words": [], "beside": [], "held": [], "vault": false })).is_none(), "what isn't told isn't taken for nothing");
    }

    /// The reply to a script whose answer `read_guard.js` made into this.
    fn gave(how: &str, what: &str, text: &str) -> Answer {
        let value = json!([how, what, text]).to_string();
        answer_of(Ok(json!({ "result": { "type": "string", "value": value } }))).unwrap().unwrap()
    }

    fn thrown(description: &str) -> Result<Option<Answer>, String> {
        answer_of(Ok(json!({ "result": { "type": "object" }, "exceptionDetails": { "text": "Uncaught", "exception": { "description": description } } })))
    }

    #[test]
    fn an_untouched_list_of_expiry_dates_is_no_secret_and_any_other_list_is_judged() {
        let told = |attrs: &[&str], label: &str, listed: bool| json!({ "localName": "select", "attributes": attrs, "label": label, "listed": listed });
        for (attrs, label) in [(["name", "cc-exp-month"], ""), (["name", "exp"], "MM/YY"), (["autocomplete", "cc-exp"], "Valid until"), (["name", "card_expiration"], "Expiry date")] {
            assert_eq!(why_told_field(&told(&attrs, label, true)), None, "{attrs:?} untouched");
            assert!(why_told_field(&told(&attrs, label, false)).is_some(), "{attrs:?} with one chosen");
        }
        for (attrs, label) in [(["name", "card_number"], ""), (["name", "card_number"], "MM/YY"), (["name", "exp"], "Bank account number MM/YY"), (["name", "api_key"], "Expiry date")] {
            assert!(why_told_field(&told(&attrs, label, true)).is_some(), "{attrs:?} {label}");
        }
        assert_eq!(why_told_field(&told(&["name", "row"], "", true)), None);
    }

    /// The guard tells of a field, and compares in the script's step, only what it is judged by. So neither list may lack one the
    /// other has: a field could then change in what isn't compared.
    #[test]
    fn the_guard_compares_all_that_a_field_is_judged_by() {
        use std::collections::BTreeSet;
        let code = |file: &'static str| file.split("#[cfg(test)]").next().unwrap();
        let judgement = [code(include_str!("secret.rs")), code(include_str!("vault_slots.rs")), code(include_str!("read_script.rs"))].concat();
        let mut judged: BTreeSet<&str> = judgement.split("attr(\"").skip(1).map(|rest| rest.split('"').next().unwrap()).collect();
        // `why_no_script` asks for these two by turns.
        assert!(judgement.contains(r#"for by in ["name", "id"]"#) && judgement.matches("attr(by)").count() == 1);
        // The Vault's mark is the one attribute asked for in another way.
        assert_eq!((judgement.matches(".attrs.").count(), judgement.matches(".attrs.contains_key(super::vault_fill::TAINT_ATTR)").count()), (2, 1), "the other takes one away");
        judged.insert(super::super::vault_fill::TAINT_ATTR);
        let list = GUARD.split("const JUDGED = new Set([").nth(1).and_then(|l| l.split("])").next()).expect("the guard's list");
        let compared: BTreeSet<&str> = list.split(',').map(|n| n.trim().trim_matches('"')).collect();
        assert_eq!(judged, compared);
    }

    #[test]
    fn an_answer_is_what_the_guard_made_of_it() {
        assert_eq!(gave("value", "string", "a \"b\""), Answer::Value { text: "a \"b\"".into(), kind: "string".into() });
        assert_eq!(gave("value", "object", "{\"a\":1}"), Answer::Value { text: "{\"a\":1}".into(), kind: "object".into() });
        assert_eq!(gave("threw", "", "TypeError: x is null"), Answer::Threw("TypeError: x is null".into()));
        for (what, how, said) in [("promise", "stopped", "can't wait"), ("unsendable", "stopped", "can't be sent")] {
            let Answer::Stopped(why) = gave(how, what, "") else { panic!("{what}") };
            assert!(why.contains(said), "{why}");
        }
    }

    #[test]
    fn nothing_but_the_guards_text_is_taken_for_an_answer() {
        for result in [
            json!({ "type": "object", "objectId": "1.2.3", "description": "Object" }),
            json!({ "type": "object", "value": { "a": 1 } }),
            json!({ "type": "string", "value": "made-up" }),
            json!({ "type": "string", "value": "[\"value\",\"string\"]" }),
            json!({ "type": "undefined" }),
            // Half of a pair: the guard sends none, as it can't be read here.
            json!({ "type": "string", "value": "[\"value\",\"string\",\"\\ud83d\"]" }),
        ] {
            assert!(answer_of(Ok(json!({ "result": result }))).is_err(), "{result}");
        }
        assert!(thrown("Error: made-up").is_err(), "what a script throws comes as text");
    }

    #[test]
    fn a_stopped_script_is_told_why_and_what_to_use_instead() {
        let Ok(Some(Answer::Stopped(why))) = thrown("EvalError: Possible side-effect in debug-evaluate\n    at <anonymous>:1:1") else { panic!() };
        assert!(why.contains("Nothing was changed") && why.contains("querySelector") && !why.contains("EvalError"), "{why}");
    }

    #[test]
    fn what_a_script_throws_is_told_apart_from_agentmuxs_own_words() {
        for words in ["stopped: the page's words", "Error: AgentMux: the page changed", "EvalError: Possible side-effect in debug-evaluate"] {
            assert_eq!(gave("threw", "", words).into_data(), json!({ "exception": words }));
        }
        let own = thrown("EvalError: Possible side-effect in debug-evaluate").unwrap().unwrap().into_data();
        assert_eq!(own, json!({ "stopped": STOPPED }));
    }

    #[test]
    fn a_page_that_changed_right_before_the_script_means_it_did_not_run() {
        assert_eq!(thrown("Error: AgentMux: the page changed\n    at stop"), Ok(None));
    }

    #[test]
    fn a_script_that_could_go_on_later_is_told_by_its_async() {
        for script in ["(async () => 1)()", "async function f() {}", "async  x => x", "({ async a() {} })", "({ async'a'() {} })", "({ async[k]() {} })", "({ async*a() {} })", "async/**/() => 1", "({ async\u{a0}a() {} })", "async\\u0061", "'async'; async()=>1", "({ async .5() {} })", "({ async.5() {} })", "({ async 5() {} })", "class A { async #a() {} }", "s.async.length"] {
            assert!(has_async(script), "{script}");
        }
        for script in ["document.querySelectorAll('script[async]').length", "el.hasAttribute('async')", "document.scripts[0].async", "[...document.scripts].map((s) => s.async)", "asyncLoad", "isasync ", "const { async } = el; return async", "1"] {
            assert!(!has_async(script), "{script}");
        }
    }

    #[test]
    fn a_forms_hidden_anti_forgery_token_does_not_stop_a_read_and_every_other_secret_does() {
        let field = |attrs: &[(&str, &str)]| {
            let flat: Vec<&str> = attrs.iter().flat_map(|(k, v)| [*k, *v]).collect();
            DomFacts::from_described(&json!({ "localName": "input", "attributes": flat }))
        };
        for name in ["_token", "authenticity_token", "__RequestVerificationToken", "csrf_token", "csrf-token", "csrfToken", "YII_CSRF_TOKEN", "XSRF-TOKEN", "form_token", "anti_forgery_token", "timestamp_secret", "wpLoginToken", "wpCreateaccountToken", "wpEditToken"] {
            assert_eq!(why_no_script(&field(&[("type", "hidden"), ("name", name)])), None, "{name}");
            assert_eq!(why_no_script(&field(&[("type", "HIDDEN"), ("name", name), ("id", name)])), None, "{name} as its id too");
            // One a person can type into is not the form's own.
            assert!(why_no_script(&field(&[("type", "text"), ("name", name)])).is_some_and(|w| w.contains("token") || w.contains("secret")), "{name} shown");
        }
        for name in ["access_token", "refresh_token", "api_key", "token", "client_secret", "password", "otp", "card_number", "ssn", "platform_token", "login_token", "secret", "app_secret", "wpToken", "wp_api_token"] {
            assert!(why_no_script(&field(&[("type", "hidden"), ("name", name)])).is_some(), "{name}");
        }
        for other in [("id", "api_key"), ("autocomplete", "one-time-code"), ("aria-label", "Password for the token"), (super::super::vault_fill::TAINT_ATTR, "1")] {
            assert!(why_no_script(&field(&[("type", "hidden"), ("name", "_token"), other])).is_some(), "{other:?}");
        }
        assert_eq!(why_no_script(&field(&[("name", "city")])), None);
    }

    #[test]
    fn what_the_browser_says_of_a_call_that_failed_is_passed_on() {
        assert_eq!(answer_of(Err(PAGE_LEFT.into())), Err(PAGE_LEFT.to_string()));
        assert_eq!(answer_of(Err("CDP timeout".into())), Err("CDP timeout".to_string()));
    }

    #[test]
    fn a_clean_up_is_due_at_every_twentieth_read_of_a_pane() {
        let due: Vec<u32> = (1..=45).filter(|_| clean_up_due("clean-a")).collect();
        assert_eq!(due, [20, 40]);
        assert!(!clean_up_due("clean-b"), "another pane is counted on its own");
    }

    #[test]
    fn a_script_that_did_not_end_is_told_so() {
        let Ok(Some(Answer::Stopped(why))) = answer_of(Err("CDP Runtime.evaluate error: Execution was terminated".into())) else { panic!() };
        assert!(why.contains("didn't end"), "{why}");
    }

    #[test]
    fn the_script_and_its_answer_come_after_the_check_in_the_same_step() {
        let step = in_one_step("agentmux1", "() => {\nreturn 1\n}");
        assert_eq!(step, "\"use strict\";\nagentmux1();\ntry { agentmux1.answer(() => {\nreturn 1\n}) } catch { '[\"stopped\",\"unsendable\",\"\"]' }");
        let read = |said: &str| syntax_error(&json!({ "exceptionDetails": { "exception": { "description": said } } }));
        assert_eq!(read("SyntaxError: Unexpected token ')'\n    at x"), Some("SyntaxError: Unexpected token ')'".to_string()));
        assert_eq!(syntax_error(&json!({ "exceptionDetails": { "exception": { "type": "object", "subtype": "null", "value": null } } })), None);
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
