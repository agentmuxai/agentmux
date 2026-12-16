// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! `POST /api/v1/vault/import`: an agent has the Vault copy a secret from AWS Secrets Manager into an entry
//! (docs/specs/SPEC_VAULT_PARITY_ENTRY_HISTORY_REASONS_AND_IMPORT_2026_11_06.md §7).
//!
//! The arguments are checked first. Nobody is asked (the history line is the record), except for a login the agent asks to
//! have shared with it: the share is a use, and its card is asked once (Allow once or Deny, never Always, and silence
//! denies). srv reads the secret with the host's AWS CLI, and only ids and names come back. A container agent reads
//! under a broker session for the grant it names; a native agent under the host's own AWS setup.

use std::time::Duration;

use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde::Deserialize;
use serde_json::{json, Value};

use super::AppState;
use crate::backend::vault::aws_import::{self, ImportRequest, Plan, Target, Via, SERVICE};
use crate::backend::vault::uses::{Decision, Ended, UseImport, UseRequest};
use crate::identity::aws_broker::mint::HostRunner;
use crate::identity::aws_broker::request::{credentials_for, Ask};
use crate::identity::aws_broker::{policy, sessions};

/// How long the person has to answer by default, and at most.
pub(super) const ANSWER_WAIT: Duration = Duration::from_secs(120);
pub(super) const ANSWER_WAIT_MAX: Duration = Duration::from_secs(600);

#[derive(Debug, Deserialize)]
pub(crate) struct ImportBody {
    #[serde(flatten)]
    request: ImportRequest,
    #[serde(default)]
    auth: Option<agentmux_common::api_types::UiAutomationAuth>,
    #[serde(default)]
    wait_secs: Option<u64>,
}

pub(super) fn error(status: StatusCode, message: impl Into<String>) -> Response {
    (status, Json(json!({ "error": message.into() }))).into_response()
}

/// Who is asking, as the request's signed identity proves: the agent's id, its pane, its slug and whether it runs in a
/// container. An unproven request, or an agent AgentMux has no row for, is refused with the reason.
pub(super) struct Who {
    pub(super) agent: String,
    pub(super) pane: String,
    pub(super) slug: String,
    pub(super) uid: String,
    pub(super) container: bool,
}

/// `what` is the action asked for (`import`, `check`) and `records` what the Vault's record of it names.
pub(super) fn asker(
    state: &AppState,
    caller: Option<&super::caller::Caller>,
    auth: Option<&agentmux_common::api_types::UiAutomationAuth>,
    what: &str,
    records: &str,
) -> Result<Who, Response> {
    let refuse = |why: String| error(StatusCode::FORBIDDEN, format!("{what} needs to know which agent asks (its token or its signed identity): {why}"));
    let Some(auth) = auth else { return Err(refuse(format!("the Vault records {records}"))) };
    let pane = super::ui_handlers::verified_block_id(state, caller, auth).map_err(refuse)?;
    let agent: String = auth.agent_id.chars().take(64).collect();
    let uid = crate::backend::reactive::handler::get_global_handler().get_agent(&auth.agent_id).and_then(|r| r.uid);
    let def = uid.as_deref().and_then(|u| state.mstore.agent_def_get(u).ok().flatten());
    let Some(def) = def else { return Err(error(StatusCode::FORBIDDEN, format!("{what} couldn't tell which agent this is"))) };
    Ok(Who { agent, pane, slug: def.slug.clone(), uid: uid.unwrap_or_default(), container: def.runtime().is_container() })
}

/// Whether the person left an import's share ticked: `None` for a use with no share on it, and for a no. The card
/// sends the tick explicitly; an approval that sends none (a surface that doesn't draw the share line) shares nothing.
pub(super) fn ticked_share(request: &UseRequest, share: Option<&Value>, decision: Decision) -> Option<bool> {
    if decision == Decision::Deny || !request.import.as_ref().is_some_and(|i| i.share) {
        return None;
    }
    Some(share.and_then(Value::as_bool).unwrap_or(false))
}

/// What became of the share an import asked for: whether it was made, and what the agent is told. The login is saved
/// either way.
pub(super) async fn share_made(state: &AppState, who: &Who, id: &str, ticked: bool) -> (bool, String) {
    if !ticked {
        return (false, "the share was not ticked (left unticked, or the approval sent no tick): the login is saved and not shared with you".into());
    }
    let (store, id, uid) = (state.identity_store.clone(), id.to_string(), who.uid.clone());
    match tokio::task::spawn_blocking(move || crate::backend::vault::shares::add(&store, &id, &uid)).await {
        Ok(Ok(_)) => (true, "shared with you: sign in to the site with Browser signin, which asks the person the first time".into()),
        Ok(Err(why)) => (false, format!("the login is saved and not shared: {why}")),
        Err(e) => (false, format!("the login is saved and not shared: {e}")),
    }
}

