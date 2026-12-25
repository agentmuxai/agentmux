// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! `credential` service — the paired CEF host's browser-pane Basic-Auth
//! credential broker calls this, host→srv, to resolve an identity for a
//! pane and to look up / save / delete / fill a stored site credential.
//!
//! **`Fill` is the only method here that ever returns a plaintext
//! password**, and it's called exactly once per approved use, at the
//! moment the host is about to hand the credential to CEF's
//! `AuthCallback::cont()`. `Lookup` deliberately returns only a masked
//! username — the browser pane's sign-in question (agentmux-cef,
//! see `credential_broker` there) uses `Lookup`
//! to decide what to *display*, and must never receive the real password
//! even transiently.
//!
//! The sign-ins are Vault `login` entries kept per browser profile
//! ([`crate::backend::vault::signins`], spec
//! SPEC_VAULT_GENERATE_CAPTURE_AND_BROWSER_SIGNINS_2026_10_28.md §5.4, §9.3).
//! The host still calls the pane's key `identity_id`; it is now the tab's
//! profile, `personal` or `profile:<id>`, and the host passes it back unread.
//! This module is the `/agentmux/service` RPC surface over them, in the same
//! shape as [`super::host_ipc`] (the other host→srv service module).
//!
//! ## Auth: host-only, NOT the shared `X-AuthKey`
//!
//! **Every method on this service requires `args[1]` to be this srv
//! instance's `AGENTMUX_HOST_REG_SECRET`**, the same host-only credential
//! `host_ipc.Register` proves (see that module's doc comment and
//! `Config::host_reg_secret`).
//!
//! An earlier cut of this module gated on the instance-wide `X-AuthKey`
//! alone, reasoning that — unlike `host_ipc.Register`'s
//! "session-hijack-shaped" port+token — every method here only touches data
//! scoped to a caller-supplied `identity_id`. **That reasoning was wrong,
//! and it defeated this feature's entire stated security goal** (reagent P0
//! on PR #2824). `X-AuthKey` is deliberately re-injected into every spawned
//! agent's own environment as `AGENTMUX_AUTH_KEY`
//! (`server/agent_handlers/input.rs`), and `AGENTMUX_BLOCKID` is injected
//! alongside it. So any agent could, with a plain `curl` from its own Shell
//! tool:
//!
//!   1. `credential.ResolveIdentity` with its own known `block_id` →
//!      `identity_id`
//!   2. `credential.Fill` with that `identity_id` plus the origin/realm it
//!      already knows (it is, after all, the thing browsing that site) →
//!      **the plaintext password**
//!
//! …with no human approval window anywhere in the path. `Fill` uniquely
//! returns a raw password, which is exactly the class of secret that needed
//! `host_ipc.Register`'s treatment, not a weaker one.
//!
//! The gate is applied to the whole service rather than to `Fill` alone:
//! `ResolveIdentity` leaks identity_ids, `Lookup` confirms which sites have
//! saved credentials, and `Save`/`Delete` let an agent plant or destroy
//! them. None of those are things an agent should reach either, and a
//! uniform gate cannot be defeated by finding the one method someone forgot
//! to cover.
//!
//! Note this proves *caller is the host*, not *a human approved this exact
//! use*. That is the boundary the threat model needs — the host is the
//! process that runs the approval window, so a capability token it mints
//! for itself would add no defence against the attacker in question (an
//! agent), only an internal consistency check within the host.

use serde::Deserialize;

use crate::backend::service::{get_arg, WebCallType, WebReturnType};
use crate::backend::vault::no_card;
use crate::backend::vault::signins::{self, Space};

use super::super::AppState;
use super::host_ipc::secret_matches;

