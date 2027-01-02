use super::*;
use crate::server::api_error::ApiError;

/// `identity.self.accounts` and `identity.self.unlink`: the agent asking.
#[derive(Debug, serde::Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct IdentitySelfAccountsReq {
    pub agent_id: String,
}

/// `identity.self.accounts`: the provider accounts linked to the agent, with no secrets.
#[derive(Debug, Clone, serde::Serialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct IdentitySelfAccountsResult {
    pub accounts: Vec<IdentitySelfAccount>,
}

/// One linked account in `IdentitySelfAccountsResult`.
#[derive(Debug, Clone, serde::Serialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct IdentitySelfAccount {
    pub account_id: String,
    pub provider: String,
    pub name: String,
    pub kind: String,
    pub status: String,
    pub masked_tail: String,
    #[ts(type = "number")]
    pub updated_at: i64,
}

/// `identity.account.upsert`: an account for the agent's own use, created or updated, and linked.
#[derive(Debug, serde::Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
#[serde(rename_all = "snake_case")]
pub struct IdentityAccountUpsertReq {
    pub agent_id: String,
    pub provider: String,
    pub name: String,
    #[serde(default)]
    #[ts(as = "Option<String>", optional)]
    pub kind: String,
    pub secret: String,
    #[serde(default)]
    #[ts(as = "Option<bool>", optional)]
    pub validate: bool,
    #[serde(default)]
    #[ts(as = "Option<String>", optional)]
    pub account_id: String,
}

/// `identity.account.upsert`: the account as stored, and the validation result when one was asked for.
#[derive(Debug, Clone, serde::Serialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct IdentityAccountUpsertResult {
    pub account_id: String,
    pub provider: String,
    pub name: String,
    #[ts(type = r#""valid" | "invalid" | "unknown""#)]
    pub status: String,
    pub masked_tail: String,
    pub valid: bool,
    pub error: Option<String>,
}

/// `identity.account.validate`: a stored account to probe, or a provider and secret to probe ad hoc.
#[derive(Debug, Default, serde::Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
#[serde(rename_all = "snake_case")]
pub struct IdentityAccountValidateReq {
    #[serde(default)]
    #[ts(as = "Option<String>", optional)]
    pub agent_id: String,
    #[serde(default)]
    #[ts(as = "Option<String>", optional)]
    pub account_id: String,
    #[serde(default)]
    #[ts(as = "Option<String>", optional)]
    pub provider: String,
    #[serde(default)]
    #[ts(as = "Option<String>", optional)]
    pub secret: String,
}

/// `identity.account.validate`: whether the provider accepted the key.
#[derive(Debug, Clone, serde::Serialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct IdentityAccountValidateResult {
    pub valid: bool,
    #[ts(type = r#""valid" | "invalid""#)]
    pub status: String,
    pub masked_tail: String,
    pub error: Option<String>,
}

impl IdentityAccountValidateResult {
    fn of(outcome: crate::identity::key_validator::ValidationOutcome, masked_tail: String) -> Self {
        IdentityAccountValidateResult {
            valid: outcome.valid,
            status: if outcome.valid { "valid" } else { "invalid" }.to_string(),
            masked_tail,
            error: outcome.error,
        }
    }
}

/// `identity.self.unlink`: the provider whose account to unlink from the agent.
#[derive(Debug, serde::Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct IdentitySelfUnlinkReq {
    pub agent_id: String,
    pub provider: String,
}

/// `identity.self.unlink`: whether a link was removed.
#[derive(Debug, Clone, serde::Serialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct IdentitySelfUnlinkResult {
    pub unlinked: bool,
}

/// `identity.account.set_address`: the address typed for an account whose sign-in reports none; empty takes it off.
#[derive(Debug, Clone, serde::Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct IdentityAccountSetAddressReq {
    pub account_id: String,
    pub email: String,
}

/// `identity.account.set_address`: the typed address as it now stands.
#[derive(Debug, Clone, serde::Serialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct IdentityAccountSetAddressResult {
    pub account_id: String,
    pub email: Option<String>,
}

fn register_identity_account_set_address(engine: &Arc<WshRpcEngine>, state: &AppState) {
    let state = state.clone();
    engine.register_typed(COMMAND_IDENTITY_ACCOUNT_SET_ADDRESS, move |req: IdentityAccountSetAddressReq, ctx| {
        let state = state.clone();
        async move {
            if ctx.agent_id.is_empty() {
                ctx.operator_only("only the AgentMux window or an agent sets an account's address")?;
            }
            // Who added it is kept beside it, so the chip can say so.
            let by = Some(ctx.agent_id.clone()).filter(|agent| !agent.is_empty());
            tokio::task::spawn_blocking(move || set_address(&state, &req, by.as_deref())).await.map_err(|e| e.to_string())?
        }
    });
}

