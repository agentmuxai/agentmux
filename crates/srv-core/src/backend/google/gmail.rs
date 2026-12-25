// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
//! The `Gmail` tool's read actions (G3), named after Google's Gmail MCP tools
//! (SPEC_GOOGLE_CONNECTORS_GMAIL_CALENDAR_DRIVE_2026_10_14.md §5):
//! `search_threads`, `get_thread`, `list_labels`.
//!
//! As with Calendar and Drive, each action is a [`plan`] (the request, from
//! the agent's arguments) and a [`shape`] (Google's answer, trimmed and
//! capped); neither touches the network or a token. Google's thread search
//! answers with ids and a snippet only, so `search_threads` takes one more
//! request per thread shown ([`summary_plan`]) for who wrote it, the subject
//! and the date. Mail is written by other people: every text that comes back
//! is cut to a length and the tool marks it untrusted (D6).

use base64::Engine as _;
use serde::Deserialize;
use serde_json::{json, Map, Value};

use agentmux_common::pii_mask;

use super::gmail_sender::{raw_headers, search_check, sender_check, RAW_THREAD_CHARS};
use super::{clip, GoogleRequest, SCOPE_PREFIX};

const API: &str = "https://gmail.googleapis.com/gmail/v1/users/me";

/// The read actions, in the order the tool lists them.
pub const READ_ACTIONS: [&str; 3] = ["search_threads", "get_thread", "list_labels"];

const DEFAULT_RESULTS: u32 = 10;
const MAX_RESULTS: u32 = 25;
/// Threads of a search that get a subject and sender (one request each).
pub const SUMMARIZED: usize = 10;
/// A message's text, a thread's messages and the text of a whole thread are cut to these.
const BODY_CHARS: usize = 20_000;
const MESSAGES: usize = 30;
const THREAD_CHARS: usize = 120_000;
const SNIPPET_CHARS: usize = 300;
const ADDRESS_CHARS: usize = 300;
const ATTACHMENTS: usize = 20;
/// Stored text parts one `get_thread` fetches, and the longest one it takes (base64 characters).
pub const EXTERNAL_PARTS: usize = 10;
pub const EXTERNAL_PART_CHARS: usize = 3_000_000;

/// The arguments the read actions take. Unknown fields are ignored.
#[derive(Debug, Default, Clone, Deserialize)]
pub struct GmailArgs {
    /// `search_threads`: Gmail's own search syntax (`from:alice newer_than:7d`).
    #[serde(default)]
    pub query: Option<String>,
    /// `search_threads`: only threads with this label id (from `list_labels`).
    #[serde(default)]
    pub label_id: Option<String>,
    /// `get_thread`: a thread id from `search_threads`.
    #[serde(default)]
    pub thread_id: Option<String>,
    /// `get_thread`: `raw` adds each message's header lines as they came.
    #[serde(default)]
    pub headers: Option<String>,
    #[serde(default)]
    pub max_results: Option<u32>,
    #[serde(default)]
    pub page_token: Option<String>,
    /// `create_draft`, `update_draft`: the recipients, the subject and the text of the mail.
    #[serde(default)]
    pub to: Option<Vec<String>>,
    #[serde(default)]
    pub cc: Option<Vec<String>>,
    #[serde(default)]
    pub bcc: Option<Vec<String>>,
    #[serde(default)]
    pub subject: Option<String>,
    #[serde(default)]
    pub body: Option<String>,
    /// `update_draft`, `send_draft`: a draft id from `create_draft`.
    #[serde(default)]
    pub draft_id: Option<String>,
    /// `update_draft`: after a refusal because the draft changed, the `draft_version` that answer gave.
    #[serde(default)]
    pub draft_version: Option<String>,
    /// `label_thread`: label ids (from `list_labels`) to put on the thread and to take off it.
    #[serde(default)]
    pub add_label_ids: Option<Vec<String>>,
    #[serde(default)]
    pub remove_label_ids: Option<Vec<String>>,
}

/// The scopes an action can run with: any one is enough. Only `gmail.readonly` is asked for
/// here, but an account connected with a wider Gmail scope still works.
pub fn needs(_action: &str) -> &'static [&'static str] {
    &["gmail.readonly", "gmail.modify", "gmail.metadata"]
}

