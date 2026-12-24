// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! `Browser` `fill` with `vault`: an agent names a Vault entry, the person says
//! where it may go, and the host types it
//! (docs/specs/SPEC_VAULT_PANE_AGENTS_USE_SECRETS_UNSEEN_2026_10_19.md §6).
//!
//! The value never reaches the agent. It goes from the sealed row to the host in
//! the request that types it, and the agent's answer says only that the field was
//! filled. Every use is in the Vault's Activity: who, which entry, which site and
//! field, and what became of it; never the value.

use std::time::Duration;

use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde::Deserialize;
use serde_json::{json, Value};

use crate::backend::vault::uses::{self, Ended, UseAnswer, UseRequest};
use crate::backend::vault::{self, FillTarget};
use agentmux_common::api_types::UiAutomationAuth;

use super::browser_actions::{note, How, Kind};
use super::ui_handlers::{err_response, proxy_value, target_block_id};
use super::vault_agent_grant;
use super::AppState;

/// How long the person has to answer.
const ANSWER_WAIT: Duration = Duration::from_secs(10 * 60);
const HOST_WAIT: Duration = Duration::from_secs(30);

#[derive(Debug, Deserialize)]
pub(crate) struct VaultFillRequest {
    auth: UiAutomationAuth,
    #[serde(default)]
    pane: Option<String>,
    #[serde(rename = "ref")]
    ref_: String,
    /// `"id"` or `"id.part"`: fill from an entry. A card named by its id alone (or `card`, the default card) is filled whole.
    #[serde(default)]
    vault: Option<String>,
    /// Or, with no entry yet: the kind and label of the value the person is asked to
    /// type (`request_value`).
    #[serde(default)]
    request_kind: Option<String>,
    #[serde(default)]
    request_label: Option<String>,
    /// Why the agent fills the form from an entry: one line of 8 to 300 characters, required with `vault`.
    #[serde(default)]
    reason: Option<String>,
}

/// The site a use is asked about and granted for: the origin of the frame the field is in, and when that is another
/// site's frame (Stripe Elements, Braintree, Adyen, a bank's hosted field), the page it is on too. A grant is for that
/// pair, so a look-alike frame on the page, or the provider's frame on another page, never inherits it.
pub(crate) fn grant_site(origin: &str, page_origin: &str) -> String {
    if page_origin.is_empty() || origin == page_origin || origin.is_empty() {
        origin.to_string()
    } else {
        format!("{origin} on {page_origin}")
    }
}

/// The page's origin when the field is in another site's frame, else empty: what a question shows beside `origin`.
pub(crate) fn framed_in(origin: &str, page_origin: &str) -> String {
    if page_origin.is_empty() || origin.is_empty() || origin == page_origin {
        String::new()
    } else {
        page_origin.to_string()
    }
}

/// Whether an active Auto-approve grant may stand in for the person's answer to a fill of an entry of this kind: only a
/// login, whose entry is bound to a site. Cards and personal data, and the kinds that carry no site (API keys, notes),
/// always ask.
pub(crate) fn covered_by_auto_approve(kind: &str) -> bool {
    kind == "login"
}

/// What the host says about the field.
struct Field {
    origin: String,
    /// The page's own origin (see [`grant_site`]).
    page_origin: String,
    label: String,
    fingerprint: String,
    slots: Vec<String>,
    password_like: bool,
    fillable: bool,
}

impl Field {
    /// The site this field is asked about and granted for (see [`grant_site`]).
    fn grant_key(&self) -> String {
        grant_site(&self.origin, &self.page_origin)
    }
}

fn parse_field(v: &Value) -> Result<Field, String> {
    let s = |k: &str| v.get(k).and_then(Value::as_str).unwrap_or("").to_string();
    Ok(Field {
        origin: s("origin"),
        page_origin: s("page_origin"),
        label: s("label"),
        fingerprint: s("fingerprint"),
        slots: v.get("slots").and_then(Value::as_array).map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect()).unwrap_or_default(),
        password_like: v.get("password_like").and_then(Value::as_bool).unwrap_or(false),
        fillable: v.get("fillable").and_then(Value::as_bool).unwrap_or(false),
    })
}