pub(super) async fn handle_credential_service(state: &AppState, call: &WebCallType) -> WebReturnType {
    if let Some(rejection) = reject_unless_host_caller(state, call) {
        return rejection;
    }
    match call.method.as_str() {
        "ResolveIdentity" => handle_resolve_identity(state, call),
        "Lookup" => handle_lookup(state, call),
        "Remember" => handle_remember(state, call),
        "Forget" => handle_forget(state, call),
        "Remembered" => handle_remembered(state, call),
        "Save" => handle_save(state, call),
        "Delete" => handle_delete(state, call),
        "Rechallenged" => handle_rechallenged(state, call),
        "Fill" => handle_fill(state, call),
        "Offer" => handle_offer(state, call),
        "Settled" => handle_settled(state, call),
        "Navigated" => handle_navigated(state, call),
        "Form" => handle_form(state, call),
        "Signup" => handle_signup(state, call),
        "SignupSent" => handle_signup_sent(state, call),
        "ChangeSent" => handle_change_sent(state, call),
        "ChangePosted" => handle_change_posted(state, call),
        "ChangeLeft" => handle_change_left(state, call),
        "ChangeBack" => handle_change_back(state, call),
        "ChangeLanded" => handle_change_landed(state, call),
        "FieldOpen" => handle_field_open(state, call),
        "FieldKey" => handle_field_key(state, call),
        "FieldClose" => handle_field_close(state, call),
        _ => WebReturnType::error(format!("unknown credential method: {}", call.method)),
    }
}

/// `Some(error)` when the caller failed to prove it's the paired host —
/// checked for EVERY method before dispatch, so a new method added later is
/// gated by construction rather than by remembering to gate it.
///
/// Fails closed when srv has no secret configured: with nothing to verify
/// against, "allow" would silently restore the exact bypass this exists to
/// close. Mirrors `host_ipc::handle_register`'s `None` arm.
/// The whole security decision, as a pure function of the two secrets —
/// extracted so it can be tested directly (constructing an `AppState` in a
/// unit test isn't practical, and this gate is far too load-bearing to
/// leave to integration coverage alone).
///
/// `known == None` → always `false`: fail closed. See the caller.
///
/// An EMPTY configured secret is treated the same as an absent one. Without
/// that, `secret_matches("", "")` compares equal and a caller supplying
/// nothing — precisely what an agent without the secret sends — would be
/// admitted, turning the misconfiguration into a skeleton key. `Config`
/// already `.filter(|s| !s.is_empty())`s this value (`host_reg_secret` in
/// `config.rs`'s `Config::from_env_and_args`), so
/// today the case is unreachable; the check is here so the gate stays
/// correct on its own terms rather than depending on a filter two modules
/// away that a future refactor could drop.
pub(crate) fn host_caller_allowed(known: Option<&str>, supplied: &str) -> bool {
    match known {
        None => false,
        Some(known) if known.is_empty() => false,
        Some(known) => secret_matches(known, supplied),
    }
}

fn reject_unless_host_caller(state: &AppState, call: &WebCallType) -> Option<WebReturnType> {
    let supplied = call.args.get(1).and_then(|v| v.as_str()).unwrap_or("");
    if host_caller_allowed(state.host_reg_secret.as_deref(), supplied) {
        return None;
    }
    match state.host_reg_secret.as_deref() {
        None => {
            tracing::error!(
                "[credential] REJECTED a {} call — this srv instance has no \
                 AGENTMUX_HOST_REG_SECRET configured, so it cannot verify the caller is \
                 really the paired host. Refusing rather than falling back to the shared \
                 X-AuthKey, which every agent can read from its own environment.",
                call.method
            );
            Some(WebReturnType::error(
                "credential: srv has no host-registration secret configured — refusing",
            ))
        }
        Some(_) => {
            tracing::error!(
                "[credential] REJECTED a {} call — args[1] did not match this srv \
                 instance's AGENTMUX_HOST_REG_SECRET. Either a caller without that \
                 credential (an agent riding the shared X-AuthKey never has it) is \
                 attempting to read stored browser passwords, or a genuine host is out \
                 of sync with srv's current secret (e.g. after a srv recycle).",
                call.method
            );
            Some(WebReturnType::error(
                "credential: args[1] does not match this srv instance's host-registration secret",
            ))
        }
    }
}

#[derive(Deserialize)]
struct ResolveIdentityArgs {
    block_id: String,
}

