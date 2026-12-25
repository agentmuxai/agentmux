// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
//! One `Gmail` write call end to end (G3): whose account and whether the agent may write
//! ([`super::access`]), whether the token covers the action, the person's yes for what can't be taken
//! back (`send_draft`, `trash_thread`: SPEC_GOOGLE_CONNECTORS_GMAIL_CALENDAR_DRIVE_2026_10_14.md §6),
//! the call, and a line in the account's log however it ends.
//!
//! The yes comes from [`Approver`], which in srv is the host's approval window: a window an agent
//! can neither click nor forge. A send is checked twice: the draft is read and shown, and read
//! again after the yes, and a draft that changed in between is not sent.

use std::collections::HashMap;
use std::future::Future;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};

use chrono::{DateTime, Utc};
use serde_json::{json, Value};

use crate::backend::storage::google_grants::{CallsCounted, GrantLevel};
use crate::backend::storage::store::AgentDefinition;
use crate::identity::oauth_tokens::{access_token_for, HttpReply, OAuthHttp, TokenSecrets};

use super::access::{access_for, Access};
use super::calls::{load_external_text, log_call, CallDeps};
use super::gmail::{self, GmailArgs};
use super::gmail_thread::{self as thread, ThreadNote};
use super::gmail_write::{self as write, DraftView};
use super::{google_error, GoogleHttp, Service};

/// What the person answered.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Answer {
    Yes,
    No,
    /// The window closed, timed out or could not be opened.
    Unanswered,
}

/// Asks the person a yes or no about what `def` wants to do.
pub trait Approver: Sync {
    fn ask(&self, def: &AgentDefinition, title: String, message: String, yes: &str, no: &str) -> impl Future<Output = Result<Answer, String>> + Send;
}

/// What a failure after the person's yes begins with. The log's hourly count of questions
/// (`CallsCounted::Asked`) takes the lines that begin `error: the person `, so it takes these.
const ANSWERED_YES: &str = "the person said yes, but ";

/// Sends an agent can complete in a day, and questions it can put in an hour: a backstop in case a
/// tricked agent asks over and over (§6).
const SENDS_PER_DAY: usize = 20;
const ASKS_PER_HOUR: usize = 10;

/// A `Gmail` write action for agent `def`.
pub async fn gmail_write<G: GoogleHttp, O: OAuthHttp, S: TokenSecrets, A: Approver>(
    deps: &CallDeps<'_, G, O, S>,
    approver: &A,
    def: &AgentDefinition,
    action: &str,
    args: &GmailArgs,
    account: Option<&str>,
    now: DateTime<Utc>,
) -> Result<Value, String> {
    if !write::WRITE_ACTIONS.contains(&action) {
        return Err(format!("Gmail has no write action \"{action}\"; one of {}", write::WRITE_ACTIONS.join(", ")));
    }
    let access = access_for(deps.mstore, deps.id_store, deps.identity_store, def, Service::Gmail, account)?;
    let ids = logged_ids(action, args);
    // A call that puts a question to the person takes its place among the questions in flight here,
    // and keeps it until its line is in the log: until then it is in neither count.
    let asking = if write::always_asks(action) { reserve(deps, &access, def, now, action == "send_draft") } else { Ok(Asking(None)) };
    let result = match &asking {
        Ok(_) => write_with(deps, approver, &access, def, action, args, now).await,
        Err(e) => Err(e.clone()),
    };
    // A refused update is answered as a result, so the draft's text in it is marked untrusted like
    // any mail; the log has it as refused, without that text.
    let refused = result.as_ref().ok().and_then(|r| r["refused"].as_str()).map(|why| Err(why.to_string()));
    log_call(deps, &access, def, Service::Gmail, action, ids, refused.as_ref().unwrap_or(&result), now);
    drop(asking);
    result.map(|r| json!({ "account": access.email(), "result": r }))
}