/// What happens before the host types: refused, allowed without asking, or asked.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Plan {
    Refuse(&'static str),
    Go,
    Ask { offer_always: bool, reason: &'static str },
}

/// The table in spec §6.3: a granted site and a field that looks like the entry's
/// kind fill without asking; anything else asks, and "Always" is offered only
/// when the field looks like the entry's kind.
pub(crate) fn plan(origin_known: bool, password_like: bool, fillable: bool, granted: bool, fits: bool) -> Plan {
    if !origin_known {
        return Plan::Refuse("AgentMux can't tell which site this field is on, so nothing was typed");
    }
    if password_like {
        return Plan::Refuse("this is a password or one-time-code field: the Vault doesn't fill those; ask the person to fill it");
    }
    if !fillable {
        return Plan::Refuse("this isn't a field that takes typed text");
    }
    match (granted, fits) {
        (true, true) => Plan::Go,
        (true, false) => Plan::Ask { offer_always: false, reason: "the field doesn't look like what this entry is" },
        (false, true) => Plan::Ask { offer_always: true, reason: "the first time this entry is used on this site" },
        (false, false) => Plan::Ask { offer_always: false, reason: "a new site, and the field doesn't look like what this entry is" },
    }
}

/// How an outcome reads in the pane's Log.
fn how_of(outcome: &str) -> How {
    match outcome {
        o if o.starts_with("done") => How::Allowed,
        "denied" => How::Declined,
        "timed out" => How::TimedOut,
        other => How::Refused(other.to_string()),
    }
}

fn record(state: &AppState, block_id: &str, target: &FillTarget, agent: &str, where_: &str, outcome: &str, reason: &str) {
    crate::backend::vault::record_line(
        &state.identity_store,
        crate::backend::vault::Line { entry_id: &target.id, label: &target.label, actor: agent, action: "filled a web form", target: where_, outcome, reason },
    );
    // The pane's own Log shows it too, with what was filled and never its value.
    note(block_id, agent, Kind::Fill).detail(&format!("{} from the Vault", target.what)).how(how_of(outcome)).record(state);
    // Every window's Vault pane shows the new line of the record.
    super::vault_handlers::publish(state);
}

/// Takes a use request down, and tells every window, however the wait ends: the
/// agent's call can be dropped (it disconnected, or was stopped) while the person
/// still has the prompt open, and the prompt must go then too.
pub(super) struct Waiting {
    id: String,
    state: AppState,
    keep_until_answer: bool,
}

impl Waiting {
    pub(super) fn new(id: String, state: AppState) -> Self {
        Self { id, state, keep_until_answer: false }
    }

    /// Keep the card visible after the HTTP caller's wait ends. A detached
    /// watcher owns the answer and removes the card when the person answers
    /// or the request's own deadline resolves it.
    pub(super) fn keep_until_answer(&mut self) {
        self.keep_until_answer = true;
    }
}

impl Drop for Waiting {
    fn drop(&mut self) {
        if self.keep_until_answer {
            return;
        }
        uses::uses().forget(&self.id);
        super::vault_handlers::publish(&self.state);
    }
}

/// The question for the person about filling `field` from `target`: why they are asked (`ask`: whether "Always" is
/// offered, and the reason) and what the agent says it is for.
fn fill_request(agent: &str, block_id: String, target: &FillTarget, field: &Field, ask: (bool, &str), agent_reason: &str) -> UseRequest {
    UseRequest {
        id: uuid::Uuid::new_v4().to_string(),
        agent: agent.to_string(),
        block_id,
        entry_id: target.id.clone(),
        entry_label: target.label.clone(),
        what: target.what.clone(),
        origin: field.origin.clone(),
        page: framed_in(&field.origin, &field.page_origin),
        field: field.label.clone(),
        offer_always: ask.0,
        reason: ask.1.to_string(),
        agent_reason: agent_reason.to_string(),
        needs_value: target.typed,
        kind: target.kind.to_string(),
        requested_ms: agentmux_common::time::now_ms_u64(),
        ..Default::default()
    }
}

/// From an entry, the agent says why, before anything is read or asked.
fn reason_given(req: &VaultFillRequest) -> Result<String, Response> {
    if req.vault.is_none() {
        return Ok(String::new());
    }
    vault::history::require_reason(req.reason.as_deref()).map_err(|e| err_response(StatusCode::BAD_REQUEST, e))
}

/// One fill, as the steps after the field is known see it.
struct Fill<'a> {
    state: &'a AppState,
    block_id: &'a str,
    agent: &'a str,
    reason_given: &'a str,
    target: &'a FillTarget,
    field: &'a Field,
    /// Where the use is logged: the site and the field's label.
    site: String,
}