/// `block_id` → the profile its sign-ins are kept under: `personal` for a tab
/// with no `browser:identity`, `profile:<id>` for a named profile's tab.
///
/// Returns `identity_id: ""` (not an error) for an Incognito tab, which never
/// saves a sign-in (spec §9.1), and for a block that is gone. The host's
/// credential broker treats an empty one as "no stored credential" and falls
/// through to the normal prompt, saving nothing.
fn handle_resolve_identity(state: &AppState, call: &WebCallType) -> WebReturnType {
    let args: ResolveIdentityArgs = match get_arg(&call.args, 0) {
        Ok(a) => a,
        Err(e) => return WebReturnType::error(format!("credential.ResolveIdentity: {e}")),
    };
    let profile = crate::server::vault_prompt_share::tab_profile(state, &args.block_id);
    WebReturnType::success(serde_json::json!({ "identity_id": profile }))
}

#[derive(Deserialize)]
struct ProtectionSpaceArgs {
    identity_id: String,
    origin: String,
    realm: String,
    is_proxy: bool,
}

impl ProtectionSpaceArgs {
    /// Where the sign-in is used; `None` for a pane with no profile, which keeps none.
    fn space(self) -> Option<Space> {
        signins::is_profile(&self.identity_id).then(|| Space { profile: self.identity_id, origin: self.origin, realm: self.realm, proxy: self.is_proxy })
    }
}

fn handle_lookup(state: &AppState, call: &WebCallType) -> WebReturnType {
    let args: ProtectionSpaceArgs = match get_arg(&call.args, 0) {
        Ok(a) => a,
        Err(e) => return WebReturnType::error(format!("credential.Lookup: {e}")),
    };
    let Some(space) = args.space() else { return WebReturnType::success(serde_json::json!({ "found": false })) };
    // The site asked again for a prompt it was just answered: whatever the answer was, nothing is recorded for it.
    crate::server::prompt_realm::cancel(&space);
    match signins::find(&state.identity_store, &space) {
        Ok(Some((row, _))) if crate::server::vault_prompt_share::turned_off(state, &space, &row.id) => WebReturnType::success(serde_json::json!({ "found": false })),
        Ok(Some((row, username))) => WebReturnType::success(serde_json::json!({
            "found": true,
            "username": mask_username(&username),
            // A remembered yes counts only for the login's own site, and never for a login the person keeps behind a card.
            "approval": if signins::approved_for(&row, &space) && !no_card::holds_back_row(&row) { "granted" } else { "ask" },
        })),
        Ok(None) => lookup_shared(state, &space),
        Err(e) => {
            // The exact failure is for srv's log, not the caller: the host's
            // credential broker treats any error here as "not found" and falls
            // through to the normal prompt.
            tracing::warn!("[credential] Lookup failed: {e}");
            WebReturnType::error("lookup failed")
        }
    }
}

/// The profile holds no sign-in of its own for `space`: in an agent's own profile, the login the person shared with
/// that agent answers ([`crate::server::vault_prompt_share`]). The answer then also says `shared`, the `agent`, and
/// `approval`: `granted` when the person already said yes to this use (the host answers the prompt without asking),
/// `ask` when the host asks them as it does for the profile's own.
fn lookup_shared(state: &AppState, space: &Space) -> WebReturnType {
    match crate::server::vault_prompt_share::lookup(state, space) {
        Ok(Some(found)) => WebReturnType::success(serde_json::json!({
            "found": true,
            "username": found.username,
            "shared": true,
            "agent": found.agent,
            "approval": if found.granted { "granted" } else { "ask" },
        })),
        Ok(None) => lookup_first(state, space),
        Err(e) => {
            tracing::warn!("[credential] Lookup of a shared sign-in failed: {e}");
            WebReturnType::error("lookup failed")
        }
    }
}

/// No login holds this prompt's realm: the one login for the site that names none may answer it once
/// ([`crate::backend::vault::prompt_match`]). The answer says `first_use` and `approval: ask`, and never `granted`: the
/// first use is the person's "Allow once" or nothing, whatever "Always" they gave any login before.
fn lookup_first(state: &AppState, space: &Space) -> WebReturnType {
    match crate::server::vault_prompt_share::lookup_first(state, space) {
        Ok(Some(found)) => {
            let mut answer = serde_json::json!({ "found": true, "username": found.username, "first_use": true, "approval": "ask" });
            if let Some(agent) = found.agent {
                answer["shared"] = serde_json::json!(true);
                answer["agent"] = serde_json::json!(agent);
            }
            if let Some(site) = found.saved_site {
                answer["extra_site"] = serde_json::json!(true);
                answer["saved_site"] = serde_json::json!(site);
            }
            WebReturnType::success(answer)
        }
        Ok(None) => WebReturnType::success(serde_json::json!({ "found": false })),
        Err(e) => {
            tracing::warn!("[credential] Lookup of a first-use sign-in failed: {e}");
            WebReturnType::error("lookup failed")
        }
    }
}