/// Google's full-mail scope, which every Gmail action accepts. AgentMux never asks for it, but an
/// account connected with it elsewhere has it.
const FULL_MAIL: &str = "https://mail.google.com/";

/// Whether `granted` (full scope URLs, or bare names) has the Gmail scope `name` (`gmail.readonly`,
/// ...), or the full-mail scope that covers them all.
pub(super) fn has_scope(granted: &[String], name: &str) -> bool {
    granted.iter().any(|g| g == FULL_MAIL || g.strip_prefix(SCOPE_PREFIX).unwrap_or(g) == name)
}

/// Whether `granted` (full scope URLs, or bare names) covers `action`. `gmail.metadata` can't
/// search or read bodies, so it covers `list_labels` alone.
pub fn granted_for(action: &str, granted: &[String]) -> bool {
    match action {
        "list_labels" => needs(action).iter().any(|n| has_scope(granted, n)),
        _ => has_scope(granted, "gmail.readonly") || has_scope(granted, "gmail.modify"),
    }
}

/// An id in a URL path: Gmail's are hex, but accept letters, digits, `-` and `_`.
pub(super) fn id_arg(name: &str, v: Option<&str>) -> Result<String, String> {
    let id = v.map(str::trim).unwrap_or("");
    if id.is_empty() {
        return Err(format!("this action needs {name}: one from search_threads"));
    }
    if id.len() > 64 || !id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_') {
        return Err(format!("\"{}\" isn't a Gmail id", clip(id, 40)));
    }
    Ok(id.to_string())
}

pub(super) fn url_of(tail: &[&str]) -> Result<String, String> {
    let mut url = url::Url::parse(API).map_err(|e| e.to_string())?;
    url.path_segments_mut().map_err(|_| "bad Gmail API URL".to_string())?.extend(tail);
    Ok(url.to_string())
}

pub(super) fn get(url: String, query: Vec<(&'static str, String)>) -> GoogleRequest {
    GoogleRequest { method: reqwest::Method::GET, url, query, body: None, text: false }
}

/// The request to Google for a read action.
pub fn plan(action: &str, args: &GmailArgs) -> Result<GoogleRequest, String> {
    match action {
        "search_threads" => {
            let mut q = vec![("maxResults", args.max_results.unwrap_or(DEFAULT_RESULTS).clamp(1, MAX_RESULTS).to_string())];
            if let Some(text) = args.query.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                q.push(("q", clip(text, 500)));
            }
            if let Some(l) = args.label_id.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                q.push(("labelIds", clip(l, 100)));
            }
            if let Some(t) = args.page_token.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                q.push(("pageToken", t.to_string()));
            }
            Ok(get(url_of(&["threads"])?, q))
        }
        "get_thread" => {
            raw_headers_arg(args)?;
            Ok(get(url_of(&["threads", &id_arg("thread_id", args.thread_id.as_deref())?])?, vec![("format", "full".to_string())]))
        }
        "list_labels" => Ok(get(url_of(&["labels"])?, Vec::new())),
        other => Err(format!("Gmail has no action \"{other}\"; one of {}", READ_ACTIONS.join(", "))),
    }
}

/// Whether `get_thread` is asked for the raw header lines (`headers: "raw"`); any other word is refused.
pub fn raw_headers_arg(args: &GmailArgs) -> Result<bool, String> {
    match args.headers.as_deref().map(str::trim).filter(|h| !h.is_empty()) {
        None => Ok(false),
        Some(h) if h.eq_ignore_ascii_case("raw") => Ok(true),
        Some(h) => Err(format!("headers can only be \"raw\", not \"{}\"", clip(h, 20))),
    }
}

/// The request for a found thread's headers, for the line `search_threads` shows: who wrote it, the
/// subject and date, and what its sender check reads (Google's verdicts, the Reply-To), in the same call.
pub fn summary_plan(thread_id: &str) -> Result<GoogleRequest, String> {
    let id = id_arg("thread_id", Some(thread_id))?;
    let mut q = vec![("format", "metadata".to_string())];
    for h in ["From", "Subject", "Date", "Authentication-Results", "Reply-To"] {
        q.push(("metadataHeaders", h.to_string()));
    }
    Ok(get(url_of(&["threads", &id])?, q))
}