impl Fill<'_> {
    /// Writes the use into the Vault's Activity and the pane's Log, with what became of it.
    fn record(&self, outcome: &str) {
        record(self.state, self.block_id, self.target, self.agent, &self.site, outcome, self.reason_given);
    }
}

/// What the person's answer, or the standing grant, settled.
struct Approval {
    always: bool,
    went_ahead: bool,
    /// A value the person typed because no entry exists.
    typed_answer: Option<UseAnswer>,
    /// Whether the field looks like what the entry is.
    fits: bool,
    /// Whether the person asked to keep a typed value.
    save: bool,
    /// The agent's uid, when its standing grant is what is asked about (or went ahead): "Always" is kept under it.
    agent_uid: Option<String>,
    /// The use went ahead on the agent's own standing grant, with nobody asked.
    by_standing: bool,
}

/// `POST /api/v1/ui/browser/vault_fill`.
pub(crate) async fn handle_vault_fill(
    State(state): State<AppState>,
    caller: Option<axum::Extension<crate::server::caller::Caller>>,
    Json(req): Json<VaultFillRequest>,
) -> Response {
    let block_id = match target_block_id(&state, caller.as_deref(), &req.auth, req.pane.as_deref()) {
        Ok(b) => b,
        Err((code, e)) => return err_response(code, e),
    };
    let agent = req.auth.agent_id.chars().take(64).collect::<String>();
    let reason_given = match reason_given(&req) {
        Ok(r) => r,
        Err(refused) => return refused,
    };
    // A card's id with no part, or `card`: the whole card, filled after one question.
    if let Some(done) = card::whole_card(&state, caller.as_deref(), &req, &block_id, &agent, &reason_given).await {
        return done;
    }
    let target = match find_target(&state, &req, &agent).await {
        Ok(t) => t,
        Err(refused) => return refused,
    };
    tracing::info!(agent = %agent, block_id = %block_id, entry = %target.id, "[vault] a web form fill was asked for");

    let field = match field_of(&state, &block_id, &req.ref_).await {
        Ok(f) => f,
        Err(refused) => return refused,
    };
    if let Err(why) = login_user_name_fits(&state, &target, &field).await {
        record(&state, &block_id, &target, &agent, &format!("{} ({})", field.grant_key(), field.label), "refused", &reason_given);
        return err_response(StatusCode::BAD_REQUEST, why);
    }
    let fill = Fill { state: &state, block_id: &block_id, agent: &agent, reason_given: &reason_given, target: &target, field: &field, site: format!("{} ({})", field.grant_key(), field.label) };
    let Approval { always, went_ahead, typed_answer, fits, save, agent_uid, by_standing } = match approve(&fill, caller.as_deref(), &req.auth).await {
        Ok(a) => a,
        Err(refused) => return refused,
    };
    if always {
        keep_always(&fill, agent_uid.as_deref()).await;
    }

    // The value leaves the sealed row only now, for the host's request.
    let value = match value_to_type(&fill, typed_answer).await {
        Ok(v) => v,
        Err(refused) => return refused,
    };
    // Kept only if the person asked, and only once the page has taken it.
    let to_keep = save.then(|| value.clone());
    let (filled, invalid) = type_into_field(&fill, &req.ref_, value).await;
    match filled {
        Ok(data) => {
            fill.record(if target.typed {
                "done (typed by the person)"
            } else if by_standing {
                vault_agent_grant::USED
            } else {
                "done"
            });
            let (entry_id, saved_note) = keep_or_touch(&fill, to_keep, fits).await;
            let out = answer_body(&fill, &entry_id, saved_note, &data, invalid, (save, went_ahead));
            (StatusCode::OK, Json(json!({ "ok": true, "data": out }))).into_response()
        }
        Err((code, e)) => {
            fill.record("failed");
            err_response(code, e)
        }
    }
}