/// The ids a write touched, for the account's log (D7): never the mail.
fn logged_ids(action: &str, args: &GmailArgs) -> String {
    let t = |v: &Option<String>| v.as_deref().map(str::trim).unwrap_or("").to_string();
    match action {
        "label_thread" | "trash_thread" => t(&args.thread_id),
        _ => t(&args.draft_id),
    }
}

async fn write_with<G: GoogleHttp, O: OAuthHttp, S: TokenSecrets, A: Approver>(
    deps: &CallDeps<'_, G, O, S>,
    approver: &A,
    access: &Access,
    def: &AgentDefinition,
    action: &str,
    args: &GmailArgs,
    now: DateTime<Utc>,
) -> Result<Value, String> {
    if access.level < GrantLevel::Write {
        return Err(format!(
            "{} lets you read Gmail but not write it. The person can allow drafts, labels and sending for you in Connectors > Accounts > {} > Gmail",
            access.email(),
            access.email()
        ));
    }
    if !write::granted_for(action, &access.granted_scopes()) {
        return Err(format!(
            "{} hasn't granted the Gmail permission {action} needs. The person can turn Gmail writes on again for the account in Connectors",
            access.email()
        ));
    }
    // Plans are built before anything is asked or sent, so a bad argument costs the person nothing.
    match action {
        "create_draft" | "update_draft" => {
            // A reply needs the thread's last message for its threading headers (Gmail threads by
            // them, the subject and the thread id together).
            let thread = args.thread_id.as_deref().map(str::trim).filter(|t| !t.is_empty());
            let reply = match thread {
                Some(t) => {
                    let headers = send(deps, access, &write::reply_fetch_plan(t)?).await?.body;
                    if write::only_drafts(&headers) {
                        None
                    } else {
                        Some(write::reply_of(&headers).ok_or("that thread's last message has no Message-ID to reply to")?)
                    }
                }
                None => None,
            };
            let req = write::draft_plan(action, args, reply.as_ref())?;
            if action == "update_draft" {
                if let Some(refusal) = refuse_changed_draft(deps, access, def, args).await? {
                    return Ok(refusal);
                }
            }
            let reply = send(deps, access, &req).await?;
            let key = seen_key(deps, access, def, gmail::s(&reply.body, "/id"));
            remember_draft(key, gmail::s(&reply.body, "/message/id"));
            Ok(shape_draft(&reply.body))
        }
        "label_thread" => {
            let req = write::label_plan(args)?;
            let reply = send(deps, access, &req).await?;
            Ok(json!({ "thread_id": reply.body.get("id").and_then(Value::as_str).unwrap_or(""), "done": true }))
        }
        "send_draft" => send_draft(deps, approver, access, def, args, now).await,
        "trash_thread" => trash_thread(deps, approver, access, def, args, now).await,
        _ => unreachable!("checked against WRITE_ACTIONS"),
    }
}

/// One request to Google with the account's token (refreshed in srv); a refusal is a sentence.
async fn send<G: GoogleHttp, O: OAuthHttp, S: TokenSecrets>(
    deps: &CallDeps<'_, G, O, S>,
    access: &Access,
    req: &super::GoogleRequest,
) -> Result<HttpReply, String> {
    // Asked just before each request: a grant turned off while the person was deciding stops a send.
    access.still_held(deps.id_store, deps.identity_store, GrantLevel::Write)?;
    let token = access_token_for(deps.oauth, deps.secrets, deps.id_store, deps.identity_store, &access.account, None).await?;
    let reply = deps.google.send(req, &token).await?;
    if (200..300).contains(&reply.status) {
        Ok(reply)
    } else {
        Err(error_of(&reply))
    }
}

fn error_of(reply: &HttpReply) -> String {
    match reply.status {
        404 => "Google found no such draft or thread for this account (the id may be from another account, or it was deleted)".to_string(),
        403 if reply.body.pointer("/error/message").and_then(Value::as_str).is_some_and(|m| m.contains("has not been used") || m.contains("is disabled")) => {
            "the Gmail API isn't turned on in the Google Cloud project of this account's OAuth client: the person can enable it in the Google Cloud console (APIs & Services)".to_string()
        }
        _ => google_error(reply),
    }
}

