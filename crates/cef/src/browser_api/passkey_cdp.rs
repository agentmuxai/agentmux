// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The WebAuthn DevTools calls a passkey step makes (docs/specs/SPEC_VAULT_AUTHENTICATOR_CODES_AND_PASSKEYS_2026_12_16.md §5.2).
//!
//! A virtual authenticator lives only while the DevTools session that made it stays attached, and it is made for one step: set
//! up on the pane's page and on every frame that runs in its own process, loaded with the credentials the step is handed,
//! and removed when the step ends. Between steps there is nothing for a page to find. The one thing put in the page is for
//! a registration, while its step runs: its `create` asks for ES256 only (`scripts/es256_only.js`).
//!
//! A credential is a private key: no call here logs its parameters or the events that carry it, and an error says what the
//! browser answered, never what was sent.

use serde_json::{json, Value};

use super::cdp::CdpSession;

const ES256_ONLY: &str = include_str!("scripts/es256_only.js");

/// What the authenticator is to a site: a platform authenticator that verifies the user, keeps resident keys, answers a
/// presence check by itself (the step is the person's decision), and says it is backed up, which a Vault passkey is.
fn options() -> Value {
    json!({
        "protocol": "ctap2",
        "ctap2Version": "ctap2_1",
        "transport": "internal",
        "hasResidentKey": true,
        "hasUserVerification": true,
        "isUserVerified": true,
        "automaticPresenceSimulation": true,
        "defaultBackupEligibility": true,
        "defaultBackupState": true,
    })
}

/// The authenticators a step made: the DevTools session each is in (`None`: the page's own) and its id.
#[derive(Debug, Default)]
pub(super) struct Armed {
    pub parts: Vec<(Option<String>, String)>,
}

/// Makes an authenticator on the page and on every frame running in its own process, and loads `credentials` (as
/// `WebAuthn.addCredential` takes them) into each. A frame that cannot take one is left out: the page's own must.
pub(super) async fn set_up(cdp: &mut CdpSession, credentials: &[Value]) -> Result<Armed, String> {
    let mut sessions: Vec<Option<String>> = vec![None];
    sessions.extend(cdp.attach_frames().await.into_iter().map(|t| Some(t.session_id)));
    let mut armed = Armed::default();
    for (i, session) in sessions.into_iter().enumerate() {
        let mut on = cdp.in_session(session.as_deref());
        match add_one(&mut on, credentials).await {
            Ok(id) => armed.parts.push((session, id)),
            Err(e) if i == 0 => return Err(e),
            Err(_) => {}
        }
    }
    // The page's own answer is the proof: a browser that took the call but whose page finds no platform authenticator would let the
    // site's button fail with nothing said about why, so say it now, and leave nothing armed.
    let seen = page_finds_one(&mut cdp.in_session(None)).await;
    tracing::info!(frames = armed.parts.len().saturating_sub(1), credentials = credentials.len(), page_finds_authenticator = ?seen, "[passkey] a step was set up");
    if seen == Some(false) {
        tear_down(cdp, &armed).await;
        return Err("this browser took the authenticator, but the page does not find one, so a passkey step can't work in this pane".to_string());
    }
    Ok(armed)
}

/// What the page says to `PublicKeyCredential.isUserVerifyingPlatformAuthenticatorAvailable()` right now: `None` when it could not
/// be asked (no such API, no answer), which is not a reason to refuse.
async fn page_finds_one(on: &mut CdpSession) -> Option<bool> {
    let expression = "(async () => typeof PublicKeyCredential === 'function' && await PublicKeyCredential.isUserVerifyingPlatformAuthenticatorAvailable())()";
    let answer = on.call("Runtime.evaluate", json!({ "expression": expression, "awaitPromise": true, "returnByValue": true })).await;
    found_in(&answer.ok()?)
}

/// The boolean a `Runtime.evaluate` answer holds.
fn found_in(answer: &Value) -> Option<bool> {
    if answer.pointer("/exceptionDetails").is_some() {
        return None;
    }
    answer.pointer("/result/value").and_then(Value::as_bool)
}

async fn add_one(on: &mut CdpSession, credentials: &[Value]) -> Result<String, String> {
    on.call("WebAuthn.enable", json!({ "enableUI": false })).await.map_err(|e| format!("this browser can't hold a passkey ({e})"))?;
    let made = on.call("WebAuthn.addVirtualAuthenticator", json!({ "options": options() })).await?;
    let id = made.get("authenticatorId").and_then(Value::as_str).ok_or("the browser made no authenticator")?.to_string();
    for credential in credentials {
        if let Err(e) = on.call("WebAuthn.addCredential", json!({ "authenticatorId": id, "credential": credential })).await {
            let _ = on.call("WebAuthn.removeVirtualAuthenticator", json!({ "authenticatorId": id })).await;
            return Err(format!("the browser would not take the passkey ({e})"));
        }
    }
    Ok(id)
}