/// What an import writes, as the pace counts it: a new entry, or a new value for one that exists.
pub(super) fn act_of(target: &Target) -> crate::backend::vault::pace::Act {
    use crate::backend::vault::pace::Act;
    match target {
        Target::Replace { id, .. } => Act::Replace(id.clone()),
        Target::New { .. } | Target::Link { .. } => Act::New,
    }
}

/// The question for the person about an import that makes a login to be shared with the agent: the secret, where it goes,
/// what the agent says it is for, and the share.
fn card(plan: &Plan, who: &Who) -> UseRequest {
    let replaces = matches!(plan.target, Target::Replace { .. });
    UseRequest {
        id: uuid::Uuid::new_v4().to_string(),
        agent: who.agent.clone(),
        block_id: who.pane.clone(),
        entry_id: plan.entry_id().to_string(),
        entry_label: plan.label().to_string(),
        what: "secret".into(),
        offer_always: false,
        reason: "an agent asked to copy a secret into your Vault".into(),
        agent_reason: plan.reason.clone(),
        kind: plan.kind().to_string(),
        requested_ms: agentmux_common::time::now_ms_u64(),
        import: Some(UseImport {
            service: SERVICE.into(),
            secret: plan.source.aws_secret_id.clone(),
            key: plan.source.key.clone().unwrap_or_default(),
            region: plan.source.region.clone().unwrap_or_default(),
            profile: plan.source.profile.clone().unwrap_or_default(),
            grant: who.container,
            vault: plan.vault_name.clone(),
            replaces,
            user_key: plan.source.user_key.clone().unwrap_or_default(),
            site: plan.site().to_string(),
            share: plan.share,
        }),
        ..Default::default()
    }
}

fn headline(plan: &Plan, who: &Who) -> String {
    format!("{} wants to copy a secret from {SERVICE} into your Vault as {}", who.agent, plan.label())
}

/// What the agent is told when the card didn't end in a yes: silence is a no for an import, whatever the kind.
pub(super) fn not_allowed(ended: Ended) -> String {
    match ended {
        Ended::Expired => "nobody answered, and a copy of a secret needs a yes: nothing was copied; ask the person".to_string(),
        other => other.refusal("nothing was copied"),
    }
}