/// `us***@example.com` / `ab***` style masking for the approval window's
/// display — enough for a human to recognize which saved login is being
/// offered, not enough to be useful if somehow logged or screenshotted
/// wrong. Keeps at most the first 2 characters before any masking.
fn mask_username(username: &str) -> String {
    signins::mask(username)
}

#[derive(Deserialize)]
struct SaveArgs {
    identity_id: String,
    origin: String,
    realm: String,
    is_proxy: bool,
    username: String,
    password: String,
}

fn handle_save(state: &AppState, call: &WebCallType) -> WebReturnType {
    let args: SaveArgs = match get_arg(&call.args, 0) {
        Ok(a) => a,
        Err(e) => return WebReturnType::error(format!("credential.Save: {e}")),
    };
    let password = zeroize::Zeroizing::new(args.password);
    if !signins::is_profile(&args.identity_id) {
        return WebReturnType::error("save failed: this pane keeps no sign-ins");
    }
    let space = Space { profile: args.identity_id, origin: args.origin, realm: args.realm, proxy: args.is_proxy };
    match signins::save(&state.identity_store, &space, &args.username, &password) {
        Ok(_) => {
            crate::server::vault_handlers::publish(state);
            WebReturnType::success_empty()
        }
        Err(e) => {
            tracing::warn!("[credential] Save failed: {e}");
            WebReturnType::error("save failed")
        }
    }
}

fn handle_space(call: &WebCallType, what: &str) -> Result<Option<Space>, WebReturnType> {
    let args: ProtectionSpaceArgs = match get_arg(&call.args, 0) {
        Ok(a) => a,
        Err(e) => return Err(WebReturnType::error(format!("credential.{what}: {e}"))),
    };
    Ok(args.space())
}

/// Remember the person's yes for this box. The tag is the decision; the password stays sealed.
fn handle_remember(state: &AppState, call: &WebCallType) -> WebReturnType {
    let space = match handle_space(call, "Remember") {
        Ok(Some(space)) => space,
        Ok(None) => return WebReturnType::success_empty(),
        Err(err) => return err,
    };
    match signins::approve_use(&state.identity_store, &space) {
        Ok(()) => WebReturnType::success_empty(),
        Err(e) => {
            tracing::warn!("[credential] Remember failed: {e}");
            WebReturnType::error("remember failed")
        }
    }
}

/// The remembered yeses, for Settings. The password is not in the answer.
fn handle_remembered(state: &AppState, _call: &WebCallType) -> WebReturnType {
    match signins::remembered(&state.identity_store) {
        Ok(rows) => {
            let signins: Vec<_> = rows
                .into_iter()
                .map(|row| {
                    serde_json::json!({
                        "profile": row.profile,
                        "origin": row.origin,
                        "realm": row.realm,
                        "proxy": row.proxy,
                        "masked_username": row.masked_username,
                    })
                })
                .collect();
            WebReturnType::success(serde_json::json!({ "signins": signins }))
        }
        Err(e) => {
            tracing::warn!("[credential] Remembered failed: {e}");
            WebReturnType::error("remembered failed")
        }
    }
}

/// Forget a remembered yes. Deny, and a later challenge asks again.
fn handle_forget(state: &AppState, call: &WebCallType) -> WebReturnType {
    let space = match handle_space(call, "Forget") {
        Ok(Some(space)) => space,
        Ok(None) => return WebReturnType::success_empty(),
        Err(err) => return err,
    };
    match signins::forget_use(&state.identity_store, &space) {
        Ok(()) => WebReturnType::success_empty(),
        Err(e) => {
            tracing::warn!("[credential] Forget failed: {e}");
            WebReturnType::error("forget failed")
        }
    }
}