/// BLOCKING (store writes). Never logs or repeats the address.
pub(crate) fn set_address(state: &AppState, req: &IdentityAccountSetAddressReq, by: Option<&str>) -> Result<IdentityAccountSetAddressResult, String> {
    let fail = |why: &str| format!("identity.account.set_address: {why}");
    let wanted = crate::backend::storage::identities::typed_address(&req.email).map_err(fail)?;
    let account = state.id_store.identity_get(&req.account_id).map_err(|e| fail(&e.to_string()))?.ok_or_else(|| fail("no such account"))?;
    if wanted.is_some() && !crate::backend::storage::identities::takes_typed_address(&account) {
        return Err(fail("only a browser sign-in takes an address; an API key goes by its name"));
    }
    let reported = account.context.get("email").and_then(|e| e.as_str()).is_some_and(|e| e.contains('@'));
    if reported && wanted.is_some() {
        return Err(fail("the provider reports this account's address, which stands"));
    }
    let typed = wanted.as_deref().map(|address| (address, by));
    state.id_store.identity_set_typed_address_with_mirror(&state.identity_store, &req.account_id, typed).map_err(|e| fail(&e.to_string()))?;
    state.broker.publish_event::<crate::backend::mps_events::IdentityAccountsChanged>(&(), vec![], 0);
    Ok(IdentityAccountSetAddressResult { account_id: req.account_id.clone(), email: wanted })
}

pub fn register(engine: &Arc<WshRpcEngine>, state: &AppState) {
    register_identity_account_set_address(engine, state);
    register_identity_self_accounts(engine, state);
    register_identity_account_upsert(engine, state);
    register_identity_account_validate(engine, state);
    register_identity_self_unlink(engine, state);
}

fn register_identity_self_accounts(engine: &Arc<WshRpcEngine>, state: &AppState) {
    let state = state.clone();
    engine.register_typed(COMMAND_IDENTITY_SELF_ACCOUNTS, move |req: IdentitySelfAccountsReq, ctx| {
        let state = state.clone();
        async move {
            check_s1(&state.mstore, &ctx, &req.agent_id)?;
            identity_self_accounts_impl(&state, &req.agent_id).await.map_err(|e| e.to_string())
        }
    });
}

fn register_identity_account_upsert(engine: &Arc<WshRpcEngine>, state: &AppState) {
    let state = state.clone();
    engine.register_typed(COMMAND_IDENTITY_ACCOUNT_UPSERT, move |req: IdentityAccountUpsertReq, ctx| {
        let state = state.clone();
        async move { identity_account_upsert(&state, &ctx, req).await }
    });
}

/// `identity.account.upsert`: store the secret, optionally probe it, record the account and point the agent's
/// provider link at it.
pub(crate) async fn identity_account_upsert(
    state: &AppState,
    ctx: &RpcContext,
    req: IdentityAccountUpsertReq,
) -> Result<IdentityAccountUpsertResult, String> {
    check_s1(&state.mstore, ctx, &req.agent_id)?;
    if req.secret.is_empty() {
        return Err("identity.account.upsert: secret must not be empty".to_string());
    }

    // The link table is keyed by definition id; req.agent_id is
    // the S1 slug. Resolve once, use for every link-table call
    // below. See resolve_agent_definition_id (mod.rs) for the
    // two failure modes writing the slug causes.
    let def_id = resolve_agent_definition_id(state, &req.agent_id)
        .map_err(|e| format!("identity.account.upsert: {e}"))?;

    let is_new = req.account_id.is_empty();
    let account_id = if is_new { uuid::Uuid::new_v4().to_string() } else { owned_account_id(state, &def_id, &req)? };

    // The name first: a key that cannot be saved under it is not stored.
    let named = account_to_store(state, &req, &account_id, "", "");
    let stored = state.id_store.identity_list(None).map_err(|e| format!("identity.account.upsert: {e}"))?;
    if let Some(why) = crate::backend::storage::identities::key_name_refusal(&named, &stored) {
        return Err(format!("identity.account.upsert: {why}"));
    }

    // Step 1: store in keychain unconditionally.
    {
        let aid = account_id.clone();
        let key = req.secret.clone();
        tokio::task::spawn_blocking(move || crate::identity::secret_store::put(&aid, &key))
            .await
            .map_err(|e| format!("identity.account.upsert: keychain task: {e}"))?
            .map_err(|e| format!("identity.account.upsert: keychain: {e}"))?;
    }

    // Step 1b: optional provider probe (validate controls this only).
    let masked_tail = crate::identity::key_validator::masked_tail(&req.secret);
    let (status, valid, error_msg) = if req.validate {
        let outcome = crate::identity::key_validator::validate(&req.provider, &req.secret).await;
        if outcome.valid {
            ("valid".to_string(), true, None)
        } else {
            ("invalid".to_string(), false, outcome.error)
        }
    } else {
        ("unknown".to_string(), false, None)
    };

    let account = account_to_store(state, &req, &account_id, &masked_tail, &status);
    store_account(state, &account, is_new).await?;
    if !is_new {
        if let Err(e) = state.id_store.identity_set_typed_address_with_mirror(&state.identity_store, &account_id, None) {
            tracing::warn!(target: "identity", account_id = %account_id, error = %e, "identity.account.upsert: typed address not removed");
        }
    }
    link_account(state, &def_id, (&account_id, valid), &req.provider, is_new).await?;
    announce_account(state, &req.agent_id, &account_id, valid);

    Ok(IdentityAccountUpsertResult {
        account_id,
        provider: req.provider,
        name: req.name,
        status,
        masked_tail,
        valid,
        error: error_msg,
    })
}