pub(super) fn s<'a>(v: &'a Value, ptr: &str) -> &'a str {
    v.pointer(ptr).and_then(Value::as_str).unwrap_or("")
}

/// A header's value (names compare case-insensitively), or empty.
pub(super) fn header<'a>(payload: &'a Value, name: &str) -> &'a str {
    payload
        .get("headers")
        .and_then(Value::as_array)
        .and_then(|h| h.iter().find(|h| s(h, "/name").eq_ignore_ascii_case(name)))
        .map(|h| s(h, "/value"))
        .unwrap_or("")
}

/// Header values hold what the sender typed: one line, cut.
pub(super) fn line(v: &str, max: usize) -> String {
    clip(&v.split_whitespace().collect::<Vec<_>>().join(" "), max)
}

/// Whether a subject or snippet talks about a code at all. Mail often says just "your code", which names none of the
/// labels `pii_mask` knows, so a 4-8 digit number in such a text is a sign-in code until proven otherwise (wish#85).
fn names_a_code(text: &str) -> bool {
    static CODE_WORD: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    let re = CODE_WORD.get_or_init(|| {
        regex::Regex::new(r"(?i)\b(code|passcode|otp|verification|verify|sign[ -]?in|log[ -]?in|2fa|one[ -]?time)\b").expect("a valid pattern")
    });
    re.is_match(text)
}

/// A subject or snippet with a sign-in code hidden: the shared `pii_mask` rule first (the digits after "verification
/// code", "login code", "one-time code" and the like), then — because a mail often says only "your code is 123456" —
/// a 4-8 digit number, or two groups such as `123-456`, anywhere in text that talks about a code. Only the search
/// result's subject and snippet go through this; a mail's body is the mail's own text.
pub fn mask_codes(text: &str) -> String {
    let masked = pii_mask::mask_text(text);
    if !names_a_code(&masked) {
        return masked;
    }
    static DIGITS: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    let re = DIGITS.get_or_init(|| regex::Regex::new(r"\b\d{4,8}\b|\b\d{3,4}[ -]\d{3,4}\b").expect("a valid pattern"));
    re.replace_all(&masked, pii_mask::CODE).into_owned()
}

/// `search_threads`' answer: Google's list and, for the first [`SUMMARIZED`] threads, what
/// [`summary_plan`] found (`summaries[i]` is the answer for thread `i`, null when it failed).
pub fn shape_search(list: &Value, summaries: &[Value]) -> Value {
    let threads: Vec<Value> = list
        .get("threads")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .enumerate()
                .map(|(i, t)| {
                    let mut m = Map::new();
                    m.insert("id".into(), json!(s(t, "/id")));
                    let snippet = s(t, "/snippet");
                    if !snippet.is_empty() {
                        m.insert("snippet".into(), json!(line(&mask_codes(snippet), SNIPPET_CHARS)));
                    }
                    if let Some(sum) = summaries.get(i).filter(|v| !v.is_null()) {
                        let msgs = sum.get("messages").and_then(Value::as_array).cloned().unwrap_or_default();
                        if let Some(first) = msgs.first() {
                            let p = first.get("payload").unwrap_or(&Value::Null);
                            m.insert("subject".into(), json!(line(&mask_codes(header(p, "Subject")), ADDRESS_CHARS)));
                            m.insert("from".into(), json!(line(header(p, "From"), ADDRESS_CHARS)));
                        }
                        if let Some(last) = msgs.last() {
                            let p = last.get("payload").unwrap_or(&Value::Null);
                            m.insert("last_date".into(), json!(line(header(p, "Date"), 60)));
                            m.insert("sender_check".into(), search_check(p, &label_ids(last)));
                        }
                        m.insert("messages".into(), json!(msgs.len()));
                    }
                    Value::Object(m)
                })
                .collect()
        })
        .unwrap_or_default();
    let mut out = Map::new();
    out.insert("threads".into(), json!(threads));
    let next = s(list, "/nextPageToken");
    if !next.is_empty() {
        out.insert("next_page_token".into(), json!(next));
    }
    Value::Object(out)
}