/// The site turned down the sign-in just filled for `space`: the profile's own is marked, else the one shared with it,
/// else the first-use login given as the fallback, which names no realm yet. A marked sign-in stays in the Vault, since it
/// may be the person's only copy, and is not offered again until a new password is saved.
fn mark_refused(state: &AppState, space: &Space) -> Result<(), String> {
    crate::server::prompt_realm::cancel(space);
    match signins::find(&state.identity_store, space) {
        Ok(Some(_)) => signins::refused(&state.identity_store, space),
        Ok(None) => match crate::server::vault_prompt_share::refused(state, space) {
            Ok(()) => crate::server::vault_prompt_share::refused_first(state, space),
            Err(e) => Err(e),
        },
        Err(e) => Err(e),
    }
}

/// The site turned down a sign-in just filled, in a pane the person uses: the Vault keeps it, marked, and stops
/// offering it (see [`signins::refused`]); nothing is deleted.
fn handle_delete(state: &AppState, call: &WebCallType) -> WebReturnType {
    let args: ProtectionSpaceArgs = match get_arg(&call.args, 0) {
        Ok(a) => a,
        Err(e) => return WebReturnType::error(format!("credential.Delete: {e}")),
    };
    let Some(space) = args.space() else { return WebReturnType::success_empty() };
    match mark_refused(state, &space) {
        Ok(()) => {
            crate::server::vault_handlers::publish(state);
            WebReturnType::success_empty()
        }
        Err(e) => {
            tracing::warn!("[credential] Delete failed: {e}");
            WebReturnType::error("delete failed")
        }
    }
}

/// The site asked again for a prompt right after the browser answered it, in a pane an agent drives: the sign-in is
/// marked refused as in a pane the person uses (nothing is deleted), so the person is not asked about it again and the
/// agent is told the site refused it.
fn handle_rechallenged(state: &AppState, call: &WebCallType) -> WebReturnType {
    let args: ProtectionSpaceArgs = match get_arg(&call.args, 0) {
        Ok(a) => a,
        Err(e) => return WebReturnType::error(format!("credential.Rechallenged: {e}")),
    };
    let Some(space) = args.space() else { return WebReturnType::success_empty() };
    match mark_refused(state, &space) {
        Ok(()) => {
            crate::server::vault_handlers::publish(state);
            WebReturnType::success_empty()
        }
        Err(e) => {
            tracing::warn!("[credential] Rechallenged failed: {e}");
            WebReturnType::error("rechallenged failed")
        }
    }
}

#[derive(Deserialize)]
struct OfferArgs {
    block_id: String,
    origin: String,
    #[serde(default)]
    username: String,
    password: Option<String>,
    /// For a password change: an agent's input was reaching the page when it was sent.
    #[serde(default)]
    agent: bool,
}

/// A sign-in a page in pane `block_id` sent: held for "Save to Vault?"
/// ([`crate::server::browser_signin_offer`]), never logged.
fn handle_offer(state: &AppState, call: &WebCallType) -> WebReturnType {
    let args: OfferArgs = match get_arg(&call.args, 0) {
        Ok(a) => a,
        Err(_) => return WebReturnType::error("credential.Offer: bad arguments"),
    };
    let password = args.password.map(zeroize::Zeroizing::new);
    crate::server::browser_signin_offer::offer(state, &args.block_id, &args.origin, zeroize::Zeroizing::new(args.username), password);
    WebReturnType::success_empty()
}

#[derive(Deserialize)]
struct SettledArgs {
    block_id: String,
}

/// Pane `block_id`'s page moved on after a sign-in.
fn handle_settled(state: &AppState, call: &WebCallType) -> WebReturnType {
    let args: SettledArgs = match get_arg(&call.args, 0) {
        Ok(a) => a,
        Err(e) => return WebReturnType::error(format!("credential.Settled: {e}")),
    };
    crate::server::browser_signin_offer::settled(state, &args.block_id);
    WebReturnType::success_empty()
}