fn shape_draft(body: &Value) -> Value {
    json!({
        "draft_id": body.get("id").and_then(Value::as_str).unwrap_or(""),
        "thread_id": body.pointer("/message/threadId").and_then(Value::as_str).unwrap_or(""),
        "note": "The draft is in the person's Gmail Drafts. Sending it is send_draft, which asks the person first.",
    })
}

/// Store, account, agent and draft.
type SeenKey = (usize, String, String, String);

/// The most drafts whose stored message is remembered; past it they are forgotten together.
const DRAFTS_REMEMBERED: usize = 1000;

/// The stored message each agent last wrote for a draft. Kept while srv runs: a
/// draft that isn't here counts as changed.
fn drafts_seen() -> MutexGuard<'static, HashMap<SeenKey, String>> {
    static SEEN: OnceLock<Mutex<HashMap<SeenKey, String>>> = OnceLock::new();
    SEEN.get_or_init(Default::default).lock().unwrap_or_else(|e| e.into_inner())
}

fn seen_key(deps: &CallDeps<'_, impl GoogleHttp, impl OAuthHttp, impl TokenSecrets>, access: &Access, def: &AgentDefinition, draft_id: &str) -> SeenKey {
    (Arc::as_ptr(deps.identity_store) as usize, access.account.id.clone(), def.id.clone(), draft_id.to_string())
}

fn remember_draft(key: SeenKey, message_id: &str) {
    if key.3.is_empty() || message_id.is_empty() {
        return;
    }
    let mut seen = drafts_seen();
    if seen.len() >= DRAFTS_REMEMBERED && !seen.contains_key(&key) {
        seen.clear();
    }
    seen.insert(key, message_id.to_string());
}

const HAS_FILES: &str = "not updated: the draft has files or pictures in it, which update_draft would remove. Ask the person to make the change, or write a new draft with create_draft";
const CHANGED: &str = "not updated: the draft is not as you last wrote it (the person may have edited it). What it holds is below: put their changes (recipients, subject and text) into yours, then call update_draft again with this draft_version";

/// `update_draft` replaces the whole draft, so it goes ahead only on a draft with no files that is still
/// what this agent last wrote, or whose `draft_version` it sends back from a refusal: the same call sent
/// again must not pass. Otherwise: why not, with the draft as it is.
/// Gmail has no conditional write, so a save between this read and that one is still lost.
async fn refuse_changed_draft<G: GoogleHttp, O: OAuthHttp, S: TokenSecrets>(
    deps: &CallDeps<'_, G, O, S>,
    access: &Access,
    def: &AgentDefinition,
    args: &GmailArgs,
) -> Result<Option<Value>, String> {
    let view = read_draft(deps, access, &write::draft_fetch_plan(args)?).await?;
    let key = seen_key(deps, access, def, &view.id);
    let shown = args.draft_version.as_deref().map(str::trim).filter(|v| !v.is_empty());
    let why = if !view.attachments.is_empty() {
        HAS_FILES
    } else if shown == Some(view.message_id()) || drafts_seen().get(&key).is_some_and(|m| m == view.message_id()) {
        return Ok(None);
    } else {
        CHANGED
    };
    Ok(Some(json!({
        "updated": false,
        "refused": why,
        "draft_id": view.id,
        "draft_version": view.message_id(),
        "now": { "to": view.to, "cc": view.cc, "bcc": view.bcc, "subject": view.subject, "body": view.body, "html_version": view.html, "attachments": view.attachments },
    })))
}

/// Questions in flight, per account and agent: a call is logged only when it ends, so calls made at
/// once would all pass the limits before any was counted.
fn in_flight() -> MutexGuard<'static, std::collections::HashMap<(usize, String, String), usize>> {
    static PENDING: OnceLock<Mutex<std::collections::HashMap<(usize, String, String), usize>>> = OnceLock::new();
    PENDING.get_or_init(Default::default).lock().unwrap_or_else(|e| e.into_inner())
}

/// A question counted while it is being asked.
struct Asking(Option<(usize, String, String)>);