/// A readable text part (not a file) whose text Gmail keeps outside the message, as an
/// `attachmentId`, instead of in `body.data`: a long mail can be stored this way.
fn is_external_text(part: &Value) -> bool {
    part.get("filename").and_then(Value::as_str).is_none_or(str::is_empty)
        && matches!(s(part, "/mimeType"), "text/plain" | "text/html")
        && s(part, "/body/data").is_empty()
        && !s(part, "/body/attachmentId").is_empty()
}

/// The messages of a thread its answer shows: the newest [`MESSAGES`], in Google's order (oldest first).
fn shown_messages(thread: &Value) -> &[Value] {
    let all = thread.get("messages").and_then(Value::as_array).map(Vec::as_slice).unwrap_or_default();
    &all[all.len().saturating_sub(MESSAGES)..]
}

/// The `(message id, attachment id)` of every readable text part of the shown messages of `thread` whose text
/// must be fetched separately: the newest messages' first, at most [`EXTERNAL_PARTS`].
pub fn external_text_parts(thread: &Value) -> Vec<(String, String)> {
    fn walk(part: &Value, mid: &str, out: &mut Vec<(String, String)>) {
        if out.len() < EXTERNAL_PARTS && is_external_text(part) {
            out.push((mid.to_string(), s(part, "/body/attachmentId").to_string()));
        }
        for p in part.get("parts").and_then(Value::as_array).into_iter().flatten() {
            walk(p, mid, out);
        }
    }
    let mut out = Vec::new();
    for m in shown_messages(thread).iter().rev() {
        walk(m.get("payload").unwrap_or(&Value::Null), s(m, "/id"), &mut out);
    }
    out
}

/// The request for one stored text part.
pub fn part_plan(message_id: &str, attachment_id: &str) -> Result<GoogleRequest, String> {
    let m = id_arg("message id", Some(message_id))?;
    // An attachment id is long and URL-safe base64-ish; it is a path segment, so no `/` or `..`.
    if attachment_id.is_empty() || attachment_id.len() > 2048 || !attachment_id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_') {
        return Err("not an attachment id".to_string());
    }
    Ok(get(url_of(&["messages", &m, "attachments", attachment_id])?, Vec::new()))
}

/// Put the fetched text (`parts`: attachment id to the part's base64url data) into the thread's
/// parts that name it.
pub fn fill_external(thread: &mut Value, parts: &std::collections::HashMap<String, String>) {
    fn walk(part: &mut Value, parts: &std::collections::HashMap<String, String>) {
        if is_external_text(part) {
            if let Some(data) = parts.get(s(part, "/body/attachmentId")).cloned() {
                part["body"]["data"] = json!(data);
            }
        }
        if let Some(children) = part.get_mut("parts").and_then(Value::as_array_mut) {
            for p in children {
                walk(p, parts);
            }
        }
    }
    for m in thread.get_mut("messages").and_then(Value::as_array_mut).into_iter().flatten() {
        if let Some(p) = m.get_mut("payload") {
            walk(p, parts);
        }
    }
}

/// Whether a text part of `payload` is still stored outside it (it could not be fetched, or was
/// too large to).
pub(super) fn has_unloaded_text(payload: &Value) -> bool {
    is_external_text(payload) || payload.get("parts").and_then(Value::as_array).is_some_and(|ps| ps.iter().any(has_unloaded_text))
}

/// The charset a part's `Content-Type` header declares (`text/plain; charset="ISO-8859-1"`), if any.
fn charset_of(part: &Value) -> Option<String> {
    let ct = header(part, "Content-Type").to_ascii_lowercase();
    let after = ct.split("charset=").nth(1)?;
    let name = after.split(';').next()?.trim().trim_matches('"').trim_matches('\'');
    (!name.is_empty()).then(|| name.to_string())
}

/// Gmail's text parts are base64url; decode one in the charset its part declares (UTF-8 when none is
/// declared or the name is unknown), replacing what doesn't decode.
fn decode(data: &str, charset: Option<&str>) -> String {
    let Ok(bytes) = base64::engine::general_purpose::URL_SAFE_NO_PAD.decode(data.trim_end_matches('=')) else {
        return String::new();
    };
    let enc = charset.and_then(|c| encoding_rs::Encoding::for_label(c.as_bytes())).unwrap_or(encoding_rs::UTF_8);
    enc.decode(&bytes).0.into_owned()
}