/// Pane `block_id`'s main frame loaded a new page: a held sign-in learns it
/// went through, and the old page's sign-in forms are gone.
fn handle_navigated(state: &AppState, call: &WebCallType) -> WebReturnType {
    let args: SettledArgs = match get_arg(&call.args, 0) {
        Ok(a) => a,
        Err(e) => return WebReturnType::error(format!("credential.Navigated: {e}")),
    };
    crate::server::browser_signin_offer::settled(state, &args.block_id);
    crate::server::browser_signin_offer::navigated(&args.block_id);
    crate::server::browser_signin_fill::navigated(state, &args.block_id);
    crate::server::browser_signup::navigated(state, &args.block_id);
    crate::server::browser_signin_list::navigated(state, &args.block_id);
    WebReturnType::success_empty()
}

#[derive(Deserialize)]
struct FieldArgs {
    block_id: String,
    #[serde(default)]
    origin: String,
    #[serde(default)]
    role: String,
    #[serde(default)]
    text: Option<String>,
    #[serde(default)]
    key: String,
}

fn field_args(call: &WebCallType, what: &str) -> Result<FieldArgs, WebReturnType> {
    get_arg(&call.args, 0).map_err(|e| WebReturnType::error(format!("credential.{what}: {e}")))
}

/// The person clicked, or pressed Up or Down, in a login field in pane `block_id`: the list of saved
/// sign-ins ([`crate::server::browser_signin_list`]). The answer tells the host what the page's listener
/// is to be told.
fn handle_field_open(state: &AppState, call: &WebCallType) -> WebReturnType {
    let args = match field_args(call, "FieldOpen") {
        Ok(a) => a,
        Err(e) => return e,
    };
    let answer = crate::server::browser_signin_list::open(state, &args.block_id, &args.origin, &args.role, args.text.as_deref().unwrap_or(""));
    WebReturnType::success(answer.to_json())
}

/// A key the list took in pane `block_id`.
fn handle_field_key(state: &AppState, call: &WebCallType) -> WebReturnType {
    let args = match field_args(call, "FieldKey") {
        Ok(a) => a,
        Err(e) => return e,
    };
    WebReturnType::success(crate::server::browser_signin_list::key(state, &args.block_id, &args.key).to_json())
}

/// The person pressed elsewhere on the page in pane `block_id`.
fn handle_field_close(state: &AppState, call: &WebCallType) -> WebReturnType {
    let args = match field_args(call, "FieldClose") {
        Ok(a) => a,
        Err(e) => return e,
    };
    WebReturnType::success(crate::server::browser_signin_list::close(state, &args.block_id).to_json())
}

#[derive(Deserialize)]
struct FormArgs {
    block_id: String,
    origin: String,
}

/// A frame of pane `block_id` of `origin` shows a sign-in form.
fn handle_form(state: &AppState, call: &WebCallType) -> WebReturnType {
    let args: FormArgs = match get_arg(&call.args, 0) {
        Ok(a) => a,
        Err(e) => return WebReturnType::error(format!("credential.Form: {e}")),
    };
    crate::server::browser_signin_fill::form(state, &args.block_id, &args.origin);
    WebReturnType::success_empty()
}

#[derive(Deserialize)]
struct SignupArgs {
    block_id: String,
    origin: String,
    #[serde(default)]
    field: String,
    #[serde(default)]
    username: String,
    #[serde(default)]
    passwordrules: Option<String>,
    #[serde(default)]
    minlength: Option<usize>,
    #[serde(default)]
    maxlength: Option<usize>,
}

/// The person focused a field for a new password in pane `block_id`: its key
/// button offers a strong password ([`crate::server::browser_signup`]).
fn handle_signup(state: &AppState, call: &WebCallType) -> WebReturnType {
    let args: SignupArgs = match get_arg(&call.args, 0) {
        Ok(a) => a,
        Err(e) => return WebReturnType::error(format!("credential.Signup: {e}")),
    };
    let field = crate::server::browser_signup::Field {
        origin: args.origin,
        field: args.field,
        username: args.username,
        passwordrules: args.passwordrules,
        minlength: args.minlength,
        maxlength: args.maxlength,
    };
    crate::server::browser_signup::focused(state, &args.block_id, field);
    WebReturnType::success_empty()
}