/// Ownership check: the supplied account_id must already be
/// linked to the calling agent, so callers can't overwrite
/// another agent's credentials by guessing a UUID.
fn owned_account_id(state: &AppState, def_id: &str, req: &IdentityAccountUpsertReq) -> Result<String, String> {
    let links = state
        .identity_store
        .agent_identity_list_for_agent(def_id)
        .map_err(|e| format!("identity.account.upsert: {e}"))?;
    if !links.iter().any(|l| l.account_id == req.account_id) {
        return Err("FORBIDDEN: account not linked to this agent".to_string());
    }
    Ok(req.account_id.clone())
}

/// The account row to write: a new one, or the existing one with its creation time and context kept.
fn account_to_store(
    state: &AppState,
    req: &IdentityAccountUpsertReq,
    account_id: &str,
    masked_tail: &str,
    status: &str,
) -> IdentityAccount {
    let now = agentmux_common::time::now_ms();
    let existing = state.id_store.identity_get(account_id).ok().flatten();
    let created_at = existing.as_ref().map(|a| a.created_at).filter(|&c| c != 0).unwrap_or(now);

    let mut context = json!({ "masked_tail": masked_tail });
    if let serde_json::Value::Object(ref mut m) = context {
        if let Some(existing_ctx) = existing.as_ref().map(|a| &a.context) {
            if let Some(obj) = existing_ctx.as_object() {
                for (k, v) in obj {
                    m.entry(k).or_insert_with(|| v.clone());
                }
            }
        }
    }

    IdentityAccount {
        id: account_id.to_string(),
        name: req.name.trim().to_string(),
        provider: req.provider.clone(),
        kind: if req.kind.is_empty() { "api_key".to_string() } else { req.kind.clone() },
        display_name: String::new(),
        secret_ref: crate::backend::storage::identities::SecretRef::Keychain {
            service: crate::identity::secret_store::SERVICE.to_string(),
            account: crate::identity::secret_store::account_key(account_id),
        },
        context,
        status: status.to_string(),
        created_at,
        updated_at: now,
    }
}

/// Step 3 (upsert DB). Compensate on failure for new accounts.
/// identity_upsert_with_mirror, not plain identity_upsert:
/// without the mirror write, an account created/updated after the fix shipped still had
/// no fallback entry and reproduced the reported bug on its own next channel switch.
async fn store_account(state: &AppState, account: &IdentityAccount, is_new: bool) -> Result<(), String> {
    if let Err(e) = state.id_store.identity_upsert_with_mirror(&state.identity_store, account) {
        if is_new {
            delete_secret(&account.id).await;
        }
        return Err(format!("identity.account.upsert: db: {e}"));
    }
    Ok(())
}

async fn delete_secret(account_id: &str) {
    let aid = account_id.to_string();
    let _ = tokio::task::spawn_blocking(move || {
        // Both copies go independently: a failed OS delete must not leave the sealed row behind.
        crate::identity::oauth_tokens::delete_sealed_connector_token(&aid);
        crate::identity::secret_store::delete(&aid)?;
        Ok::<(), String>(())
    })
    .await;
}

/// Step 2/4: (re)point the agent's provider link at this account.
/// agent_identity_link's own `ON CONFLICT(agent_id, provider) DO
/// UPDATE` already overwrites whatever account_id was linked
/// before, so no separate unlink is needed for the success path:
/// an unlink that succeeds followed by a link that fails would permanently drop
/// the agent's existing provider link with no compensation (the
/// failure branch below only cleans up for is_new accounts).
pub(crate) async fn link_account(state: &AppState, def_id: &str, (account_id, valid): (&str, bool), provider: &str, is_new: bool) -> Result<(), String> {
    // Read before the link changes (see COMMAND_LINK_AGENT_IDENTITY):
    // a pane left over from an earlier sign-in still carries that
    // account's usage limit, which must not outlive the move.
    let failed = crate::server::account_episodes::failed_panes(&state.mstore, &state.identity_store, def_id, provider);
    if let Err(e) = state.identity_store.agent_identity_link(def_id, account_id, provider) {
        // Only clean up for new accounts — on the update path the
        // account still exists in the DB and may be linked to other providers,
        // so deleting the keychain secret would destroy a valid credential.
        // Delete the just-upserted db_accounts row too, not only the
        // keychain secret: without it a failed link left an orphaned,
        // unlinked account row behind.
        if is_new {
            let _ = state.id_store.identity_delete(account_id);
            delete_secret(account_id).await;
        }
        return Err(format!("identity.account.upsert: link: {e}"));
    }
    crate::backend::model_gateway::pending_route::forget_for_account(&state.mstore, def_id, provider);
    let is_bad = state
        .identity_store
        .identity_get(account_id)
        .ok()
        .flatten()
        .is_some_and(|a| crate::server::account_episodes::is_bad_key(&a));
    if !is_bad {
        // An agent whose last turn failed on the old login is told it is signed in only if this key passed its check.
        crate::server::account_episodes::after_rebind_telling(&state.mstore, &state.identity_store, &state.event_bus, failed, account_id, valid);
    }
    crate::server::account_episodes::refresh_linked_auth_env(&state.mstore, &state.event_bus, &state.identity_store, def_id, account_id, provider);
    Ok(())
}