/// HTML as plain text: tags dropped, the common entities decoded, `script` and `style` removed.
/// One pass over the text, whatever the mail holds: the lowercase copy is made once (ASCII
/// lowercasing keeps every byte offset), and a `script` or `style` with no end swallows the rest,
/// as a browser reads it.
fn html_text(html: &str) -> String {
    let lower = html.to_ascii_lowercase();
    let mut out = String::with_capacity(html.len() / 2);
    let mut at = 0;
    while let Some(rel) = html[at..].find('<') {
        let open = at + rel;
        out.push_str(&html[at..open]);
        let tag = &lower[open + 1..];
        if let Some(name) = ["script", "style"].into_iter().find(|n| tag.starts_with(n)) {
            let Some(end) = lower[open..].find(&format!("</{name}")) else {
                return finish_text(out);
            };
            let closing = open + end;
            at = html[closing..].find('>').map_or(html.len(), |i| closing + i + 1);
            continue;
        }
        let block = ["br", "p", "/p", "div", "/div", "li", "tr"].iter().any(|t| tag.starts_with(t));
        if block {
            out.push('\n');
        }
        at = html[open..].find('>').map_or(html.len(), |i| open + i + 1);
    }
    out.push_str(&html[at..]);
    finish_text(out)
}

fn finish_text(text: String) -> String {
    text.replace("&nbsp;", " ").replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&#39;", "'").replace("&amp;", "&")
}

/// The decoded text of every readable part of `payload` of type `mime`, in order (files are not).
pub(super) fn text_of_mime(payload: &Value, mime: &str) -> Vec<String> {
    fn collect(part: &Value, mime: &str, out: &mut Vec<String>) {
        if part.get("filename").and_then(Value::as_str).is_some_and(|f| !f.is_empty()) {
            return;
        }
        if s(part, "/mimeType") == mime {
            let data = s(part, "/body/data");
            if !data.is_empty() {
                out.push(decode(data, charset_of(part).as_deref()));
            }
        }
        if let Some(parts) = part.get("parts").and_then(Value::as_array) {
            for p in parts {
                collect(p, mime, out);
            }
        }
    }
    let mut out = Vec::new();
    collect(payload, mime, &mut out);
    out
}

/// The message's readable text: its `text/plain` parts, else its `text/html` parts as text.
pub(super) fn body_text(payload: &Value) -> String {
    let plain = text_of_mime(payload, "text/plain");
    if !plain.is_empty() {
        return plain.join("\n");
    }
    html_alternative(payload)
}

/// The message's `text/html` parts as text (empty when it has none).
pub(super) fn html_alternative(payload: &Value) -> String {
    html_text(&text_of_mime(payload, "text/html").join("\n"))
}

/// Blank lines collapsed to one and the ends trimmed.
pub(super) fn tidy(text: &str) -> String {
    let mut out = String::new();
    let mut blank = 0;
    for l in text.replace('\r', "").lines() {
        if l.trim().is_empty() {
            blank += 1;
            if blank > 1 {
                continue;
            }
        } else {
            blank = 0;
        }
        out.push_str(l.trim_end());
        out.push('\n');
    }
    out.trim().to_string()
}

/// A message's attachments: name, type and size. Their bytes are not fetched.
pub(super) fn attachments(payload: &Value) -> Vec<Value> {
    fn walk(part: &Value, out: &mut Vec<Value>) {
        let name = s(part, "/filename");
        if !name.is_empty() && out.len() < ATTACHMENTS {
            out.push(json!({ "filename": line(name, 200), "mime_type": s(part, "/mimeType"), "size": part.pointer("/body/size").and_then(Value::as_u64).unwrap_or(0) }));
        }
        if let Some(parts) = part.get("parts").and_then(Value::as_array) {
            for p in parts {
                walk(p, out);
            }
        }
    }
    let mut out = Vec::new();
    walk(payload, &mut out);
    out
}

/// A message's label ids.
fn label_ids(m: &Value) -> Vec<&str> {
    m.get("labelIds").and_then(Value::as_array).map(|l| l.iter().filter_map(Value::as_str).collect()).unwrap_or_default()
}