/// A sign-up form a page in pane `block_id` sent: it confirms the password made
/// for it, or is offered "Save to Vault?". Never logged.
fn handle_signup_sent(state: &AppState, call: &WebCallType) -> WebReturnType {
    let args: OfferArgs = match get_arg(&call.args, 0) {
        Ok(a) => a,
        Err(_) => return WebReturnType::error("credential.SignupSent: bad arguments"),
    };
    let Some(password) = args.password.filter(|p| !p.is_empty()).map(zeroize::Zeroizing::new) else { return WebReturnType::success_empty() };
    crate::server::browser_signup::sent(state, &args.block_id, &args.origin, zeroize::Zeroizing::new(args.username), password);
    WebReturnType::success_empty()
}

/// A password-change form a page in pane `block_id` sent: the password an agent made for it becomes the
/// saved sign-in's, or the password is offered "Update password?". Never logged.
fn handle_change_sent(state: &AppState, call: &WebCallType) -> WebReturnType {
    let args: OfferArgs = match get_arg(&call.args, 0) {
        Ok(a) => a,
        Err(_) => return WebReturnType::error("credential.ChangeSent: bad arguments"),
    };
    let Some(password) = args.password.filter(|p| !p.is_empty()).map(zeroize::Zeroizing::new) else { return WebReturnType::success_empty() };
    crate::server::browser_change::sent(state, &args.block_id, &args.origin, zeroize::Zeroizing::new(args.username), password, args.agent);
    WebReturnType::success_empty()
}

/// Pane `block_id`'s form with a new password (a change or a sign-up) is posting itself.
fn handle_change_posted(_state: &AppState, call: &WebCallType) -> WebReturnType {
    let args: SettledArgs = match get_arg(&call.args, 0) {
        Ok(a) => a,
        Err(e) => return WebReturnType::error(format!("credential.ChangePosted: {e}")),
    };
    crate::server::browser_change::posted(&args.block_id);
    crate::server::browser_signup::posted(&args.block_id);
    WebReturnType::success_empty()
}

/// Pane `block_id`'s change form went from its document and stayed gone.
fn handle_change_left(state: &AppState, call: &WebCallType) -> WebReturnType {
    let args: SettledArgs = match get_arg(&call.args, 0) {
        Ok(a) => a,
        Err(e) => return WebReturnType::error(format!("credential.ChangeLeft: {e}")),
    };
    crate::server::browser_change::form_gone(state, &args.block_id);
    crate::server::browser_signup::form_gone(state, &args.block_id);
    // A password the person changed by hand is offered as before.
    crate::server::browser_signin_offer::settled(state, &args.block_id);
    WebReturnType::success_empty()
}

/// The change form that had left pane `block_id`'s document is there again.
fn handle_change_back(state: &AppState, call: &WebCallType) -> WebReturnType {
    let args: SettledArgs = match get_arg(&call.args, 0) {
        Ok(a) => a,
        Err(e) => return WebReturnType::error(format!("credential.ChangeBack: {e}")),
    };
    crate::server::browser_change::form_back(state, &args.block_id);
    crate::server::browser_signup::form_back(state, &args.block_id);
    WebReturnType::success_empty()
}

#[derive(Deserialize)]
struct LandedArgs {
    block_id: String,
    form: bool,
    /// It shows a field for a new password, as a sign-up form does.
    #[serde(default)]
    signup: bool,
    ok: bool,
}

/// Pane `block_id` has a new document after a form with a new password was sent.
fn handle_change_landed(state: &AppState, call: &WebCallType) -> WebReturnType {
    let args: LandedArgs = match get_arg(&call.args, 0) {
        Ok(a) => a,
        Err(e) => return WebReturnType::error(format!("credential.ChangeLanded: {e}")),
    };
    crate::server::browser_change::landed(state, &args.block_id, args.form, args.ok);
    crate::server::browser_signup::landed(state, &args.block_id, args.form || args.signup, args.ok);
    WebReturnType::success_empty()
}

