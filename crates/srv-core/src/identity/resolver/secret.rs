// Copyright 2025-2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! [`resolve_secret`]: turning a `SecretRef` into a plaintext credential.
//!
//! Split out of the single ~2193-line `resolver.rs` (pure relocation, no
//! behavior change).

use std::collections::BTreeMap;
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use zeroize::Zeroizing;

use crate::backend::storage::store::{SecretRef, Store};
use crate::backend::vault::aws_import::{self, Source};
use crate::identity::aws_broker::mint::{HostRunner, Runner};

use super::errors::ResolverError;

/// Resolve a `SecretRef` to the plaintext credential string. Each
/// backend has a distinct path:
///
/// - **Env**: read `env_var` from the srv process's own environment.
///   Caller is expected to have set this in their shell or a
///   .env-style loader before launching AgentMux.
/// - **PlaintextDev**: return the literal stored string. **Debug
///   builds only** — guarded behind `cfg(debug_assertions)`. In
///   release builds, the same call returns
///   [`ResolverError::PlaintextDevDisabledInRelease`] so a forgotten
///   dev-secret never leaks into a packaged binary. Reagent P1 on
///   PR #751 caught the missing guard. Phase 3's encrypted vault is
///   the production path.
/// - **SecretsManager**: read from AWS Secrets Manager with the host's own AWS login, the whole secret or the
///   field `sm_json_path` names. A failed read is [`ResolverError::SecretsManagerRead`].
///
/// The value is the credential to use: an account connected with OAuth
/// stores a JSON token blob, of which only its `access_token` is the
/// credential (`oauth_tokens::bearer_value`). A plain key is unchanged.
pub fn resolve_secret(secret_ref: &SecretRef) -> Result<String, ResolverError> {
    resolve_stored(secret_ref).map(crate::identity::oauth_tokens::bearer_value)
}

/// An account connected with OAuth (GitHub's tokens last hours) is refreshed before its token goes
/// into an agent's environment, so a launch after the expiry doesn't hand out a dead token. The
/// token itself comes from the sealed connector store (or the OS store an older account still
/// uses), never from a second read of a blob: `access_token_for` owns the refresh, the cache and
/// the needs-reconnect status. Best effort, as before: a refresh that fails for a reason other than
/// a refused grant (offline, a provider outage) logs and the stored access token is used; a refused
/// grant marks the account as needing to be reconnected and is an error. Runs on the blocking thread
/// the injection already uses; with no runtime (a test), `None` and the caller reads what it
/// otherwise would.
fn oauth_access_token(
    account: &crate::backend::storage::store::IdentityAccount,
    id_store: &std::sync::Arc<Store>,
    identity_store: &std::sync::Arc<Store>,
) -> Option<Result<String, ResolverError>> {
    if account.kind != "oauth" || !matches!(account.secret_ref, SecretRef::Keychain { .. }) {
        return None;
    }
    let Ok(runtime) = tokio::runtime::Handle::try_current() else { return None };
    let result = runtime.block_on(async {
        let refreshed = crate::identity::oauth_tokens::access_token_for(
            &crate::identity::oauth_tokens::LiveHttp,
            &crate::identity::oauth_tokens::ConnectorTokens,
            id_store,
            identity_store,
            account,
            Some(id_store),
        )
        .await;
        match refreshed {
            Ok(token) => Ok(token.to_string()),
            // The grant is gone: the account has to be reconnected, so the launch is refused with it.
            Err(e) if e.starts_with(crate::identity::oauth_tokens::RECONNECT_NEEDED) => Err(e),
            Err(e) => {
                use crate::identity::oauth_tokens::{ConnectorTokens, TokenSecrets};
                match ConnectorTokens.get(&account.id).await {
                    Ok(Some(raw)) => {
                        tracing::info!(target: "identity", account_id = %account.id, error = %e, "identity.oauth: the token couldn't be refreshed before launch; using the stored one");
                        Ok(crate::identity::oauth_tokens::bearer_value(raw.to_string()))
                    }
                    Ok(None) => Err(e),
                    Err(store_err) => Err(format!("{e}; the stored token could not be read: {store_err}")),
                }
            }
        }
    });
    Some(result.map_err(ResolverError::KeychainError))
}