/// Tell the UI and the watchers that the agent's account changed.
fn announce_account(state: &AppState, agent_id: &str, account_id: &str, valid: bool) {
    state.broker.publish_event::<crate::backend::mps_events::IdentityAccountsChanged>(&(), vec![], 0);
    state.broker.publish_event_for::<crate::backend::mps_events::AgentIdentitiesChanged>(agent_id, &(), vec![], 0);
    let is_bad = state
        .identity_store
        .identity_get(account_id)
        .ok()
        .flatten()
        .is_some_and(|a| crate::server::account_episodes::is_bad_key(&a));
    // A new key the provider accepted proves the account works (#2237).
    if valid {
        crate::server::account_episodes::after_sign_in(account_id);
    } else if !is_bad {
        // Saving a new key value on an account lifts the refused sign-in of the panes on that account,
        // without telling them they are signed in until a check or turn proves it.
        crate::server::account_episodes::clear_signed_out(&state.mstore, &state.identity_store, &state.event_bus, account_id);
        // An agent start-up left stopped for the refused sign-in has no process to try the new key with.
        crate::server::restart_resume::sign_in_returned(state);
    }

    // The subagent watcher can have resolved this agent's config dir before this binding landed and keep
    // watching a stale one (`recheck_config_dir`); re-pointing is a no-op when nothing changed.
    if let Some(watcher) = crate::backend::subagent_watcher::global() {
        watcher.recheck_all_watched_agents();
    }
}

fn register_identity_account_validate(engine: &Arc<WshRpcEngine>, state: &AppState) {
    let state = state.clone();
    engine.register_typed(COMMAND_IDENTITY_ACCOUNT_VALIDATE, move |req: IdentityAccountValidateReq, ctx| {
        let state = state.clone();
        async move { identity_account_validate(&state, &ctx, req).await }
    });
}

/// `identity.account.validate`: probe a stored account, or a provider and secret the caller supplies.
pub(crate) async fn identity_account_validate(
    state: &AppState,
    ctx: &RpcContext,
    req: IdentityAccountValidateReq,
) -> Result<IdentityAccountValidateResult, String> {
    if !req.account_id.is_empty() {
        // Stored-account path: S1 + ownership verification, then probe
        // using the stored keychain secret (shared with the REST path).
        check_s1(&state.mstore, ctx, &req.agent_id)?;
        return identity_account_validate_stored_impl(state, &req.agent_id, &req.account_id).await.map_err(|e| e.to_string());
    }
    if !req.provider.is_empty() && !req.secret.is_empty() {
        // Ad-hoc probe — caller supplies their own secret, nothing
        // stored. WS-only; not exposed over REST/MCP (no inline secret).
        let masked_tail = crate::identity::key_validator::masked_tail(&req.secret);
        let outcome = crate::identity::key_validator::validate(&req.provider, &req.secret).await;
        return Ok(IdentityAccountValidateResult::of(outcome, masked_tail));
    }
    Err("identity.account.validate: provide account_id or (provider + secret)".to_string())
}

fn register_identity_self_unlink(engine: &Arc<WshRpcEngine>, state: &AppState) {
    let state = state.clone();
    engine.register_typed(COMMAND_IDENTITY_SELF_UNLINK, move |req: IdentitySelfUnlinkReq, ctx| {
        let state = state.clone();
        async move { identity_self_unlink(&state, &ctx, req) }
    });
}

/// `identity.self.unlink`: drop the agent's link to its account for one provider.
pub(crate) fn identity_self_unlink(
    state: &AppState,
    ctx: &RpcContext,
    req: IdentitySelfUnlinkReq,
) -> Result<IdentitySelfUnlinkResult, String> {
    let identity_store = &state.identity_store;
    check_s1(&state.mstore, ctx, &req.agent_id)?;

    // Link rows are keyed by definition id, not the S1 slug —
    // unlinking by slug always matched zero rows (silent no-op).
    let def_id = resolve_agent_definition_id(state, &req.agent_id)
        .map_err(|e| format!("identity.self.unlink: {e}"))?;
    let failed = crate::server::account_episodes::failed_panes(&state.mstore, identity_store, &def_id, &req.provider);
    let unlinked = identity_store
        .agent_identity_unlink(&def_id, &req.provider)
        .map_err(|e| format!("identity.self.unlink: {e}"))?;
    // info!, not debug!: the production filter is
    // "agentmuxsrv=info,info" — debug lines never reach the log.
    // Message prefix "identity.unlink:"
    // is part of the `muxlog auth` vocabulary — keep it stable.
    // `unlinked == false` (no link row matched) is logged too:
    // a silent no-op unlink is exactly what an auth stress run
    // needs to see. Both ids logged: link rows are keyed on
    // def_id, not the S1 slug (the historical silent-no-op bug
    // noted above) — a bad slug→def_id resolution is only
    // visible if the log carries both.
    tracing::info!(
        agent_id = %req.agent_id,
        def_id = %def_id,
        provider = %req.provider,
        unlinked,
        "identity.unlink: self-service provider unlink (identity.self.unlink)"
    );
    if unlinked {
        // No account left: whatever limit its panes carried belonged to the one it left.
        crate::server::account_episodes::after_rebind(&state.mstore, &state.identity_store, &state.event_bus, failed, "");
        state.broker.publish_event_for::<crate::backend::mps_events::AgentIdentitiesChanged>(&req.agent_id, &(), vec![], 0);
    }
    Ok(IdentitySelfUnlinkResult { unlinked })
}