impl Drop for Asking {
    fn drop(&mut self) {
        if let Some(key) = self.0.take() {
            let mut m = in_flight();
            if let Some(n) = m.get_mut(&key) {
                *n = n.saturating_sub(1);
                if *n == 0 {
                    m.remove(&key);
                }
            }
        }
    }
}

/// Take the limits' check and, if it passes, a place among the questions in flight until the
/// returned guard is dropped. `send` is whether the call is a `send_draft`. The logged questions of
/// the last hour and mails sent in the last day come from the store, for this agent and this
/// account only. The counts are read with the in-flight table locked, and a call leaves the table
/// only after its line is logged, so a call that ends meanwhile is in one count or the other.
fn reserve(deps: &CallDeps<'_, impl GoogleHttp, impl OAuthHttp, impl TokenSecrets>, access: &Access, def: &AgentDefinition, now: DateTime<Utc>, send: bool) -> Result<Asking, String> {
    let ms = now.timestamp_millis();
    // Per store as well as account and agent: one store in srv, one per test.
    let key = (Arc::as_ptr(deps.identity_store) as usize, access.account.id.clone(), def.id.clone());
    let mut pending = in_flight();
    let count = |actions: &[&str], since: i64, which: CallsCounted| {
        deps.identity_store.google_calls_count(&access.account.id, &def.id, "gmail", actions, since, which).map_err(|e| format!("store: {e}"))
    };
    let asked = count(&["send_draft", "trash_thread"], ms - 3_600_000, CallsCounted::Asked)?;
    let sent = if send { count(&["send_draft"], ms - 86_400_000, CallsCounted::Ok)? } else { 0 };
    let waiting = pending.get(&key).copied().unwrap_or(0);
    if send && sent + waiting >= SENDS_PER_DAY {
        return Err(format!("you have sent {SENDS_PER_DAY} mails from this account today, the most an agent may: wait until tomorrow"));
    }
    if asked + waiting >= ASKS_PER_HOUR {
        return Err(format!("you have asked the person {ASKS_PER_HOUR} times in the last hour to send or trash mail: wait before asking again"));
    }
    *pending.entry(key.clone()).or_insert(0) += 1;
    Ok(Asking(Some(key)))
}

async fn ask<A: Approver>(approver: &A, def: &AgentDefinition, (title, message): (String, String), yes: &str, no: &str, what: &str, if_no: &str) -> Result<(), String> {
    match approver.ask(def, title, message, yes, no).await? {
        Answer::Yes => Ok(()),
        Answer::No => Err(format!("the person said no, so {what} was not done{if_no}")),
        Answer::Unanswered => Err(format!("the person didn't answer, so {what} was not done. Don't ask again straight away; tell them in your reply what you wanted to do")),
    }
}

async fn send_draft<G: GoogleHttp, O: OAuthHttp, S: TokenSecrets, A: Approver>(
    deps: &CallDeps<'_, G, O, S>,
    approver: &A,
    access: &Access,
    def: &AgentDefinition,
    args: &GmailArgs,
    now: DateTime<Utc>,
) -> Result<Value, String> {
    let fetch = write::draft_fetch_plan(args)?;
    let view = read_draft(deps, access, &fetch).await?;
    if !view.has_recipient() {
        return Err("the draft has no recipient: update_draft it with to first".to_string());
    }
    let note = thread_note(deps, access, &view).await;
    let question = write::send_question_in(&def.name, &access.email(), &view, &note);
    // A no repeats the warning, so the agent learns why the person may have said it.
    let if_no = if note.strangers { format!(". {} Check the recipients and the thread_id.", thread::NO_PARTICIPANT) } else { String::new() };
    ask(approver, def, question, "Send", "Don't send", "sending", &if_no).await.map_err(|e| format!("{e} (the draft is still in their Drafts)"))?;
    // What the person said yes to is what goes: read the draft again and compare. A window was shown,
    // so whatever ends the call from here is logged as an answered question (it counts toward the
    // hourly limit, as a no does).
    let after_yes = async {
        // The raw message is read between two identical reads of the draft, so it is the message the
        // person saw (a save makes a new version id), and it is what is sent, not the draft's id.
        let raw = send(deps, access, &write::draft_raw_plan(args)?).await?.body;
        let snapshot = raw.pointer("/message/raw").and_then(Value::as_str).filter(|r| !r.is_empty()).ok_or("Gmail did not return the draft's message, so it was not sent")?;
        let again = read_draft(deps, access, &fetch).await?;
        if again.digest() != view.digest() {
            return Err("the draft changed after the person approved it, so it was not sent. Call send_draft again to ask about the new text".to_string());
        }
        let reply = send(deps, access, &write::send_plan(&view.id, snapshot, raw.pointer("/message/threadId").and_then(Value::as_str))?).await?;
        Ok(json!({
            "sent": true,
            "message_id": reply.body.get("id").and_then(Value::as_str).unwrap_or(""),
            "thread_id": reply.body.get("threadId").and_then(Value::as_str).unwrap_or(""),
        }))
    };
    after_yes.await.map_err(|e: String| format!("{ANSWERED_YES}{e}"))
}