/// [`resolve_secret`] for an account about to go into an agent's environment: an OAuth token is
/// refreshed (or read from the sealed store) first.
pub fn resolve_account_secret(
    account: &crate::backend::storage::store::IdentityAccount,
    id_store: &std::sync::Arc<Store>,
    identity_store: &std::sync::Arc<Store>,
) -> Result<String, ResolverError> {
    if let Some(token) = oauth_access_token(account, id_store, identity_store) {
        return token;
    }
    if matches!(account.secret_ref, SecretRef::Vault { .. }) {
        return read_vault_key(account, identity_store);
    }
    // An api-key account whose key is still in the OS secret store: the read below already happens
    // for every launch, and the first one that succeeds moves the key into the Vault (see
    // `move_keychain_key_to_the_vault`). The kinds are named, not "anything that is not oauth": only
    // an account key is this migration's. An OAuth account's OS-store entry is its token blob.
    if matches!(account.kind.as_str(), "api_key" | "pat") && matches!(account.secret_ref, SecretRef::Keychain { .. }) {
        let stored = resolve_stored(&account.secret_ref);
        if let Ok(key) = &stored {
            move_keychain_key_to_the_vault(account, key, id_store, identity_store);
        }
        if stored.is_err() {
            // The caller may hold a row read just before another launch moved the key into the Vault: the OS
            // entry is gone then, and the row now points at the Vault. Read the row again before failing.
            if let Ok(Some(current)) = id_store.identity_get(&account.id) {
                if matches!(current.secret_ref, SecretRef::Vault { .. }) {
                    return read_vault_key(&current, identity_store);
                }
            }
        }
        return stored.map(crate::identity::oauth_tokens::bearer_value);
    }
    resolve_stored(&account.secret_ref).map(crate::identity::oauth_tokens::bearer_value)
}

/// An account key kept in the Vault, as the credential to use.
fn read_vault_key(
    account: &crate::backend::storage::store::IdentityAccount,
    identity_store: &std::sync::Arc<Store>,
) -> Result<String, ResolverError> {
    crate::backend::vault::account_key::read(identity_store, &account.id, &account.secret_ref)
        .map(|key| crate::identity::oauth_tokens::bearer_value(key.to_string()))
        .map_err(ResolverError::VaultError)
}

/// The accounts being moved right now, so two launches that start together make one Vault entry.
static MIGRATING: std::sync::LazyLock<Mutex<std::collections::HashSet<String>>> =
    std::sync::LazyLock::new(|| Mutex::new(std::collections::HashSet::new()));