/// The arguments checked, and for a container agent the grant it names, before anyone is asked.
async fn checked(state: &AppState, body: &ImportBody, who: &Who) -> Result<Plan, Response> {
    let (store, agent) = (state.identity_store.clone(), who.agent.clone());
    let req = body.request.clone();
    let plan = tokio::task::spawn_blocking(move || aws_import::check(&store, &req, &agent))
        .await
        .map_err(|e| error(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?
        .map_err(|e| error(StatusCode::BAD_REQUEST, e))?;
    if who.container {
        let current = tokio::task::spawn_blocking(policy::current).await.unwrap_or_else(|e| Err(e.to_string()));
        aws_import::check_grant(&current, plan.source.profile.as_deref(), &who.slug).map_err(|e| error(StatusCode::FORBIDDEN, e))?;
    }
    Ok(plan)
}

/// An import over the agent's pace: the agent is told when there is room, and a line records it only within the allowance of
/// such lines (an agent that keeps asking cannot fill an entry's history).
pub(super) fn pace_refused(state: &AppState, plan: &Plan, who: &Who, why: String) -> Response {
    if crate::backend::vault::pace::may_note_refusal(&who.agent) {
        return refused(state, plan, who, "refused: pace", StatusCode::TOO_MANY_REQUESTS, why);
    }
    error(StatusCode::TOO_MANY_REQUESTS, why)
}

/// Records what became of an import that stored nothing, and tells the agent.
fn refused(state: &AppState, plan: &Plan, who: &Who, outcome: &str, status: StatusCode, said: String) -> Response {
    aws_import::note(&state.identity_store, plan, plan.entry_id(), plan.label(), &who.agent, outcome);
    super::vault_handlers::publish(state);
    error(status, said)
}

/// How the CLI is given credentials: the host's own, or a session minted for the container agent's grant `profile`
/// (the broker's checks, hourly cap and Audit row apply as for any mint, with the agent's reason).
pub(super) async fn credentials(state: &AppState, who: &Who, profile: &str, reason: &str) -> Result<Option<crate::identity::aws_broker::mint::Minted>, String> {
    if !who.container {
        return Ok(None);
    }
    let current = tokio::task::spawn_blocking(policy::current).await.unwrap_or_else(|e| Err(e.to_string()));
    let ask = Ask { agent_uid: &who.uid, agent_slug: &who.slug, in_container: true, profile, reason: Some(reason), tag: None, seconds: None };
    match credentials_for(current, sessions::global(), &HostRunner, &ask, chrono::Utc::now()).await {
        Ok(granted) => {
            super::app_api::aws_credentials::audit_granted(state, &who.slug, &who.uid, &granted);
            Ok(Some(granted.creds))
        }
        Err(refusal) => {
            super::app_api::aws_credentials::audit_refused(state, &who.slug, &who.uid, ask.profile, &refusal);
            Err(refusal.text())
        }
    }
}

/// `POST /api/v1/vault/import`
pub(crate) async fn handle_vault_import(State(state): State<AppState>, caller: Option<axum::Extension<super::caller::Caller>>, Json(body): Json<ImportBody>) -> Response {
    let who = match asker(&state, caller.as_deref(), body.auth.as_ref(), "import", "who copied each secret") {
        Ok(who) => who,
        Err(refusal) => return refusal,
    };
    let plan = match checked(&state, &body, &who).await {
        Ok(plan) => plan,
        Err(refusal) => return refusal,
    };
    let spent = [act_of(&plan.target)];
    if let Err(why) = crate::backend::vault::pace::admit(&who.agent, &spent) {
        return pace_refused(&state, &plan, &who, why);
    }
    let response = import_admitted(&state, &body, &who, &plan).await;
    if !response.status().is_success() {
        // Nothing was stored: a call that failed does not use up the agent's pace.
        crate::backend::vault::pace::refund(&who.agent, &spent);
    }
    response
}

/// The rest of an import the pace let through.
async fn import_admitted(state: &AppState, body: &ImportBody, who: &Who, plan: &Plan) -> Response {
    // Nobody is asked to allow a copy of a secret: the history line is the record. The share of the new login (it is used
    // only on the site it was saved for, and its first sign-in asks as any value an agent set) goes ahead with it, unless the
    // person turned every card back on: then the share is asked for, with the tick, as before (spec §3, A10).
    let mut answer = None;
    let asked = plan.share && !crate::backend::vault::no_card::shares_need_no_card();
    if asked {
        let wait = body.wait_secs.map(Duration::from_secs).unwrap_or(ANSWER_WAIT).min(ANSWER_WAIT_MAX);
        let (ended, said) = super::vault_ask::ask(state, &who.pane, card(plan, who), wait, &headline(plan, who)).await;
        if !ended.allowed() {
            return refused(state, plan, who, ended.outcome(), StatusCode::FORBIDDEN, not_allowed(ended));
        }
        answer = said;
    }
    let minted = match credentials(state, who, plan.source.profile.as_deref().unwrap_or_default(), &plan.reason).await {
        Ok(minted) => minted,
        Err(why) => return refused(state, plan, who, "failed", StatusCode::SERVICE_UNAVAILABLE, why),
    };
    let via = minted.as_ref().map_or(Via::Host, Via::Session);
    match aws_import::perform(&state.identity_store, &HostRunner, plan, via, &who.agent).await {
        Ok(done) => {
            let mut out = json!({ "status": "imported", "id": done.id, "label": done.label, "vault": done.vault });
            // A site the agent chose for a login made from a value another service gave is not set on its word: it is filed for
            // the super agent's review and the person's veto, and the share waits for it.
            let site_held = !done.held.is_empty();
            if site_held {
                let updated = crate::backend::vault::inspect::Updated { id: done.id.clone(), label: done.label.clone(), held: done.held.clone(), changed: Vec::new() };
                out["site_note"] = json!(super::vault_place_hold::file(state, &who.agent, &who.uid, &updated, &plan.reason, None).await);
                out["shared"] = json!(false);
                out["share_note"] = json!("not shared yet: the site waits for review; share it afterwards with Vault share");
            }
            if plan.share && !site_held {
                let ticked = !asked || answer.as_ref().and_then(|a| a.share) == Some(true);
                let (shared, said) = share_made(state, who, &done.id, ticked).await;
                out["shared"] = json!(shared);
                out["share_note"] = json!(said);
            }
            super::vault_handlers::publish(state);
            Json(out).into_response()
        }
        Err(why) => refused(state, plan, who, "failed", StatusCode::BAD_GATEWAY, why),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::vault::aws_import::{Source, Target};

    fn plan(replaces: bool) -> Plan {
        let target = if replaces {
            Target::Replace { id: "api-key-stripe".into(), created_at: 1, kind: "api-key", part: "value", label: "Stripe".into(), vault_id: "personal".into() }
        } else {
            Target::New { kind: "api-key", part: "value", label: "Staging database".into(), fields: Default::default(), vault_id: "personal".into() }
        };
        Plan {
            source: Source { aws_secret_id: "staging/db".into(), key: Some("db.password".into()), user_key: None, region: Some("eu-west-1".into()), profile: Some("work-read".into()) },
            target,
            vault_name: "Personal".into(),
            reason: "copy the staging database password for task 28071".into(),
            refs: vec![],
            share: false,
        }
    }

    fn who() -> Who {
        Who { agent: "builder".into(), pane: "block-1".into(), slug: "builder".into(), uid: "uid-1".into(), container: false }
    }

    #[test]
    fn the_card_names_the_secret_the_vault_and_what_the_agent_says_and_offers_no_always() {
        let in_container = super::card(&plan(false), &Who { container: true, ..who() });
        let card = card(&plan(false), &who());
        let import = card.import.as_ref().unwrap();
        assert_eq!((import.service.as_str(), import.secret.as_str(), import.key.as_str(), import.region.as_str(), import.vault.as_str()), (SERVICE, "staging/db", "db.password", "eu-west-1", "Personal"));
        assert!(!import.replaces && !card.offer_always && !card.needs_value);
        assert_eq!((import.profile.as_str(), import.grant), ("work-read", false), "the card says which AWS login the read runs under");
        assert!(in_container.import.unwrap().grant, "a container agent's profile is a grant");
        assert_eq!((card.agent_reason.as_str(), card.block_id.as_str(), card.entry_id.as_str()), ("copy the staging database password for task 28071", "block-1", ""));
    }

    #[test]
    fn a_login_imports_card_names_its_user_key_and_its_share_and_only_a_share_has_a_tick_to_answer() {
        let mut login = plan(false);
        login.source.user_key = Some("db.user".into());
        login.share = true;
        if let Target::New { kind, part, fields, .. } = &mut login.target {
            *kind = "login";
            *part = "password";
            fields.insert("site".into(), "https://intranet.example.com".into());
        }
        let card = card(&login, &who());
        let import = card.import.as_ref().unwrap();
        assert_eq!((import.user_key.as_str(), import.site.as_str(), import.share), ("db.user", "https://intranet.example.com", true));
        let tick = |card: &UseRequest, share: Option<bool>, decision| ticked_share(card, share.map(|s| json!(s)).as_ref(), decision);
        assert_eq!(tick(&card, None, Decision::Once), Some(false), "an approval that sends no tick shares nothing");
        assert_eq!(tick(&card, Some(true), Decision::Once), Some(true));
        assert_eq!(tick(&card, Some(false), Decision::Once), Some(false));
        assert_eq!(tick(&card, Some(false), Decision::Deny), None, "a no shares nothing and has no tick");
        let plain = super::card(&plan(false), &who());
        assert_eq!((plain.import.as_ref().unwrap().share, tick(&plain, Some(false), Decision::Once)), (false, None), "an import with no share has nothing to untick");
    }

    #[test]
    fn silence_on_an_import_says_it_needed_a_yes_not_that_an_id_or_card_did() {
        let said = not_allowed(Ended::Expired);
        assert!(said.contains("needs a yes") && said.contains("nothing was copied") && !said.contains("ID or card"), "{said}");
        assert_eq!(not_allowed(Ended::Denied), "the person said no: nothing was copied");
    }

    #[test]
    fn an_import_is_a_new_entry_or_a_replacement_for_the_pace_and_a_share_card_never_goes_ahead_on_silence() {
        use crate::backend::vault::pace::Act;
        assert_eq!(act_of(&plan(false).target), Act::New);
        assert_eq!(act_of(&plan(true).target), Act::Replace("api-key-stripe".into()));
        // An api-key use goes ahead on silence; the card an import asks (for its share) never does.
        assert!(crate::backend::vault::uses::goes_ahead_on_silence("api-key", false));
        for plan in [plan(false), plan(true)] {
            assert!(!crate::backend::vault::uses::goes_ahead(&card(&plan, &who())));
        }
    }
}