/// What the window says about the thread a draft replies into: one metadata read of the thread. A
/// thread that can't be read does not stop the send; the person is told it was not checked.
async fn thread_note<G: GoogleHttp, O: OAuthHttp, S: TokenSecrets>(deps: &CallDeps<'_, G, O, S>, access: &Access, view: &DraftView) -> ThreadNote {
    if view.thread_id.is_empty() {
        return ThreadNote::default();
    }
    let read = async { send(deps, access, &thread::context_plan(&view.thread_id)?).await.map(|r| thread::context_of(&r.body)) };
    match read.await {
        Ok(ctx) => ThreadNote::of(view, &ctx, &access.email()),
        Err(_) => ThreadNote::unchecked(),
    }
}

/// The draft as it is stored now, whole: text Gmail keeps outside the message is loaded first, and a
/// draft whose text can't be loaded is not one the person can be shown, so it is refused.
async fn read_draft<G: GoogleHttp, O: OAuthHttp, S: TokenSecrets>(
    deps: &CallDeps<'_, G, O, S>,
    access: &Access,
    fetch: &super::GoogleRequest,
) -> Result<DraftView, String> {
    let mut draft = send(deps, access, fetch).await?.body;
    let mut thread = json!({ "messages": [draft.get("message").cloned().unwrap_or(Value::Null)] });
    let token = access_token_for(deps.oauth, deps.secrets, deps.id_store, deps.identity_store, &access.account, None).await?;
    load_external_text(deps.google, &token, &mut thread).await;
    draft["message"] = thread["messages"][0].clone();
    if gmail::has_unloaded_text(draft.pointer("/message/payload").unwrap_or(&Value::Null)) {
        return Err("part of this draft's text is too large to show the person, so it was neither sent nor changed: write a shorter mail".to_string());
    }
    Ok(DraftView::of(&draft))
}

async fn trash_thread<G: GoogleHttp, O: OAuthHttp, S: TokenSecrets, A: Approver>(
    deps: &CallDeps<'_, G, O, S>,
    approver: &A,
    access: &Access,
    def: &AgentDefinition,
    args: &GmailArgs,
    now: DateTime<Utc>,
) -> Result<Value, String> {
    let trash = write::trash_plan(args)?;
    let summary = gmail::summary_plan(args.thread_id.as_deref().unwrap_or(""))?;
    let headers = send(deps, access, &summary).await?.body;
    let question = write::trash_question(&def.name, &access.email(), &headers);
    ask(approver, def, question, "Move to trash", "Keep it", "trashing", "").await?;
    let reply = send(deps, access, &trash).await.map_err(|e| format!("{ANSWERED_YES}{e}"))?;
    Ok(json!({ "thread_id": reply.body.get("id").and_then(Value::as_str).unwrap_or(""), "trashed": true }))
}

#[cfg(test)]
#[path = "gmail_flow_tests.rs"]
mod tests;