pub(crate) async fn identity_self_accounts_impl<'o>(
    state: &AppState,
    owner: impl Into<SelfOwner<'o>>,
) -> Result<IdentitySelfAccountsResult, ApiError> {
    // Link rows are keyed by definition id, not the S1 slug callers
    // authenticate with — see resolve_agent_definition_id. Identity M4c-2c:
    // an attributed caller's is its own row's (`SelfOwner`).
    let def_id = owner.into().owner_id(&state.mstore).map_err(|e| e.under("identity.self.accounts"))?;
    let links = state.identity_store.agent_identity_list_for_agent(&def_id)
        .map_err(|e| format!("identity.self.accounts: {e}"))?;
    let mut accounts = Vec::new();
    for link in &links {
        // A malformed `secret_ref` on ONE linked account must not hide this
        // agent's other, perfectly readable accounts — the same "one bad row
        // hides everything" bug class `identity_list` was fixed for (#2419),
        // just reachable through this separate per-agent lookup too. Skip and
        // log rather than `?`-propagate.
        // resolve_account (WITH the global-mirror fallback), not
        // resolve_account_for_spawn: without the fallback a migrated/continuing
        // account showed as "missing" here (#2632).
        //
        // CAVEAT (#2878): this is NO LONGER
        // consistent with the spawn path. `inject.rs` now uses
        // `resolve_account_for_spawn`, which deliberately has no fallback, so an
        // oauth-class account resolvable ONLY via the mirror is listed here yet
        // refused at spawn with `MissingCredentials` (an api-key-class one is
        // silently skipped instead). That divergence is deliberate — a listing
        // should describe what exists rather than silently hide it, and hiding
        // it would reproduce exactly the "my account vanished" confusion #2632
        // fixed — but it is a real UX gap: nothing in this payload tells the
        // caller the account can't satisfy a spawn in THIS channel. Logged
        // below so it is at least observable; surfacing it in the payload (and
        // in Connectors) is tracked as follow-up, not silently assumed fine. See
        // ANALYSIS_PER_CHANNEL_AUTH_BYPASSES_2026_08_31 §6.
        match crate::identity::resolver::resolve_account(&state.id_store, &state.identity_store, &link.account_id) {
            Ok(Some((acct, account_store))) => {
                // Observability for the divergence documented above: this
                // account exists only in the always-global mirror, so a spawn in
                // this channel will not accept it.
                if !std::sync::Arc::ptr_eq(&account_store, &state.id_store) {
                    tracing::warn!(
                        target: "identity",
                        account_id = %acct.id,
                        agent_id = %def_id,
                        provider = %acct.provider,
                        "identity.self.accounts: account resolved only via the global mirror; it will NOT satisfy a spawn in this channel (per-channel auth enforcement)"
                    );
                }
                let masked_tail = acct.context.get("masked_tail")
                    .and_then(|v| v.as_str()).unwrap_or("").to_string();
                accounts.push(IdentitySelfAccount {
                    account_id: acct.id, provider: acct.provider, name: acct.name,
                    kind: acct.kind, status: acct.status, masked_tail,
                    updated_at: acct.updated_at,
                });
            }
            Ok(None) => {
                // Link points at a since-deleted account — skip silently.
            }
            Err(e) => {
                tracing::warn!(
                    target: "identity",
                    account_id = %link.account_id,
                    agent_id = %def_id,
                    error = %e,
                    "identity.self.accounts: skipping unreadable linked account",
                );
            }
        }
    }
    Ok(IdentitySelfAccountsResult { accounts })
}