/// A key an older account kept in the OS secret store becomes a Vault entry, and the row points at
/// it. It runs only after the key was read (so no new prompt), one account at a time, and only while
/// the row still points at the OS store; anything that fails leaves the account exactly where it was,
/// and the OS entry is deleted only after the row is saved. Best effort: a failure is a log line.
fn move_keychain_key_to_the_vault(
    account: &crate::backend::storage::store::IdentityAccount,
    key: &str,
    id_store: &std::sync::Arc<Store>,
    identity_store: &std::sync::Arc<Store>,
) {
    {
        let mut moving = MIGRATING.lock().unwrap_or_else(PoisonError::into_inner);
        if !moving.insert(account.id.clone()) {
            return;
        }
    }
    let outcome = (|| -> Result<(), String> {
        let Some(current) = id_store.identity_get(&account.id).map_err(|e| e.to_string())? else {
            return Ok(());
        };
        if !matches!(current.secret_ref, SecretRef::Keychain { .. }) {
            // Another launch moved it between this read and this moment.
            return Ok(());
        }
        // A launch must never make the Vault key: on a desktop that can be a keychain item another
        // build owns, and macOS can ask. So the move happens only when the key is already readable.
        if crate::backend::vault::seal::key(false).is_err() {
            return Ok(());
        }
        let moved_to = crate::backend::vault::account_key::create_by_agentmux(identity_store, &current.id, &current.provider, &current.name, key)?;
        let mut moved = current.clone();
        moved.secret_ref = moved_to.clone();
        if let Err(e) = id_store.identity_upsert_with_mirror(identity_store, &moved) {
            // Leave no entry behind that no account points at; the OS store still has the key.
            let _ = crate::backend::vault::account_key::remove(identity_store, &current.id, &moved_to);
            return Err(e.to_string());
        }
        // Read the key back from the Vault before the OS copy goes: the row points there now, so an
        // entry that cannot be opened would leave the account with no usable key at all.
        let readable = matches!(
            crate::backend::vault::account_key::read(identity_store, &current.id, &moved_to),
            Ok(value) if value.as_str() == key
        );
        if !readable {
            // Put the account back where it was, and leave no orphan entry.
            let _ = id_store.identity_upsert_with_mirror(identity_store, &current);
            let _ = crate::backend::vault::account_key::remove(identity_store, &current.id, &moved_to);
            return Err("the Vault entry could not be read back; the account stays where it was".to_string());
        }
        // The row points at the Vault now and the entry opens; the OS entry is stale. A failure here
        // costs nothing: the keychain copy is simply unused.
        if let Err(e) = crate::identity::secret_store::delete(&current.id) {
            tracing::info!(target: "identity", account_id = %current.id, error = %e, "identity.key: moved into the Vault; its old OS store entry stayed");
        }
        Ok(())
    })();
    MIGRATING.lock().unwrap_or_else(PoisonError::into_inner).remove(&account.id);
    match outcome {
        Ok(()) => tracing::info!(target: "identity", account_id = %account.id, "identity.key: moved an account key from the OS secret store into the Vault"),
        Err(e) => tracing::info!(target: "identity", account_id = %account.id, error = %e, "identity.key: could not move an account key into the Vault; it stays where it was"),
    }
}

/// An AWS Secrets Manager secret's text (or the field `json_path` names in a JSON one), read with the host's own AWS
/// login by the reader the Vault's backed entries use (`vault::aws_import::read_value_blocking`). On the blocking thread
/// the injection already runs on.
///
/// The model gateway asks for an account's key on every request, and each ask here is a run of the AWS CLI and a
/// billed Secrets Manager call, so a value read is kept for [`SM_CACHE_TTL`]: a rotation reaches the next request
/// within that time. A failed read is not kept. (A Vault backed entry reads at each use and keeps nothing.)
fn secrets_manager_value<R: Runner>(runner: &R, path: &str, json_path: Option<&str>) -> Result<String, ResolverError> {
    secrets_manager_value_at(runner, path, json_path, Instant::now())
}

/// How long a value read from Secrets Manager is reused by the resolver.
const SM_CACHE_TTL: Duration = Duration::from_secs(30);

type SmCache = BTreeMap<(String, Option<String>), (Instant, Zeroizing<String>)>;
static SM_CACHE: Mutex<SmCache> = Mutex::new(BTreeMap::new());

fn secrets_manager_value_at<R: Runner>(runner: &R, path: &str, json_path: Option<&str>, now: Instant) -> Result<String, ResolverError> {
    let place = (path.to_string(), json_path.map(str::to_string));
    if let Some((read_at, value)) = SM_CACHE.lock().unwrap_or_else(PoisonError::into_inner).get(&place) {
        if now.saturating_duration_since(*read_at) < SM_CACHE_TTL {
            return Ok(value.to_string());
        }
    }
    let source = Source { aws_secret_id: path.to_string(), key: json_path.map(str::to_string), ..Default::default() };
    let source = aws_import::check_source(&source).map_err(ResolverError::SecretsManagerRead)?;
    let value = aws_import::read_value_blocking(runner, &source).map_err(ResolverError::SecretsManagerRead)?;
    let mut cache = SM_CACHE.lock().unwrap_or_else(PoisonError::into_inner);
    cache.retain(|_, (read_at, _)| now.saturating_duration_since(*read_at) < SM_CACHE_TTL);
    cache.insert(place, (now, value.clone()));
    Ok(value.to_string())
}