/// Keeps the page's registrations to ES256, or gives it its own `create` back. The browser's authenticator makes a key of the
/// first kind a site lists that it can make, so a kind the Vault can't keep is left out before the page asks. Run again for a
/// document that loaded since. An error is the page itself not taking it; a frame that doesn't is left.
pub(super) async fn keep_to_es256(cdp: &mut CdpSession, armed: &Armed, keep: bool) -> Result<(), String> {
    let expression = format!("({ES256_ONLY}\n)({keep})");
    let mut page = Ok(());
    for (i, (session, _)) in armed.parts.iter().enumerate() {
        let mut on = cdp.in_session(session.as_deref());
        let answer = on.call("Runtime.evaluate", json!({ "expression": expression, "returnByValue": true })).await;
        let why = match answer {
            Ok(v) if v.get("exceptionDetails").is_none() => continue,
            Ok(_) => "the page raised an error".to_string(),
            Err(e) => e,
        };
        if i == 0 {
            page = Err(format!("the page could not be asked for an ES256 passkey ({why})"));
        }
    }
    page
}

/// Removes every authenticator the step made, and the credentials with them, and switches the domain off where it was on.
pub(super) async fn tear_down(cdp: &mut CdpSession, armed: &Armed) {
    for (session, id) in &armed.parts {
        let mut on = cdp.in_session(session.as_deref());
        let _ = on.call("WebAuthn.removeVirtualAuthenticator", json!({ "authenticatorId": id })).await;
        let _ = on.call("WebAuthn.disable", json!({})).await;
    }
}

/// The credentials the authenticators hold now (their sign counts are what a sign-in changed).
pub(super) async fn held(cdp: &mut CdpSession, armed: &Armed) -> Vec<Value> {
    let mut out = Vec::new();
    for (session, id) in &armed.parts {
        let mut on = cdp.in_session(session.as_deref());
        if let Ok(v) = on.call("WebAuthn.getCredentials", json!({ "authenticatorId": id })).await {
            out.extend(v.get("credentials").and_then(Value::as_array).cloned().unwrap_or_default());
        }
    }
    out
}

/// The credential an event carries (`WebAuthn.credentialAdded`, `WebAuthn.credentialAsserted`).
pub(super) fn credential_of(event: &Value) -> Option<&Value> {
    event.pointer("/params/credential")
}

pub(super) fn sign_count(credential: &Value) -> u32 {
    credential.get("signCount").and_then(Value::as_u64).and_then(|n| u32::try_from(n).ok()).unwrap_or(0)
}

/// A credential as srv reads it: snake case, the names `passkeys::Registered::from_host` takes.
pub(super) fn report(credential: &Value) -> Value {
    let text = |k: &str| credential.get(k).and_then(Value::as_str).unwrap_or("");
    let flag = |k: &str| credential.get(k).and_then(Value::as_bool).unwrap_or(false);
    json!({
        "credential_id": text("credentialId"),
        "rp_id": text("rpId"),
        "user_handle": text("userHandle"),
        "private_key": text("privateKey"),
        "sign_count": sign_count(credential),
        "resident": flag("isResidentCredential"),
        "backup_eligible": flag("backupEligibility"),
        "backup_state": flag("backupState"),
        "user_name": text("userName"),
        "display_name": text("userDisplayName"),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn event() -> Value {
        json!({
            "method": "WebAuthn.credentialAdded",
            "sessionId": "frame-1",
            "params": { "authenticatorId": "a1", "credential": {
                "credentialId": "Y3JlZA==", "isResidentCredential": true, "rpId": "example.test", "privateKey": "a2V5",
                "userHandle": "dXNlcg==", "signCount": 2, "backupEligibility": true, "backupState": false,
                "userName": "pat@example.test", "userDisplayName": "Pat"
            } }
        })
    }

    #[test]
    fn a_credential_in_an_event_is_reported_in_the_names_srv_reads() {
        let e = event();
        let r = report(credential_of(&e).unwrap());
        assert_eq!(r["credential_id"], "Y3JlZA==");
        assert_eq!(r["rp_id"], "example.test");
        assert_eq!(r["private_key"], "a2V5");
        assert_eq!(r["user_handle"], "dXNlcg==");
        assert_eq!(r["sign_count"], 2);
        assert_eq!(r["resident"], true);
        assert_eq!(r["backup_eligible"], true);
        assert_eq!(r["backup_state"], false);
        assert_eq!(r["user_name"], "pat@example.test");
        assert_eq!(r["display_name"], "Pat");
    }

    #[test]
    fn an_event_with_no_credential_or_a_missing_field_reports_nothing_made_up() {
        assert!(credential_of(&json!({ "method": "WebAuthn.credentialAdded", "params": {} })).is_none());
        let r = report(&json!({ "credentialId": "Y3JlZA==" }));
        assert_eq!(r["rp_id"], "");
        assert_eq!(r["sign_count"], 0);
        assert_eq!(r["resident"], false);
    }

    #[test]
    fn what_the_page_says_of_an_authenticator_is_read_from_the_evaluate_answer_and_an_exception_is_no_answer() {
        assert_eq!(found_in(&json!({ "result": { "type": "boolean", "value": true } })), Some(true));
        assert_eq!(found_in(&json!({ "result": { "type": "boolean", "value": false } })), Some(false));
        assert_eq!(found_in(&json!({ "result": { "type": "undefined" } })), None);
        assert_eq!(found_in(&json!({ "result": { "type": "object" }, "exceptionDetails": { "text": "x" } })), None);
    }

    #[test]
    fn the_authenticator_is_a_user_verifying_platform_one_that_says_it_is_backed_up() {
        let o = options();
        assert_eq!(o["transport"], "internal");
        assert_eq!(o["hasUserVerification"], true);
        assert_eq!(o["hasResidentKey"], true);
        assert_eq!(o["defaultBackupEligibility"], true);
        assert_eq!(o["defaultBackupState"], true);
    }
}