/// Validate one of the agent's own linked accounts by probing the provider with
/// the stored keychain secret. Ownership is verified (the account must be linked
/// to `agent_id`) before the secret is read.
pub(crate) async fn identity_account_validate_stored_impl<'o>(
    state: &AppState,
    owner: impl Into<SelfOwner<'o>>,
    account_id: &str,
) -> Result<IdentityAccountValidateResult, ApiError> {
    // Link rows are keyed by definition id, not the S1 slug — without the
    // resolution this ownership check always saw zero links and rejected.
    // Identity M4c-2c: an attributed caller's is its own row's, so it can
    // no longer live-probe a same-named agent's stored secret.
    let def_id = owner.into().owner_id(&state.mstore).map_err(|e| e.under("identity.account.validate"))?;
    let links = state.identity_store.agent_identity_list_for_agent(&def_id)
        .map_err(|e| format!("identity.account.validate: {e}"))?;
    if !links.iter().any(|l| l.account_id == account_id) {
        return Err(ApiError::refused("FORBIDDEN: account not linked to this agent"));
    }
    // resolve_account (WITH the global-mirror fallback) — same reagentx P1
    // review as identity_self_accounts_impl above.
    //
    // CAVEAT since 2026-08-31 (reagent P2 on PR #2878): "consistently with the
    // spawn path" is no longer true — the spawn path dropped this fallback. What
    // this RPC answers is narrower than it looks: it validates the CREDENTIAL
    // (is the key live at the provider), not whether a spawn in this channel
    // would accept the account. A cross-channel-only account can therefore come
    // back `valid: true` and still be refused at spawn. Kept as-is because the
    // credential-validity answer is genuinely correct and callers use it to
    // check a key, not to predict a spawn — but do not read `valid` as
    // "this agent can launch". See the note in identity_self_accounts_impl.
    let (acct, account_store) = crate::identity::resolver::resolve_account(&state.id_store, &state.identity_store, account_id)
        .map_err(|e| format!("identity.account.validate: {e}"))?
        .ok_or_else(|| ApiError::not_found(format!("identity.account.validate: account {account_id} not found")))?;
    // An OAuth account is validated by its access token, refreshed first when
    // it is near expiry; a grant the provider dropped answers "Reconnect
    // needed" (and marks the account) rather than probing a dead token.
    if acct.kind == "oauth" && matches!(acct.secret_ref, crate::backend::storage::identities::SecretRef::Keychain { .. }) {
        use crate::identity::oauth_tokens::{access_token_for, ConnectorTokens, LiveHttp};
        let token = match access_token_for(&LiveHttp, &ConnectorTokens, &state.id_store, &state.identity_store, &acct, Some(&state.id_store)).await {
            Ok(t) => t,
            Err(e) => return Ok(IdentityAccountValidateResult {
                valid: false,
                status: "invalid".to_string(),
                masked_tail: String::new(),
                error: Some(e),
            }),
        };
        let tail = crate::identity::key_validator::masked_tail(&token);
        let outcome = crate::identity::key_validator::validate(&acct.provider, &token).await;
        return Ok(proven(account_id, IdentityAccountValidateResult::of(outcome, tail)));
    }
    // A CLI sign-in keeps its tokens in its own credentials file, with no stored key to check at the
    // provider: say what the file reads instead of failing on the missing key (#47468).
    if let crate::backend::storage::identities::SecretRef::OAuthConfigDir { dir } = &acct.secret_ref {
        let provider = crate::backend::providers::resolve_provider_alias(&acct.provider);
        let Some(probe) = crate::identity::resolver::probe_oauth_status(provider, dir, agentmux_common::time::now_ms()) else {
            return Ok(IdentityAccountValidateResult {
                valid: false,
                status: acct.status.clone(),
                masked_tail: String::new(),
                error: Some("validate does not apply: this is a CLI sign-in with no stored key, and its credentials cannot be read here".to_string()),
            });
        };
        use crate::identity::resolver::OAuthProbeStatus;
        // Only an unexpired token proves the login: an expired access token is the very thing a pane
        // was refused on, and a pass here clears its agents' signed-out state.
        let valid = probe == OAuthProbeStatus::Valid;
        let error = match probe {
            OAuthProbeStatus::Valid => None,
            OAuthProbeStatus::Expired => Some("this is a CLI sign-in with no stored key: its access token has expired and renews the next time the CLI uses it".to_string()),
            OAuthProbeStatus::NeedsReauth => Some("this is a CLI sign-in with no stored key: its credentials file holds no token, so it needs a sign-in".to_string()),
        };
        let result = IdentityAccountValidateResult { valid, status: probe.as_str().to_string(), masked_tail: String::new(), error };
        // Only Claude's probe reads the token's expiry; the others call a refresh token or key valid
        // whatever its age, which does not prove a pane's refused login works.
        if provider != "claude" {
            return Ok(result);
        }
        return Ok(proven(account_id, result));
    }
    let (aid, secret_ref, vault) = (account_id.to_string(), acct.secret_ref.clone(), state.identity_store.clone());
    let plaintext = tokio::task::spawn_blocking(move || match &secret_ref {
        crate::backend::storage::identities::SecretRef::Vault { .. } => crate::backend::vault::account_key::read(&vault, &aid, &secret_ref),
        _ => crate::identity::secret_store::get(&aid),
    })
    .await.map_err(|e| format!("identity.account.validate: key task: {e}"))?
    .map_err(|e| format!("identity.account.validate: key: {e}"))?;
    let tail = crate::identity::key_validator::masked_tail(&plaintext);
    let outcome = crate::identity::key_validator::validate(&acct.provider, &plaintext).await;
    if outcome.valid && acct.status != "valid" {
        crate::server::account_episodes::key_passed(state, &account_store, &acct.id);
    }
    Ok(proven(account_id, IdentityAccountValidateResult::of(outcome, tail)))
}