fn resolve_stored(secret_ref: &SecretRef) -> Result<String, ResolverError> {
    match secret_ref {
        SecretRef::Env { env_var } => std::env::var(env_var)
            .map_err(|_| ResolverError::EnvVarMissing(env_var.clone())),
        SecretRef::PlaintextDev { plaintext_dev } => {
            #[cfg(debug_assertions)]
            {
                Ok(plaintext_dev.clone())
            }
            #[cfg(not(debug_assertions))]
            {
                let _ = plaintext_dev;
                Err(ResolverError::PlaintextDevDisabledInRelease)
            }
        }
        SecretRef::SecretsManager { sm_path, sm_json_path } => secrets_manager_value(&HostRunner, sm_path, sm_json_path.as_deref()),
        SecretRef::OAuthConfigDir { dir } => {
            // Read but ignored — the resolver doesn't consume the
            // pointer; PR B's oauth-class dispatch in
            // `inject_identity_env` reads `dir` and sets the
            // provider's config-dir env var directly, bypassing
            // `resolve_secret` entirely.
            let _ = dir;
            Err(ResolverError::OAuthConfigDirNotASecret)
        }
        SecretRef::Keychain { account, .. } => {
            // Account API keys: pull the plaintext from the OS
            // keychain at spawn time. The account string is
            // `acct:<account_id>`; secret_store reconstructs the key
            // from the id, so strip the namespace prefix here.
            let account_id = account.strip_prefix("acct:").unwrap_or(account);
            crate::identity::secret_store::get(account_id)
                .map(|z| z.to_string())
                .map_err(ResolverError::KeychainError)
        }
        SecretRef::Vault { .. } => Err(ResolverError::VaultError("an account is required to read a Vault key".into())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // PlaintextDev-using tests are gated behind cfg(debug_assertions)
    // because release builds reject PlaintextDev with
    // ResolverError::PlaintextDevDisabledInRelease, so the assertions
    // below would fail under `cargo test --release`. Reagent P2
    // (PR #751). The Env / SecretsManager / unknown-provider paths
    // are tested separately and have no debug-only dependency.

    #[cfg(test)]
    fn an_account(id: &str, kind: &str, secret_ref: SecretRef) -> crate::backend::storage::store::IdentityAccount {
        crate::backend::storage::store::IdentityAccount {
            id: id.to_string(),
            name: "work".to_string(),
            provider: "anthropic".to_string(),
            kind: kind.to_string(),
            display_name: String::new(),
            secret_ref,
            context: serde_json::json!({}),
            status: "valid".to_string(),
            created_at: 1,
            updated_at: 1,
        }
    }

    /// One file store for every test in this file: choosing it is process-global (a `OnceLock`), so a
    /// per-test temp directory would be deleted while a later test still uses it. It is kept for the
    /// whole process on purpose.
    fn test_file_store() {
        static DIR: std::sync::LazyLock<std::path::PathBuf> = std::sync::LazyLock::new(|| {
            let dir = tempfile::tempdir().expect("a temporary secrets directory");
            let path = dir.path().join("secrets");
            std::mem::forget(dir);
            path
        });
        let _ = crate::identity::secret_store::use_file_store(DIR.clone());
    }

    /// An api-key account an older build kept in the OS secret store: the first read that succeeds
    /// moves it into the Vault, the row then points there, and the OS entry is gone. No new prompt:
    /// the read is the one a launch already does.
    #[test]
    fn a_legacy_keychain_key_moves_into_the_vault_when_it_is_next_read() {
        test_file_store();
        crate::backend::vault::seal::use_test_key();
        crate::identity::secret_store::put("acct-legacy", "sk-legacy").unwrap();

        let store = std::sync::Arc::new(Store::open_in_memory().unwrap());
        store.apply_identity_schema_for_tests().unwrap();
        let account = an_account(
            "acct-legacy",
            "api_key",
            SecretRef::Keychain { service: "agentmux".into(), account: "acct:acct-legacy".into() },
        );
        store.identity_upsert(&account).unwrap();

        assert_eq!(resolve_account_secret(&account, &store, &store).unwrap(), "sk-legacy", "the launch still gets its key");

        let moved = store.identity_get("acct-legacy").unwrap().expect("the account stays");
        let SecretRef::Vault { entry, .. } = &moved.secret_ref else { panic!("the key did not move into the Vault") };
        assert!(store.vault_get(entry).unwrap().is_some(), "the Vault entry exists");
        assert!(crate::identity::secret_store::get_optional("acct-legacy").unwrap().is_none(), "the OS entry is gone");
        assert_eq!(resolve_account_secret(&moved, &store, &store).unwrap(), "sk-legacy", "it reads from the Vault now");
        assert!(!serde_json::to_string(&moved).unwrap().contains("sk-legacy"), "the row still holds no key");
    }

    /// A caller that read the account row just before another launch moved its key still holds the OS-store
    /// reference. The OS entry is gone by then, so the read of it fails; the row is read again and the key comes
    /// from the Vault, not as an error.
    #[test]
    fn a_stale_account_row_still_resolves_after_the_key_moved() {
        test_file_store();
        crate::backend::vault::seal::use_test_key();
        crate::identity::secret_store::put("acct-stale", "sk-stale").unwrap();

        let store = std::sync::Arc::new(Store::open_in_memory().unwrap());
        store.apply_identity_schema_for_tests().unwrap();
        let account = an_account(
            "acct-stale",
            "api_key",
            SecretRef::Keychain { service: "agentmux".into(), account: "acct:acct-stale".into() },
        );
        store.identity_upsert(&account).unwrap();

        // Another launch moves the key; this caller's snapshot of the row is from before.
        assert_eq!(resolve_account_secret(&account, &store, &store).unwrap(), "sk-stale");
        let moved = store.identity_get("acct-stale").unwrap().unwrap();
        assert!(matches!(moved.secret_ref, SecretRef::Vault { .. }), "the key moved");
        assert!(crate::identity::secret_store::get_optional("acct-stale").unwrap().is_none(), "the OS entry is gone");

        assert_eq!(resolve_account_secret(&account, &store, &store).unwrap(), "sk-stale", "the old snapshot resolves");
    }

    /// With no key anywhere, the stale read still fails: the second read does not make one up.
    #[test]
    fn a_missing_key_with_a_row_still_in_the_os_store_is_still_an_error() {
        test_file_store();
        let store = std::sync::Arc::new(Store::open_in_memory().unwrap());
        store.apply_identity_schema_for_tests().unwrap();
        let account = an_account(
            "acct-absent",
            "api_key",
            SecretRef::Keychain { service: "agentmux".into(), account: "acct:acct-absent".into() },
        );
        store.identity_upsert(&account).unwrap();
        assert!(resolve_account_secret(&account, &store, &store).is_err());
    }

    /// An OAuth account's OS-store entry is its token blob, not an api key: it is not this migration's.
    #[test]
    fn an_oauth_accounts_token_blob_is_left_where_the_cli_keeps_it() {
        test_file_store();
        crate::backend::vault::seal::use_test_key();
        crate::identity::secret_store::put("acct-oauth", r#"{"access_token":"gho_live","refresh_token":null,"expires_at":0}"#).unwrap();

        let store = std::sync::Arc::new(Store::open_in_memory().unwrap());
        store.apply_identity_schema_for_tests().unwrap();
        let account = an_account(
            "acct-oauth",
            "oauth",
            SecretRef::Keychain { service: "agentmux".into(), account: "acct:acct-oauth".into() },
        );
        store.identity_upsert(&account).unwrap();

        assert_eq!(resolve_account_secret(&account, &store, &store).unwrap(), "gho_live");
        let after = store.identity_get("acct-oauth").unwrap().unwrap();
        assert!(matches!(after.secret_ref, SecretRef::Keychain { .. }), "still where it was");
        assert!(crate::identity::secret_store::get_optional("acct-oauth").unwrap().is_some());
    }

    /// Only an account key moves: a `role` account's OS-store value is not one, and stays.
    #[test]
    fn another_kind_of_account_is_left_where_it_is() {
        test_file_store();
        crate::backend::vault::seal::use_test_key();
        crate::identity::secret_store::put("acct-role", "role-secret").unwrap();

        let store = std::sync::Arc::new(Store::open_in_memory().unwrap());
        store.apply_identity_schema_for_tests().unwrap();
        let account = an_account(
            "acct-role",
            "role",
            SecretRef::Keychain { service: "agentmux".into(), account: "acct:acct-role".into() },
        );
        store.identity_upsert(&account).unwrap();

        assert_eq!(resolve_account_secret(&account, &store, &store).unwrap(), "role-secret");
        let after = store.identity_get("acct-role").unwrap().unwrap();
        assert!(matches!(after.secret_ref, SecretRef::Keychain { .. }), "not an account key, not moved");
    }

    /// A launch must never make the Vault key: with none readable, the account stays where it is.
    #[test]
    fn a_launch_without_a_vault_key_does_not_make_one() {
        if crate::backend::vault::seal::cached().is_some() {
            return; // another test in this process read a test key; nothing to observe
        }
        test_file_store();
        crate::identity::secret_store::put("acct-nokey", "sk-no-key").unwrap();

        let store = std::sync::Arc::new(Store::open_in_memory().unwrap());
        store.apply_identity_schema_for_tests().unwrap();
        let account = an_account(
            "acct-nokey",
            "api_key",
            SecretRef::Keychain { service: "agentmux".into(), account: "acct:acct-nokey".into() },
        );
        store.identity_upsert(&account).unwrap();

        assert_eq!(resolve_account_secret(&account, &store, &store).unwrap(), "sk-no-key");
        if crate::backend::vault::seal::cached().is_some() {
            return; // a parallel test in this process read a key while this one ran; nothing to observe
        }
        let after = store.identity_get("acct-nokey").unwrap().unwrap();
        assert!(matches!(after.secret_ref, SecretRef::Keychain { .. }), "no Vault key, no move");
        assert!(crate::backend::vault::seal::cached().is_none(), "and no key was made");
    }

    #[cfg(debug_assertions)]
    #[test]
    fn resolve_plaintext_dev() {
        let s = resolve_secret(&SecretRef::PlaintextDev {
            plaintext_dev: "ghp_test123".to_string(),
        })
        .unwrap();
        assert_eq!(s, "ghp_test123");
    }

    /// An OAuth-connected GitHub account stores a JSON blob; the agent's
    /// `GH_TOKEN` is its access token, not the blob (spec §2.3's bug).
    #[cfg(debug_assertions)]
    #[test]
    fn resolve_an_oauth_token_blob_to_its_access_token() {
        let s = resolve_secret(&SecretRef::PlaintextDev {
            plaintext_dev: r#"{"access_token":"gho_oauth","refresh_token":null,"expires_at":0}"#.to_string(),
        })
        .unwrap();
        assert_eq!(s, "gho_oauth");
    }

    #[test]
    fn resolve_env_var_blob_and_plain_values() {
        let var = "AGENTMUX_TEST_RESOLVE_SECRET_BLOB_Q7Z";
        std::env::set_var(var, r#"{"access_token":"gho_env"}"#);
        assert_eq!(resolve_secret(&SecretRef::Env { env_var: var.to_string() }).unwrap(), "gho_env");
        std::env::set_var(var, "ghp_plain_env");
        assert_eq!(resolve_secret(&SecretRef::Env { env_var: var.to_string() }).unwrap(), "ghp_plain_env");
        std::env::remove_var(var);
    }

    #[test]
    fn resolve_env_var_missing() {
        let res = resolve_secret(&SecretRef::Env {
            env_var: "AGENTMUX_TEST_NEVER_SET_X9Q".to_string(),
        });
        assert!(matches!(res, Err(ResolverError::EnvVarMissing(_))));
    }

    /// A secret in AWS Secrets Manager resolves through the reader the Vault's backed entries use (the AWS CLI is a
    /// stand-in, the secret invented): the whole text, or the field `sm_json_path` names.
    #[test]
    fn resolve_secrets_manager_reads_the_secret_or_a_field_of_it() {
        use crate::backend::vault::backed::tests::Aws;
        let aws = Aws::with(&[("svc/example-key", Ok(r#"{"db": {"password": "pw-from-aws"}}"#)), ("svc/plain", Ok("plain-from-aws"))]);
        assert_eq!(secrets_manager_value(&aws, "svc/example-key", Some("db.password")).unwrap(), "pw-from-aws");
        assert_eq!(secrets_manager_value(&aws, "svc/plain", None).unwrap(), "plain-from-aws");
        let missing = secrets_manager_value(&aws, "svc/absent", None);
        assert!(matches!(&missing, Err(ResolverError::SecretsManagerRead(why)) if why.contains("AWS has no secret")), "{missing:?}");
        // The id goes to the CLI as an argument: one that isn't a secret's name never gets there.
        assert!(matches!(secrets_manager_value(&aws, "--query x", None), Err(ResolverError::SecretsManagerRead(_))));
    }

    /// The model gateway asks for a key on every request: a value read is reused for 30 s, then read again, and a
    /// failed read is not kept.
    #[test]
    fn resolve_secrets_manager_reuses_a_read_for_a_short_while() {
        use crate::backend::vault::backed::tests::Aws;
        let aws = Aws::with(&[("svc/rotating-key", Ok("first-from-aws"))]);
        let t0 = Instant::now();
        assert_eq!(secrets_manager_value_at(&aws, "svc/rotating-key", None, t0).unwrap(), "first-from-aws");
        aws.change("svc/rotating-key", "second-from-aws");
        assert_eq!(secrets_manager_value_at(&aws, "svc/rotating-key", None, t0 + Duration::from_secs(10)).unwrap(), "first-from-aws");
        assert_eq!(aws.reads(), 1, "a second ask within the time costs no call");
        assert_eq!(secrets_manager_value_at(&aws, "svc/rotating-key", None, t0 + Duration::from_secs(31)).unwrap(), "second-from-aws");
        assert_eq!(aws.reads(), 2);

        let down = Aws::with(&[]);
        assert!(secrets_manager_value_at(&down, "svc/not-yet-there", None, t0).is_err());
        assert_eq!(down.reads(), 1);
        assert!(secrets_manager_value_at(&down, "svc/not-yet-there", None, t0).is_err());
        assert_eq!(down.reads(), 2, "a failed read is asked again, not kept");
    }

    #[test]
    fn resolve_oauth_config_dir_is_not_a_secret() {
        // OAuthConfigDir is a pointer to a CLI-managed token directory,
        // not a resolvable secret string. PR B's oauth-class dispatch
        // in `inject_identity_env` reads `dir` and sets the provider's
        // config-dir env var directly, bypassing `resolve_secret`. The
        // error here is a guard against a caller forgetting that
        // dispatch — pre-PR-B nothing produces this variant, but the
        // arm has to exist for the match to be exhaustive.
        let res = resolve_secret(&SecretRef::OAuthConfigDir {
            dir: "/path/to/bundle/claude".to_string(),
        });
        assert!(matches!(res, Err(ResolverError::OAuthConfigDirNotASecret)));
    }
}
