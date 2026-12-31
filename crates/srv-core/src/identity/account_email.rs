// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The login email of an OAuth provider account, read from the account's own
//! config dir — `SPEC_ACCOUNT_EMAIL_IN_ARMORY_2026_09_23.md` §4.
//!
//! #3541 recorded the email only when the login transcript printed one, and
//! Claude's login does not, so every Claude account showed its generic name
//! (`claude-oauth`). The CLI does record who is signed in: Claude writes
//! `oauthAccount.emailAddress` to `.claude.json` inside the config dir the
//! account's `SecretRef::OAuthConfigDir` points at. Reading it there covers
//! accounts that authenticated before #3541 (the backfill) and follows a
//! re-login as a different user.

use crate::backend::storage::identities::{IdentityAccount, SecretRef};

/// The email the provider CLI recorded in `dir`, if any. Claude (`claude`, or its `claude-code` alias) writes
/// one, agy's login log names one, and Muse, Copilot (its GitHub user name), Grok and Codex keep theirs in their own auth files
/// (`account_identity_files.rs`); other providers return `None` and keep showing their name. The ambient `~/.claude` is skipped: a
/// legacy account bound there shares credentials with a terminal `claude`,
/// whose own config (`~/.claude.json`) is outside it, so the `.claude.json`
/// inside may name a user no longer signed in.
pub fn email_from_oauth_dir(provider: &str, dir: &str) -> Option<String> {
    // agy records it in its own login log, inside the account's folder (`agy_signin::account_email`).
    if provider == "agy" {
        return crate::backend::agy_signin::account_email(std::path::Path::new(dir));
    }
    // Muse, Copilot, Grok and Codex keep who is signed in in their own auth files; Copilot has no address, so its GitHub
    // user name stands in (`account_identity_files.rs`).
    if matches!(provider, "muse" | "copilot" | "grok" | "codex") {
        return super::account_identity_files::identity_from_dir(provider, dir);
    }
    let account = oauth_account(provider, dir)?;
    let email = account.get("emailAddress")?.as_str()?.trim();
    (!email.is_empty()).then(|| email.to_string())
}

/// The organisation the login in `dir` belongs to (`oauthAccount.organizationName`), when the CLI recorded one:
/// what tells a personal sign-in and a Team one of the same email apart.
pub fn organization_name_from_oauth_dir(provider: &str, dir: &str) -> Option<String> {
    let account = oauth_account(provider, dir)?;
    let name = account.get("organizationName")?.as_str()?.trim();
    (!name.is_empty()).then(|| name.to_string())
}

/// The id of that organisation (`oauthAccount.organizationUuid`): the same after a rename, which its name is not.
pub fn organization_id_from_oauth_dir(provider: &str, dir: &str) -> Option<String> {
    let account = oauth_account(provider, dir)?;
    let id = account.get("organizationUuid")?.as_str()?.trim();
    (!id.is_empty()).then(|| id.to_string())
}

/// The Anthropic identity a Claude config dir is signed in as: a short hash
/// of `oauthAccount.accountUuid` and `oauthAccount.organizationUuid`
/// (SPEC_RESUME_GATE_AND_SAME_IDENTITY_CONTINUATION_2026_09_25.md §4.1).
/// Not the email: one email can belong to several organizations, a
/// personal one and a Team one, and a session from one isn't the other's.
/// Hashed because it goes into a log every srv on the host shares. `None`
/// on the same terms as [`email_from_oauth_dir`], or when either id is
/// missing.
pub fn identity_key_from_oauth_dir(provider: &str, dir: &str) -> Option<String> {
    use sha2::{Digest, Sha256};
    let account = oauth_account(provider, dir)?;
    let id = |k: &str| account.get(k)?.as_str().map(str::trim).filter(|v| !v.is_empty());
    let (account_uuid, org_uuid) = (id("accountUuid")?, id("organizationUuid")?);
    let digest = Sha256::digest(format!("claude\0{account_uuid}\0{org_uuid}").as_bytes());
    Some(hex::encode(digest)[..16].to_string())
}

/// The provider's own id of the account a login in `dir` is signed in as, for telling copies of one login apart
/// (`account_merge`): Claude's account and organisation ([`identity_key_from_oauth_dir`]), Codex's workspace (the
/// ChatGPT account id in its `auth.json`, or the one kept beside it while that file is sealed away between runs).
/// `None` for a provider that keeps no such id, or a folder that doesn't say. Hashed, as the identity key is.
pub fn merge_key_from_oauth_dir(provider: &str, dir: &str) -> Option<String> {
    use sha2::{Digest, Sha256};
    if provider != "codex" {
        return identity_key_from_oauth_dir(provider, dir);
    }
    let id = super::account_identity_files::codex_workspace(dir)?;
    let digest = Sha256::digest(format!("codex\0{id}").as_bytes());
    Some(hex::encode(digest)[..16].to_string())
}