/// A validate that passed proves the account works, so its agents stop being
/// signed out (#2237).
fn proven(account_id: &str, result: IdentityAccountValidateResult) -> IdentityAccountValidateResult {
    if result.valid {
        crate::server::account_episodes::after_sign_in(account_id);
    }
    result
}

#[cfg(test)]
mod wire_tests {
    use super::*;

    /// Each response serializes as the `json!` it replaced did: same keys, `error` null when there is none.
    #[test]
    fn identity_responses_serialize_as_before() {
        let account = IdentitySelfAccount {
            account_id: "a1".into(),
            provider: "claude".into(),
            name: "Work".into(),
            kind: "api_key".into(),
            status: "ok".into(),
            masked_tail: "…wxyz".into(),
            updated_at: 7,
        };
        assert_eq!(
            serde_json::to_value(IdentitySelfAccountsResult { accounts: vec![account] }).unwrap(),
            json!({ "accounts": [{ "account_id": "a1", "provider": "claude", "name": "Work", "kind": "api_key", "status": "ok", "masked_tail": "…wxyz", "updated_at": 7 }] })
        );
        let upsert = IdentityAccountUpsertResult {
            account_id: "a1".into(),
            provider: "claude".into(),
            name: "Work".into(),
            status: "unknown".into(),
            masked_tail: "…wxyz".into(),
            valid: false,
            error: None,
        };
        assert_eq!(
            serde_json::to_value(upsert).unwrap(),
            json!({ "account_id": "a1", "provider": "claude", "name": "Work", "status": "unknown", "masked_tail": "…wxyz", "valid": false, "error": null })
        );
        let outcome = crate::identity::key_validator::ValidationOutcome {
            valid: false,
            metadata: json!({}),
            masked_tail: String::new(),
            error: Some("401".into()),
        };
        assert_eq!(
            serde_json::to_value(IdentityAccountValidateResult::of(outcome, "…wxyz".into())).unwrap(),
            json!({ "valid": false, "status": "invalid", "masked_tail": "…wxyz", "error": "401" })
        );
        assert_eq!(serde_json::to_value(IdentitySelfUnlinkResult { unlinked: true }).unwrap(), json!({ "unlinked": true }));
    }
}

#[cfg(test)]
mod handler_tests {
    use super::*;
    use crate::server::tests::test_state;

    fn caller(slug: &str) -> RpcContext {
        RpcContext { agent_id: slug.into(), ..Default::default() }
    }

    fn upsert_req(agent: &str, account_id: &str, secret: &str) -> IdentityAccountUpsertReq {
        IdentityAccountUpsertReq {
            agent_id: agent.into(),
            account_id: account_id.into(),
            name: "Work".into(),
            provider: "claude".into(),
            kind: String::new(),
            secret: secret.into(),
            validate: false,
        }
    }

    fn state_with_agent(slug: &str) -> AppState {
        let state = test_state();
        let mut def = crate::backend::storage::agents::test_agent_def(&format!("uid-{slug}"), slug, "claude", "agent", 1, "");
        def.slug = slug.to_string();
        state.mstore.agent_def_insert(&mut def).unwrap();
        state
    }

    #[tokio::test]
    async fn an_unauthenticated_connection_cannot_store_or_unlink_an_account() {
        let state = state_with_agent("idagent");
        let anonymous = RpcContext::default();
        let err = identity_account_upsert(&state, &anonymous, upsert_req("idagent", "", "sk-secret")).await.err().unwrap();
        assert!(err.starts_with("FORBIDDEN"), "{err}");
        let err = identity_self_unlink(&state, &anonymous, IdentitySelfUnlinkReq { agent_id: "idagent".into(), provider: "claude".into() })
            .err()
            .unwrap();
        assert!(err.starts_with("FORBIDDEN"), "{err}");
    }

    #[tokio::test]
    async fn an_agent_cannot_act_for_another_agents_accounts() {
        let state = state_with_agent("idagent");
        let err = identity_account_upsert(&state, &caller("someone-else"), upsert_req("idagent", "", "sk-secret")).await.err().unwrap();
        assert_eq!(err, "FORBIDDEN: agent_id mismatch");
    }

    #[tokio::test]
    async fn an_empty_secret_is_refused_before_anything_is_stored() {
        let state = state_with_agent("idagent");
        let err = identity_account_upsert(&state, &caller("idagent"), upsert_req("idagent", "", "")).await.err().unwrap();
        assert_eq!(err, "identity.account.upsert: secret must not be empty");
    }

    #[tokio::test]
    async fn an_account_that_is_not_linked_to_the_agent_cannot_be_overwritten_by_guessing_its_id() {
        let state = state_with_agent("idagent");
        let err = identity_account_upsert(&state, &caller("idagent"), upsert_req("idagent", "guessed-uuid", "sk-secret")).await.err().unwrap();
        assert_eq!(err, "FORBIDDEN: account not linked to this agent");
    }