/// A login's user name (the one part of a login an agent fills) goes only to a field in the page's own frame on a site the
/// login is saved for: its site, or an extra origin the person accepted. Nothing else is asked about: it is refused.
async fn login_user_name_fits(state: &AppState, target: &FillTarget, field: &Field) -> Result<(), String> {
    if target.kind != "login" {
        return Ok(());
    }
    if !framed_in(&field.origin, &field.page_origin).is_empty() {
        return Err("this field is in a frame of another site inside the page: a login's user name is typed only into the page's own fields".to_string());
    }
    let (store, id, origin) = (state.identity_store.clone(), target.id.clone(), field.origin.clone());
    let origin_for_message = field.origin.clone();
    let fits = tokio::task::spawn_blocking(move || crate::backend::vault::signins::saved_for(&store, &id, &origin)).await.unwrap_or(false);
    if fits {
        Ok(())
    } else {
        Err(format!(
            "this sign-in is not saved for {origin_for_message}, so its user name wasn't typed there. If it is the same site, propose the origin with Vault update (field also_sites, an exact https origin) and the person decides"
        ))
    }
}

/// The grant an in-time "Always" saves, attached so a late one saves it too.
fn remember_fill(request: &mut UseRequest, fill: &Fill<'_>, uid: Option<&str>) {
    if !request.offer_always {
        return;
    }
    let site = fill.field.grant_key();
    let mut grant = super::vault_ask::grant(&fill.target.id, &fill.target.label, &site, fill.target.created_at, fill.target.updated_at);
    if let Some(uid) = uid {
        grant.key = vault::agent_grants::key(uid, vault::agent_grants::FILL, &site);
        grant.agent = Some(uses::StandingAgent { uid: uid.to_string(), name: fill.agent.to_string(), what: vault::agent_grants::FILL, scope: site });
    }
    request.standing.push(grant);
}

/// The person's "Always": the agent's own standing grant for this site when it may have one, else the site's, as before.
async fn keep_always(fill: &Fill<'_>, agent_uid: Option<&str>) {
    let (state, target, site) = (fill.state, fill.target, fill.field.grant_key());
    match agent_uid {
        Some(uid) => vault_agent_grant::give(state, &vault_agent_grant::Entry { id: &target.id, label: &target.label, created_at: target.created_at, updated_at: target.updated_at }, (uid, fill.agent), vault::agent_grants::FILL, &site).await,
        None => {
            let (store, entry, created, updated) = (state.identity_store.clone(), target.id.clone(), target.created_at, target.updated_at);
            let _ = tokio::task::spawn_blocking(move || store.vault_grant_add_unchanged(&entry, &site, agentmux_common::time::now_ms(), created, updated)).await;
        }
    }
}

/// The entry and part, by name only: nothing here reads the value yet.
async fn find_target(state: &AppState, req: &VaultFillRequest, agent: &str) -> Result<FillTarget, Response> {
    let store = state.identity_store.clone();
    let (wanted, kind, label, who) = (req.vault.clone(), req.request_kind.clone(), req.request_label.clone(), agent.to_string());
    match tokio::task::spawn_blocking(move || match (wanted, kind) {
        (Some(v), None) => vault::fill_target(&store, &v, Some(&who)),
        (None, Some(k)) => vault::request_target(&k, &label.unwrap_or_default()),
        _ => Err("name an entry (vault), or ask for a value (request_value), not both".to_string()),
    })
    .await
    {
        Ok(Ok(t)) => Ok(t),
        Ok(Err(e)) => Err(err_response(StatusCode::BAD_REQUEST, e)),
        Err(e) => Err(err_response(StatusCode::INTERNAL_SERVER_ERROR, e.to_string())),
    }
}

/// What the host says about the field `ref_` of the pane `block_id`.
async fn field_of(state: &AppState, block_id: &str, ref_: &str) -> Result<Field, Response> {
    match proxy_value(state, "field_info", json!({ "block_id": block_id, "ref": ref_ }), HOST_WAIT).await {
        Ok(v) => parse_field(&v).map_err(|e| err_response(StatusCode::BAD_GATEWAY, e)),
        Err((code, e)) => Err(err_response(code, e)),
    }
}