/// The one method that returns a real, unmasked password. Called exactly
/// once per approved credential use — see this module's own doc comment.
fn handle_fill(state: &AppState, call: &WebCallType) -> WebReturnType {
    let args: ProtectionSpaceArgs = match get_arg(&call.args, 0) {
        Ok(a) => a,
        Err(e) => return WebReturnType::error(format!("credential.Fill: {e}")),
    };
    let Some(space) = args.space() else { return WebReturnType::error("no stored credential for this pane") };
    if matches!(signins::find(&state.identity_store, &space), Ok(Some((row, _))) if crate::server::vault_prompt_share::turned_off(state, &space, &row.id)) {
        return WebReturnType::error("no stored credential for this pane");
    }
    // The profile's own sign-in first; in an agent's own profile that holds none, the one shared with the agent.
    let filled = match signins::fill(&state.identity_store, &space) {
        Ok(None) => match crate::server::vault_prompt_share::fill(state, &space) {
            // Neither holds this realm: the one login for the site that names none, once ([`lookup_first`]).
            Ok(None) => crate::server::vault_prompt_share::fill_first(state, &space),
            shared => shared,
        },
        own => own,
    };
    match filled {
        Ok(Some((username, password))) => {
            crate::server::vault_handlers::publish(state);
            WebReturnType::success(serde_json::json!({
                "username": username,
                "password": password.as_str(),
            }))
        }
        Ok(None) => WebReturnType::error("no stored credential for this profile/origin/realm"),
        Err(e) => {
            tracing::warn!("[credential] Fill failed: {e}");
            WebReturnType::error("fill failed")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mask_username_keeps_at_most_two_leading_chars() {
        assert_eq!(mask_username("alice"), "al***");
        assert_eq!(mask_username("bob"), "bo***");
    }

    #[test]
    fn mask_username_handles_very_short_names() {
        assert_eq!(mask_username("a"), "*");
        assert_eq!(mask_username("ab"), "**");
    }

    #[test]
    fn mask_username_handles_empty() {
        assert_eq!(mask_username(""), "*");
    }

    // ── Host-caller gate (reagent P0 on PR #2824) ────────────────────────
    //
    // The attack these close: an agent reads AGENTMUX_AUTH_KEY and
    // AGENTMUX_BLOCKID from its own environment (both injected at spawn) and
    // curls credential.Fill to get a stored plaintext password with no human
    // approval anywhere in the path. The only thing standing between an agent
    // and that password is this gate, so it gets tested directly.

    const KNOWN: &str = "host-registration-secret-value";

    #[test]
    fn the_real_host_secret_is_accepted() {
        assert!(host_caller_allowed(Some(KNOWN), KNOWN));
    }

    /// The exact shape of the bypass: an agent has `X-AuthKey` (which got it
    /// this far) but cannot produce `AGENTMUX_HOST_REG_SECRET`, so it sends
    /// nothing for `args[1]` and `unwrap_or("")` yields an empty string.
    #[test]
    fn an_absent_secret_is_rejected() {
        assert!(!host_caller_allowed(Some(KNOWN), ""));
    }

    #[test]
    fn a_wrong_secret_is_rejected() {
        assert!(!host_caller_allowed(Some(KNOWN), "not-the-secret"));
        assert!(!host_caller_allowed(Some(KNOWN), "host-registration-secret-valu"));
        assert!(!host_caller_allowed(Some(KNOWN), "host-registration-secret-value-extra"));
    }

    /// Fails CLOSED. If srv has no secret configured there is nothing to
    /// verify against, and treating that as "allow" would silently restore
    /// the full bypass on exactly the misconfiguration least likely to be
    /// noticed. Mirrors `host_ipc::handle_register`'s `None` arm.
    #[test]
    fn no_configured_secret_rejects_everything_rather_than_allowing_it() {
        assert!(!host_caller_allowed(None, ""));
        assert!(!host_caller_allowed(None, KNOWN));
        assert!(!host_caller_allowed(None, "anything at all"));
    }

    /// An empty configured secret must not become a skeleton key for callers
    /// that also send nothing — `Some("")` is a misconfiguration, not a
    /// credential, and the empty-vs-empty comparison would otherwise pass.
    #[test]
    fn an_empty_configured_secret_does_not_admit_an_empty_supplied_secret() {
        assert!(!host_caller_allowed(Some(""), ""));
    }
}