    #[tokio::test]
    async fn validating_needs_an_account_or_a_provider_with_a_secret() {
        let state = state_with_agent("idagent");
        let req = |provider: &str, secret: &str| IdentityAccountValidateReq {
            agent_id: "idagent".into(),
            account_id: String::new(),
            provider: provider.into(),
            secret: secret.into(),
        };
        for (provider, secret) in [("", ""), ("claude", ""), ("", "sk-x")] {
            let err = identity_account_validate(&state, &caller("idagent"), req(provider, secret)).await.err().unwrap();
            assert_eq!(err, "identity.account.validate: provide account_id or (provider + secret)");
        }
    }

    #[tokio::test]
    async fn unlinking_a_provider_the_agent_has_no_account_for_changes_nothing() {
        let state = state_with_agent("idagent");
        let result = identity_self_unlink(&state, &caller("idagent"), IdentitySelfUnlinkReq { agent_id: "idagent".into(), provider: "claude".into() }).unwrap();
        assert!(!result.unlinked);
    }
}

#[cfg(test)]
mod announce_tests {
    use super::*;
    use crate::backend::agent_state::RUN_ACCOUNT_META_KEY;
    use crate::backend::blockcontroller;
    use crate::backend::storage::identities::SecretRef;
    use crate::sagas::park_agents_tests::{seed_agent_block, seed_workspace};
    use crate::server::tests::test_state;

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_new_key_saved_without_a_check_starts_an_agent_left_signed_out_at_start_up() {
        let state = test_state();
        let (_ws, tabs) = seed_workspace(&state, 1).await;
        state
            .id_store
            .identity_upsert(&IdentityAccount {
                id: "key-back".into(),
                name: "key-back".into(),
                provider: "claude".into(),
                kind: "api_key".into(),
                display_name: String::new(),
                secret_ref: SecretRef::Env { env_var: "KEY".into() },
                context: json!({}),
                status: "unknown".into(),
                created_at: 0,
                updated_at: 0,
            })
            .unwrap();
        let block = seed_agent_block(&state, &tabs[0], "ag-new-key").await;
        let meta = json!({
            RUN_ACCOUNT_META_KEY: "key-back",
            "agent:last_failure": { "code": "auth", "title": "Login expired", "detail": "d", "retryable": false },
        });
        let meta: crate::backend::obj::MetaMapType = serde_json::from_value(meta).unwrap();
        crate::server::service::update_object_meta(&state.mstore, &format!("block:{block}"), &meta).unwrap();
        assert_eq!(crate::server::controller_backstop::run_once(&state).await, 0, "a turn would only fail");

        announce_account(&state, "ag-new-key", "key-back", false);

        for _ in 0..100 {
            if blockcontroller::get_controller(&block).is_some() {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        }
        assert!(blockcontroller::get_controller(&block).is_some(), "it starts by itself");
        blockcontroller::delete_controller(&block);
    }
}

#[cfg(test)]
mod set_address_tests {
    use super::*;
    use crate::backend::storage::identities::SecretRef;
    use crate::server::tests::test_state;

    #[tokio::test]
    async fn a_typed_address_says_who_added_it_and_never_replaces_a_reported_one() {
        let state = test_state();
        let add = |id: &str, kind: &str, context: serde_json::Value| {
            let account = IdentityAccount {
                id: id.into(),
                name: id.into(),
                provider: "openrouter".into(),
                kind: kind.into(),
                display_name: String::new(),
                secret_ref: SecretRef::Env { env_var: "KEY".into() },
                context,
                status: "valid".into(),
                created_at: 0,
                updated_at: 0,
            };
            state.id_store.identity_upsert(&account).unwrap();
        };
        let set = |id: &str, email: &str, by: Option<&str>| set_address(&state, &IdentityAccountSetAddressReq { account_id: id.into(), email: email.into() }, by);
        let typed = |id: &str| state.id_store.identity_get(id).unwrap().unwrap().context.get("typed_email").cloned();

        add("a", "oauth", json!({}));
        assert_eq!(set("a", " me@example.com ", Some("agent-x")).unwrap().email.as_deref(), Some("me@example.com"));
        assert_eq!(typed("a"), Some(json!({ "address": "me@example.com", "by": "agent-x" })));
        let stored = state.id_store.identity_get("a").unwrap().unwrap();
        assert_eq!(crate::server::app_api::agent_spawn::account_label(&stored), "me@example.com", "lists name it by the address");
        let refused = set("a", "secret words", None).unwrap_err();
        assert!(!refused.contains("secret words"), "the error repeats nothing that was typed");
        assert_eq!(set("a", "", None).unwrap().email, None);
        assert_eq!(typed("a"), None);

        add("k", "api_key", json!({}));
        assert!(set("k", "me@example.com", None).is_err(), "a key goes by its name");
        assert_eq!(typed("k"), None);

        add("b", "oauth", json!({ "email": "real@example.com" }));
        assert!(set("b", "me@example.com", None).is_err());
        assert_eq!(typed("b"), None);
        assert!(set("no-such", "me@example.com", None).is_err());
    }
}