/// Whether the field is refused, filled on a standing grant, or the person is asked, and what they answered.
async fn approve(fill: &Fill<'_>, caller: Option<&crate::server::caller::Caller>, auth: &UiAutomationAuth) -> Result<Approval, Response> {
    let (state, target, field) = (fill.state, fill.target, fill.field);
    let (store, entry, origin, who) = (state.identity_store.clone(), target.id.clone(), field.grant_key(), fill.agent.to_string());
    let stored = move || (vault::agent_off::yes_stands(&store, &who, &entry, &origin), vault::agent_off::may_skip_card(&store, &who, &entry));
    let (site_granted, may_skip) = if target.typed { (false, false) } else { tokio::task::spawn_blocking(stored).await.unwrap_or((false, false)) };
    // The agent's own standing grant, for this site: another agent, or a new site, doesn't have it.
    let agent_uid = vault_agent_grant::uid_for(state, fill.agent, target.kind).filter(|_| !target.typed);
    let standing = match &agent_uid {
        Some(uid) => vault_agent_grant::held(state, &target.id, (fill.agent, uid), vault::agent_grants::FILL, &field.grant_key()).await,
        None => false,
    };
    // An Auto-approve grant on this pane covers a login's fill into the granted site's own page: a login is the one
    // kind whose entry is checked against the site it is typed into (`login_user_name_fits`), so the person has
    // already said it is for this site. An API key or a note carries no such site, so it keeps asking.
    let by_auto_approve = may_skip
        && covered_by_auto_approve(target.kind)
        && crate::server::browser_bypass_routes::covers_vault_fill(fill.block_id, fill.agent, &field.origin, &field.page_origin);
    let granted = site_granted || standing || by_auto_approve;
    let fits = target.slot.is_some_and(|s| field.slots.iter().any(|x| x == s));

    let (mut always, mut went_ahead) = (false, false);
    let mut typed_answer: Option<UseAnswer> = None;
    let mut decided = plan(!field.origin.is_empty(), field.password_like, field.fillable, granted, fits);
    // A value nobody has stored yet is always asked for: the person types it.
    if target.typed && !matches!(decided, Plan::Refuse(_)) {
        decided = Plan::Ask { offer_always: false, reason: "there is no Vault entry for this yet, so you type it here" };
    }
    let straight = matches!(decided, Plan::Go);
    match decided {
        Plan::Refuse(why) => {
            fill.record("refused");
            return Err(err_response(StatusCode::BAD_REQUEST, why.to_string()));
        }
        Plan::Go => {}
        Plan::Ask { offer_always, reason } => {
            // An ID or a card keeps its per-site "Always"; any other entry's is the agent's own, so it needs the agent's uid.
            let offer_always = offer_always && (agent_uid.is_some() || !vault::agent_grants::allowed_kind(target.kind));
            let mut request = fill_request(fill.agent, super::vault_ask::agent_pane(state, caller, auth), target, field, (offer_always, reason), fill.reason_given);
            request.agent_grant = offer_always && agent_uid.is_some();
            remember_fill(&mut request, fill, agent_uid.as_deref());
            let headline = format!("{} wants to fill your {} on {}", fill.agent, target.what, field.origin);
            let (ended, answer) = super::vault_ask::ask(state, fill.block_id, request, ANSWER_WAIT, &headline).await;
            if !ended.allowed() {
                if ended.is_noted(fill.agent, agentmux_common::time::now_ms()) {
                    fill.record(ended.outcome());
                }
                let code = if ended == Ended::NoAnswer { StatusCode::REQUEST_TIMEOUT } else { StatusCode::FORBIDDEN };
                return Err(err_response(code, ended.refusal("nothing was typed")));
            }
            always = ended == Ended::Always;
            went_ahead = ended == Ended::WentAhead;
            typed_answer = answer;
        }
    }
    let save = target.typed && typed_answer.as_ref().is_some_and(|a| a.save);
    let by_standing = standing && !site_granted && straight;
    Ok(Approval { always, went_ahead, typed_answer, fits, save, agent_uid, by_standing })
}

/// The value to type: what the person typed, or the entry's, read from the sealed row.
async fn value_to_type(fill: &Fill<'_>, typed_answer: Option<UseAnswer>) -> Result<zeroize::Zeroizing<String>, Response> {
    let target = fill.target;
    if target.typed {
        return match typed_answer.and_then(|a| a.value).filter(|v| !v.is_empty()) {
            Some(v) => Ok(v),
            None => Err(err_response(StatusCode::BAD_REQUEST, "the person didn't type a value: nothing was typed".to_string())),
        };
    }
    let store = fill.state.identity_store.clone();
    let (entry, part, created) = (target.id.clone(), target.part, target.created_at);
    match tokio::task::spawn_blocking(move || vault::value_for_fill(&store, &entry, created, part)).await {
        Ok(Ok(v)) => Ok(v),
        Ok(Err(e)) => {
            fill.record("failed");
            Err(err_response(StatusCode::BAD_REQUEST, e))
        }
        Err(e) => {
            fill.record("failed");
            Err(err_response(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))
        }
    }
}