/// One message of a thread. `raw` is what is left of the raw header budget when the headers were asked for.
fn shape_message(m: &Value, budget: &mut usize, raw: Option<&mut usize>) -> Value {
    let p = m.get("payload").unwrap_or(&Value::Null);
    let mut out = Map::new();
    out.insert("id".into(), json!(s(m, "/id")));
    for (h, k) in [("From", "from"), ("To", "to"), ("Cc", "cc"), ("Subject", "subject"), ("Date", "date")] {
        let v = header(p, h);
        if !v.is_empty() {
            // A sign-in code is most often written in the subject (and in a search result's snippet); the other headers
            // carry addresses and dates. See `search_threads`' answer for the same rule.
            let shown = if h == "Subject" { mask_codes(v) } else { v.to_string() };
            out.insert(k.into(), json!(line(&shown, ADDRESS_CHARS)));
        }
    }
    if let Some(l) = m.get("labelIds").and_then(Value::as_array) {
        out.insert("labels".into(), json!(l.iter().filter_map(Value::as_str).collect::<Vec<_>>()));
    }
    out.insert("sender_check".into(), sender_check(p, &label_ids(m)));
    if let Some(raw_budget) = raw {
        out.insert("raw_headers".into(), raw_headers(p, raw_budget));
    }
    let text = tidy(&body_text(p));
    let room = BODY_CHARS.min(*budget);
    let shown = clip(&text, room);
    *budget = budget.saturating_sub(shown.chars().count());
    // `clip` adds an ellipsis, so a text one character over the room is as long as it was.
    if text.chars().count() > room {
        out.insert("body_cut".into(), json!(true));
    }
    out.insert("body".into(), json!(shown));
    let files = attachments(p);
    if !files.is_empty() {
        out.insert("attachments".into(), json!(files));
    }
    if has_unloaded_text(p) {
        out.insert("body_note".into(), json!("part of this mail's text is stored outside the message and was not loaded (too large, or Google did not return it)"));
    }
    Value::Object(out)
}

/// A thread's answer: each message with its text and sender check, and with its raw header lines when
/// `raw` (`headers: "raw"`). What a long thread has no room for is its oldest messages and their text: the
/// newest are what a reply or a summary is about.
pub fn shape_thread(body: &Value, raw: bool) -> Value {
    let mut out = Map::new();
    let all = body.get("messages").and_then(Value::as_array).map(Vec::as_slice).unwrap_or_default();
    let (mut budget, mut raw_budget) = (THREAD_CHARS, RAW_THREAD_CHARS);
    let mut shown: Vec<Value> =
        shown_messages(body).iter().rev().map(|m| shape_message(m, &mut budget, raw.then_some(&mut raw_budget))).collect();
    shown.reverse();
    out.insert("id".into(), json!(s(body, "/id")));
    out.insert("messages".into(), json!(shown));
    // A draft sitting in the thread (saved, not sent) is said first, so a summary of the thread can't skip it.
    let drafts = all.iter().filter(|m| label_ids(m).contains(&"DRAFT")).count();
    if drafts > 0 {
        out.insert("unsent_drafts".into(), json!(drafts));
    }
    if all.len() > MESSAGES {
        out.insert("messages_not_shown".into(), json!(all.len() - MESSAGES));
        out.insert("messages_note".into(), json!("the messages not shown are the oldest of the thread; the newest are all here"));
    }
    Value::Object(out)
}

/// Google's answer to a read action, trimmed for the agent.
pub fn shape(action: &str, body: &Value) -> Value {
    let mut out = Map::new();
    match action {
        "search_threads" => return shape_search(body, &[]),
        "get_thread" => return shape_thread(body, false),
        "list_labels" => {
            let labels: Vec<Value> = body
                .get("labels")
                .and_then(Value::as_array)
                .map(|a| a.iter().map(|l| json!({ "id": s(l, "/id"), "name": line(s(l, "/name"), 200), "type": s(l, "/type") })).collect())
                .unwrap_or_default();
            out.insert("labels".into(), json!(labels));
        }
        _ => {}
    }
    Value::Object(out)
}

/// The ids a read touched, for the account's log (D7): never the search words or the mail.
pub fn logged_ids(action: &str, args: &GmailArgs) -> String {
    match action {
        "get_thread" => args.thread_id.as_deref().map(str::trim).unwrap_or("").to_string(),
        _ => String::new(),
    }
}

#[cfg(test)]
#[path = "gmail_tests.rs"]
mod tests;