/// `oauthAccount` from the `.claude.json` Claude writes into `dir`.
fn oauth_account(provider: &str, dir: &str) -> Option<serde_json::Value> {
    if !matches!(provider, "claude" | "claude-code") || dir.is_empty() {
        return None;
    }
    let claude = crate::backend::providers::get_provider("claude")?;
    if crate::backend::providers::is_provider_ambient_home_dir(claude, dir) {
        return None;
    }
    let raw = std::fs::read_to_string(std::path::Path::new(dir).join(".claude.json")).ok()?;
    let mut json: serde_json::Value = serde_json::from_str(&raw).ok()?;
    Some(json.get_mut("oauthAccount")?.take())
}

/// Set `account.context.email` from its config dir when that differs from
/// what is stored, and return the new email (the caller persists only that
/// field, `Store::identity_set_context_email`). A different email replaces
/// the stored one — an account re-authenticated as another user must not
/// keep showing the old address (§4). An account whose dir reports no email
/// is left as it is.
pub fn refresh_account_email(account: &mut IdentityAccount) -> Option<String> {
    if account.kind != "oauth" {
        return None;
    }
    let SecretRef::OAuthConfigDir { dir } = &account.secret_ref else {
        return None;
    };
    let email = email_from_oauth_dir(&account.provider, dir)?;
    if account.context.get("email").and_then(|v| v.as_str()) == Some(email.as_str()) {
        return None;
    }
    if !account.context.is_object() {
        account.context = serde_json::json!({});
    }
    account.context["email"] = serde_json::Value::String(email.clone());
    Some(email)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn account(dir: &str, context: serde_json::Value) -> IdentityAccount {
        IdentityAccount {
            id: "acc-1".into(),
            name: "claude-oauth".into(),
            provider: "claude".into(),
            kind: "oauth".into(),
            display_name: String::new(),
            secret_ref: SecretRef::OAuthConfigDir { dir: dir.into() },
            context,
            status: "valid".into(),
            created_at: 0,
            updated_at: 0,
        }
    }

    fn dir_with(claude_json: &str) -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join(".claude.json"), claude_json).unwrap();
        dir
    }

    #[test]
    fn reads_the_organisation_a_login_belongs_to() {
        let dir = dir_with(r#"{"oauthAccount":{"emailAddress":"me@example.com","organizationName":" Acme Team "}}"#);
        let d = dir.path().to_str().unwrap();
        assert_eq!(organization_name_from_oauth_dir("claude", d).as_deref(), Some("Acme Team"));
        let none = dir_with(r#"{"oauthAccount":{"emailAddress":"me@example.com","organizationName":""}}"#);
        assert_eq!(organization_name_from_oauth_dir("claude", none.path().to_str().unwrap()), None);
        assert_eq!(organization_name_from_oauth_dir("codex", d), None);
    }

    #[test]
    fn reads_claudes_recorded_login_email() {
        let dir = dir_with(r#"{"oauthAccount":{"emailAddress":" me@example.com "}}"#);
        let d = dir.path().to_str().unwrap();
        assert_eq!(email_from_oauth_dir("claude", d).as_deref(), Some("me@example.com"));
        assert_eq!(email_from_oauth_dir("claude-code", d).as_deref(), Some("me@example.com"));
        assert_eq!(email_from_oauth_dir("codex", d), None, "Codex reads its own auth.json, not Claude's file");
        let empty = dir_with(r#"{"oauthAccount":{"emailAddress":""}}"#);
        assert_eq!(email_from_oauth_dir("claude", empty.path().to_str().unwrap()), None);
        assert_eq!(email_from_oauth_dir("claude", "/no/such/dir"), None);
    }

    #[test]
    fn the_identity_key_is_the_account_and_organization_not_the_email() {
        let personal = dir_with(r#"{"oauthAccount":{"emailAddress":"me@example.com","accountUuid":"acc-1","organizationUuid":"org-personal"}}"#);
        let team = dir_with(r#"{"oauthAccount":{"emailAddress":"me@example.com","accountUuid":"acc-1","organizationUuid":"org-team"}}"#);
        let relogin = dir_with(r#"{"oauthAccount":{"emailAddress":"renamed@example.com","accountUuid":"acc-1","organizationUuid":"org-personal"}}"#);
        let key = |d: &tempfile::TempDir| identity_key_from_oauth_dir("claude", d.path().to_str().unwrap());

        let k = key(&personal).expect("a key");
        assert_eq!(k.len(), 16);
        assert!(!k.contains("acc-1") && !k.contains("org-personal"), "hashed, not the raw ids");
        assert_eq!(key(&relogin).as_deref(), Some(k.as_str()), "same account + org: same identity, whatever the email");
        assert_ne!(key(&team).as_deref(), Some(k.as_str()), "same email, other org: another identity");
        assert_eq!(
            identity_key_from_oauth_dir("claude-code", personal.path().to_str().unwrap()).as_deref(),
            Some(k.as_str())
        );
    }

    #[test]
    fn no_identity_key_without_both_ids() {
        for json in [
            r#"{"oauthAccount":{"emailAddress":"me@example.com","accountUuid":"acc-1"}}"#,
            r#"{"oauthAccount":{"organizationUuid":"org-1"}}"#,
            r#"{"oauthAccount":{"accountUuid":" ","organizationUuid":"org-1"}}"#,
            r#"{}"#,
            "not json",
        ] {
            let d = dir_with(json);
            assert_eq!(identity_key_from_oauth_dir("claude", d.path().to_str().unwrap()), None, "{json}");
        }
        let d = dir_with(r#"{"oauthAccount":{"accountUuid":"acc-1","organizationUuid":"org-1"}}"#);
        assert_eq!(identity_key_from_oauth_dir("codex", d.path().to_str().unwrap()), None);
        assert_eq!(identity_key_from_oauth_dir("claude", "/no/such/dir"), None);
    }

    #[test]
    fn the_merge_key_of_a_codex_login_is_its_workspace() {
        let codex = |workspace: &str| {
            let dir = tempfile::tempdir().unwrap();
            std::fs::write(dir.path().join("auth.json"), format!(r#"{{"tokens":{{"account_id":"{workspace}","access_token":"SECRET"}}}}"#)).unwrap();
            dir
        };
        let key = |d: &tempfile::TempDir| merge_key_from_oauth_dir("codex", d.path().to_str().unwrap());
        let (personal, again, team) = (codex("ws-personal"), codex("ws-personal"), codex("ws-team"));

        let k = key(&personal).expect("a key");
        assert_eq!(k.len(), 16);
        assert!(!k.contains("ws-personal"), "hashed, not the raw id");
        assert_eq!(key(&again).as_deref(), Some(k.as_str()), "the same workspace");
        assert_ne!(key(&team).as_deref(), Some(k.as_str()), "another workspace of the same email");
        assert_eq!(key(&tempfile::tempdir().unwrap()), None, "no auth.json");
        assert_eq!(merge_key_from_oauth_dir("codex", ""), None);
        assert_eq!(merge_key_from_oauth_dir("grok", personal.path().to_str().unwrap()), None, "no key kept for grok");

        // Between runs the file is sealed away and only the workspace it named is left beside it.
        let auth = std::fs::read_to_string(again.path().join("auth.json")).unwrap();
        crate::identity::account_identity_files::keep_codex_workspace(again.path(), &auth);
        std::fs::remove_file(again.path().join("auth.json")).unwrap();
        assert_eq!(key(&again).as_deref(), Some(k.as_str()), "a sealed sign-in is the same workspace");

        // A file that is there is read, never the id left by an earlier sign-in.
        std::fs::write(again.path().join("auth.json"), r#"{"OPENAI_API_KEY":"sk-x"}"#).unwrap();
        assert_eq!(key(&again), None, "a sign-in that names no workspace");
    }

    #[test]
    fn refresh_backfills_updates_and_leaves_alone() {
        let dir = dir_with(r#"{"oauthAccount":{"emailAddress":"new@example.com"}}"#);
        let d = dir.path().to_str().unwrap();

        let mut blank = account(d, serde_json::json!({}));
        assert_eq!(refresh_account_email(&mut blank).as_deref(), Some("new@example.com"), "backfilled");
        assert_eq!(blank.context["email"], "new@example.com");
        assert_eq!(refresh_account_email(&mut blank), None, "unchanged the second time");

        let mut stale = account(d, serde_json::json!({"email": "old@example.com", "k": 1}));
        assert!(refresh_account_email(&mut stale).is_some(), "a re-login as someone else");
        assert_eq!(stale.context["email"], "new@example.com");
        assert_eq!(stale.context["k"], 1, "other context kept");

        let mut unknown = account("/no/such/dir", serde_json::json!({"email": "kept@example.com"}));
        assert_eq!(refresh_account_email(&mut unknown), None, "no email on disk: left alone");
        assert_eq!(unknown.context["email"], "kept@example.com");
    }

    /// The backfill's write touches `context.email` only: other context keys,
    /// `status` and `updated_at` stand, and an account that is gone is not
    /// re-created.
    #[test]
    fn the_store_write_sets_the_email_and_nothing_else() {
        let store = crate::backend::storage::store::Store::open_in_memory().unwrap();
        let mut acct = account("/dir", serde_json::json!({"k": 1}));
        acct.status = "needs_reauth".into();
        acct.updated_at = 42;
        store.identity_upsert(&acct).unwrap();

        assert!(store.identity_set_context_email("acc-1", "me@example.com").unwrap());
        let got = store.identity_get("acc-1").unwrap().unwrap();
        assert_eq!(got.context["email"], "me@example.com");
        assert_eq!(got.context["k"], 1);
        assert_eq!(got.status, "needs_reauth");
        assert_eq!(got.updated_at, 42);

        assert!(!store.identity_set_context_email("acc-gone", "x@example.com").unwrap());
        assert!(store.identity_get("acc-gone").unwrap().is_none(), "never re-created");
    }
}