/// Asks the host to type `value`; returns its answer and whether the page flagged the value as invalid.
async fn type_into_field(fill: &Fill<'_>, ref_: &str, value: zeroize::Zeroizing<String>) -> (Result<Value, (StatusCode, String)>, bool) {
    let body = json!({
        "block_id": fill.block_id,
        "ref": ref_,
        "text": value.as_str(),
        "expect_origin": fill.field.origin,
        "expect_fingerprint": fill.field.fingerprint,
    });
    let filled = proxy_value(fill.state, "vault_fill", body, HOST_WAIT).await;
    // Whatever the host says, the value isn't in it: an error that quotes it (a
    // parser's, a page's) is cleaned before the agent can see it.
    let filled = filled.map_err(|(code, e)| (code, if value.is_empty() { e } else { e.replace(value.as_str(), "[hidden]") }));
    // The page's own validation message is page-controlled text: it can echo the
    // value it was given, reformatted (dashes stripped, spaces added) so that no
    // replacement of the original finds it. The agent is told only that there is one.
    let invalid = filled.as_ref().ok().and_then(|d| d.get("validation").and_then(Value::as_str)).is_some_and(|v| !v.is_empty());
    drop(value);
    (filled, invalid)
}

/// After the page took the value: keep a typed one in the Vault if the person asked (the new entry's id, or a note
/// saying why not), or mark the entry used.
async fn keep_or_touch(fill: &Fill<'_>, to_keep: Option<zeroize::Zeroizing<String>>, fits: bool) -> (String, Option<String>) {
    let (state, target, field) = (fill.state, fill.target, fill.field);
    let mut entry_id = target.id.clone();
    let mut saved_note = None;
    if let Some(kept) = to_keep {
        let (store, kind, label, part) = (state.identity_store.clone(), target.kind.to_string(), target.label.clone(), target.part);
        let origin = field.grant_key();
        let made = tokio::task::spawn_blocking(move || {
            let parts = vault::seal::Parts([(part.to_string(), kept.to_string())].into());
            let id = vault::create(&store, vault::NewEntry { kind, label, fields: Default::default(), tags: vec![], parts })?;
            if fits {
                let created = store.vault_get(&id).map_err(|e| e.to_string())?.map(|r| r.created_at).unwrap_or(0);
                store.vault_grant_add(&id, &origin, agentmux_common::time::now_ms(), created).map_err(|e| e.to_string())?;
            }
            Ok::<String, String>(id)
        })
        .await;
        match made {
            Ok(Ok(id)) => {
                entry_id = id;
                super::vault_handlers::publish(state);
            }
            Ok(Err(e)) => saved_note = Some(format!("it was typed in but couldn't be kept in the Vault: {e}")),
            Err(e) => saved_note = Some(format!("it was typed in but couldn't be kept in the Vault: {e}")),
        }
    } else if !target.id.is_empty() {
        let (store, entry) = (state.identity_store.clone(), target.id.clone());
        let _ = tokio::task::spawn_blocking(move || store.vault_touch(&entry, agentmux_common::time::now_ms())).await;
    }
    (entry_id, saved_note)
}

/// What the agent is told: that the field was filled, never with what.
fn answer_body(fill: &Fill<'_>, entry_id: &str, saved_note: Option<String>, data: &Value, invalid: bool, (save, went_ahead): (bool, bool)) -> Value {
    let (target, field) = (fill.target, fill.field);
    let mut out = json!({
        "filled_from_vault": entry_id,
        "part": target.part,
        "value": "[secret: hidden]",
        "site": field.origin,
        "field": field.label,
    });
    if let Some(o) = out.as_object_mut() {
        if invalid {
            o.insert("validation".into(), json!("the page flagged the value as invalid (its message isn't shown, since a page can put the value in it)"));
        }
        if data.get("changed_by_page").and_then(Value::as_bool) == Some(true) {
            o.insert("note".into(), json!("the page shortened or reformatted the value"));
        }
        if target.typed {
            o.insert("typed_by_the_person".into(), json!(true));
            o.insert("kept_in_vault".into(), json!(save && saved_note.is_none()));
        }
        if let Some(n) = saved_note {
            o.insert("kept_note".into(), json!(n));
        }
        if went_ahead {
            o.insert("approval".into(), json!(uses::WENT_AHEAD));
        }
    }
    out
}

mod card;

#[cfg(test)]
mod tests;
