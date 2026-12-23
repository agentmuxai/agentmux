// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Filesystem/directory provisioning for the pre-launch OAuth flow.
//!
//! Split out of `identity_handlers.rs` (module-organization pass, see
//! `docs/specs/PLAN_LOGIN_SINGLE_PATH_CONSOLIDATION_2026_07_20.md`) —
//! owns `compute_and_ensure_bundle_dir` (vestigial, bundle mode was
//! retired in Phase 4c of SPEC_PRESET_TO_BUNDLE_REFACTOR_2026_07_02.md,
//! kept only so the wire shape and its one call site in
//! `identity_handlers::register_identity_handlers` don't need touching)
//! and `compute_and_ensure_account_dir` (the live direct-account path).

use crate::backend::providers::get_provider;
use crate::backend::storage::store::Store;

/// Compute the per-bundle OAuth config dir + ensure it exists +
/// override the provider's `auth_config_dir_env_var` entry in `auth_env`.
///
/// Returns `Some(<absolute path string>)` when:
///   - `into_bundle_id` is `Some` and non-empty AND
///   - the provider is registered in the CLI provider registry AND
///   - the provider declares an `auth_config_dir_env_var` (oauth-class
///     providers per `identity::resolver::provider_class` — claude / codex /
///     gemini / copilot as of
///     REPORT_AUTH_ARCHITECTURE_STATE_AND_RETHINK_2026_07_21.md §2.5/§6) AND
///   - `DataPaths::from_env()` resolves AND
///   - `create_dir_all` succeeds.
///
/// Otherwise returns `None` and leaves `auth_env` untouched. Callers
/// must continue without per-bundle isolation (legacy ambient path,
/// or skip the binding-persist step) — never abort the OAuth start.
///
/// Per `docs/specs/archive/SPEC_OAUTH_IDENTITY_BUNDLES_2026_05_22.md` §4.5: the dir
/// (and the env-var key) come from the CLI provider registry
/// (`backend::providers::get_provider(id)`) so the resolver / spawn
/// path / OAuth-start handler never drift on which env var redirects
/// each CLI's config home. The single source of truth lives in
/// `crates/srv-core/src/backend/providers.rs`.
pub fn compute_and_ensure_bundle_dir(
    into_bundle_id: Option<&str>,
    provider_id: &str,
    auth_env: &mut std::collections::HashMap<String, String>,
) -> Option<String> {
    let bundle_id = into_bundle_id.filter(|s| !s.is_empty())?;
    // Gate on provider_class so api-key-class providers (which have a
    // registry entry with a non-empty `auth_config_dir_env_var` —
    // e.g. pi's) never go through the per-bundle
    // OAuth-dir path. Only providers `provider_class` classifies as
    // OAuth-class (claude / codex / gemini / copilot) get the
    // per-bundle override — see that function's own doc comment for the
    // current, authoritative set.
    match crate::identity::resolver::provider_class(provider_id) {
        Some(crate::identity::resolver::ProviderClass::OAuth { .. }) => {}
        _ => return None,
    }
    let provider = match get_provider(provider_id) {
        Some(p) => p,
        None => {
            // OAuth-class per provider_class but missing from the CLI
            // registry — should be impossible (resolver reads the env
            // var from the registry itself), but treat as a soft fail.
            tracing::warn!(
                target: "identity",
                provider_id,
                "auth.start: oauth-class provider not in registry — skipping per-bundle dir override"
            );
            return None;
        }
    };
    // Empty env-var name → no isolation possible (oauth-class providers
    // should never have this empty per spec, but belt-and-braces).
    if provider.auth_config_dir_env_var.is_empty() {
        return None;
    }
    let paths = match agentmux_common::DataPaths::from_env() {
        Some(p) => p,
        None => {
            tracing::warn!(
                target: "identity",
                provider_id,
                bundle_id,
                "auth.start: DataPaths::from_env() returned None — skipping per-bundle dir override"
            );
            return None;
        }
    };
    // identity_dir rejects unsafe path segments (empty / `.` / `..` /
    // segment with `/`, `\`, drive-letter, …). bundle_id comes from
    // the auth.start request body, so this guard prevents a crafted
    // id from escaping the identities root.
    let bundle_root = match paths.identity_dir(bundle_id) {
        Some(p) => p,
        None => {
            tracing::warn!(
                target: "identity",
                provider_id,
                bundle_id,
                "auth.start: bundle_id is not a safe path segment — skipping per-bundle dir override"
            );
            return None;
        }
    };
    let dir = bundle_root.join(provider.auth_dir_name);
    if let Err(e) = std::fs::create_dir_all(&dir) {
        tracing::warn!(
            target: "identity",
            provider_id,
            bundle_id,
            error = %e,
            path = %dir.display(),
            "auth.start: failed to create per-bundle config dir — skipping override"
        );
        return None;
    }
    let dir_str = dir.to_string_lossy().to_string();
    // Override (or insert) the provider's config-dir env var. The
    // frontend may have computed the legacy ambient dir via
    // `ensureAuthDir(providerId)` and put it here under the same key;
    // we replace it with the per-bundle dir so the OAuth CLI writes
    // its tokens inside the bundle, not in the ambient version-config
    // dir.
    auth_env.insert(
        provider.auth_config_dir_env_var.to_string(),
        dir_str.clone(),
    );
    tracing::info!(
        target: "identity",
        provider_id,
        bundle_id,
        env_var = provider.auth_config_dir_env_var,
        dir = %dir.display(),
        "auth.start: per-bundle OAuth config dir wired"
    );
    Some(dir_str)
}

/// Direct-account sibling of `compute_and_ensure_bundle_dir` (issue
/// #1624 PR-C Part B) — bypasses the bundle system entirely. Mints a
/// fresh `account_id` when `existing_account_id` is empty (first-time
/// OAuth connect); reuses it when non-empty
/// (Reconnect — refresh tokens in place, same isolation dir, same
/// account row updated in place).
///
/// Every fresh mint (`existing_account_id` empty) is swept for BEFORE it,
/// giving prior abandoned/failed attempts a chance to be cleaned up
/// (reagent finding on #2260 — see `sweep_orphaned_account_dirs`'s own
/// doc comment). 30 minutes comfortably clears every frontend poll
/// timeout in this flow (5 minutes, as of this writing) plus room for a
/// slow user plus one retry, so an in-progress login's dir is never
/// swept out from under it.
const ORPHAN_SWEEP_MIN_AGE_SECS: u64 = 30 * 60;

/// Before a fresh account's folder is made: removes the folders earlier abandoned sign-ins left. The sweep reads a folder with no
/// row in `store` as an orphan, so `store` must be the one those folders' accounts are in: the shared store. A channel's own store
/// (srv without the shared one: another version holds it, or it can't be opened) has none of the accounts added since they
/// moved there, and every real account's folder would look orphaned. When in doubt, nothing is swept.
fn sweep_before_a_fresh_mint(store: &Store, paths: &agentmux_common::DataPaths, provider_id: &str, account_id: &str, min_age_secs: u64) {
    if !store.holds_shared_accounts() {
        tracing::info!(
            target: "identity",
            provider_id,
            "auth.start (direct-account): no orphan sweep, this store is not the shared one that holds the accounts of these folders"
        );
        return;
    }
    let removed = crate::identity::cleanup::sweep_orphaned_account_dirs(store, &paths.identities_dir(), min_age_secs);
    if !removed.is_empty() {
        tracing::info!(
            target: "identity",
            provider_id,
            account_id,
            swept = removed.len(),
            "auth.start (direct-account): swept orphaned account dirs before minting a fresh one"
        );
    }
}

/// Returns `(account_id, dir)` — `account_id` is always populated (even
/// on a dir-resolution failure, so the caller can still log/track it);
/// `dir` is `None` on the same gate/registry/fs failures
/// `compute_and_ensure_bundle_dir` treats as soft failures — never
/// abort `auth.start` over a config-dir issue.
pub fn compute_and_ensure_account_dir(
    store: &Store,
    existing_account_id: &str,
    provider_id: &str,
    auth_env: &mut std::collections::HashMap<String, String>,
) -> (String, Option<String>) {
    compute_account_dir_swept_at(store, existing_account_id, provider_id, auth_env, ORPHAN_SWEEP_MIN_AGE_SECS)
}

/// [`compute_and_ensure_account_dir`] with the age a folder must reach before the sweep may remove it.
fn compute_account_dir_swept_at(
    store: &Store,
    existing_account_id: &str,
    provider_id: &str,
    auth_env: &mut std::collections::HashMap<String, String>,
    sweep_min_age_secs: u64,
) -> (String, Option<String>) {
    let account_id = if existing_account_id.is_empty() {
        uuid::Uuid::new_v4().to_string()
    } else {
        existing_account_id.to_string()
    };

    // Same provider_class gate as the bundle path — only providers
    // `provider_class` classifies as OAuth-class (claude / codex /
    // gemini / copilot as of
    // REPORT_AUTH_ARCHITECTURE_STATE_AND_RETHINK_2026_07_21.md §2.5/§6)
    // get a per-account isolation dir.
    match crate::identity::resolver::provider_class(provider_id) {
        Some(crate::identity::resolver::ProviderClass::OAuth { .. }) => {}
        _ => return (account_id, None),
    }
    let provider = match get_provider(provider_id) {
        Some(p) => p,
        None => {
            tracing::warn!(
                target: "identity",
                provider_id,
                account_id,
                "auth.start (direct-account): oauth-class provider not in registry — skipping config dir"
            );
            return (account_id, None);
        }
    };
    if provider.auth_config_dir_env_var.is_empty() {
        return (account_id, None);
    }
    let paths = match agentmux_common::DataPaths::from_env() {
        Some(p) => p,
        None => {
            tracing::warn!(
                target: "identity",
                provider_id,
                account_id,
                "auth.start (direct-account): DataPaths::from_env() returned None — skipping config dir"
            );
            return (account_id, None);
        }
    };
    if existing_account_id.is_empty() {
        sweep_before_a_fresh_mint(store, &paths, provider_id, &account_id, sweep_min_age_secs);
    }
    // identity_dir is already generic (not bundle-specific) — same
    // unsafe-path-segment rejection applies to account_id here.
    let account_root = match paths.identity_dir(&account_id) {
        Some(p) => p,
        None => {
            tracing::warn!(
                target: "identity",
                provider_id,
                account_id,
                "auth.start (direct-account): account_id is not a safe path segment — skipping config dir"
            );
            return (account_id, None);
        }
    };
    let dir = account_root.join(provider.auth_dir_name);
    if let Err(e) = std::fs::create_dir_all(&dir) {
        tracing::warn!(
            target: "identity",
            provider_id,
            account_id,
            error = %e,
            path = %dir.display(),
            "auth.start (direct-account): failed to create config dir — skipping"
        );
        return (account_id, None);
    }
    if provider.id == "codex" {
        crate::backend::codex_models::forget_models_on_sign_in(&dir);
    }
    let dir_str = dir.to_string_lossy().to_string();
    auth_env.insert(provider.auth_config_dir_env_var.to_string(), dir_str.clone());
    tracing::info!(
        target: "identity",
        provider_id,
        account_id,
        env_var = provider.auth_config_dir_env_var,
        dir = %dir.display(),
        "auth.start (direct-account): OAuth config dir wired"
    );
    (account_id, Some(dir_str))
}

/// The account directory a caller already chose, as `auth_env` names it under
/// the provider's `auth_config_dir_env_var`: the key that keeps a login the
/// caller persists itself (not `direct_account`) to one live session per
/// directory. `None` for a provider without one, or when it isn't set.
pub fn caller_auth_dir(
    provider_id: &str,
    auth_env: &std::collections::HashMap<String, String>,
) -> Option<String> {
    let var = get_provider(provider_id)?.auth_config_dir_env_var;
    if var.is_empty() {
        return None;
    }
    auth_env.get(var).filter(|d| !d.is_empty()).cloned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn caller_auth_dir_reads_the_providers_own_variable() {
        let mut env = std::collections::HashMap::new();
        assert_eq!(caller_auth_dir("claude", &env), None);
        env.insert("CLAUDE_CONFIG_DIR".to_string(), "/accounts/a".to_string());
        env.insert("CODEX_HOME".to_string(), "/accounts/b".to_string());
        assert_eq!(caller_auth_dir("claude", &env).as_deref(), Some("/accounts/a"));
        assert_eq!(caller_auth_dir("codex", &env).as_deref(), Some("/accounts/b"));
        env.insert("CLAUDE_CONFIG_DIR".to_string(), String::new());
        assert_eq!(caller_auth_dir("claude", &env), None);
        assert_eq!(caller_auth_dir("no-such-provider", &env), None);
    }

    // `AGENTMUX_HOME_OVERRIDE` is one of the process-global env vars
    // `crate::test_support::ISOLATED_AUTH_ENV_LOCK` exists specifically to
    // guard — a module-local lock here only serializes tests WITHIN this
    // module; `cargo test` runs a crate's tests in one multi-threaded
    // process, so a local-only lock still let this module's tests race
    // against any other module's tests touching the same var (confirmed
    // live: `server::app_api::bundle_self_get_registry_fallback_tests`
    // and `server::native_memory_handlers::tests`, both added for
    // SPEC_AGENT_PANE_HISTORY_ALIGNMENT_2026_08_05.md, intermittently
    // failed this module's `compute_account_dir_mints_fresh_id_when_
    // existing_is_empty` in full-suite runs — passed every time alone).
    // Reusing the crate-wide lock here closes that gap.
    use crate::test_support::ISOLATED_AUTH_ENV_LOCK as ENV_LOCK;

    #[test]
    fn compute_account_dir_mints_fresh_id_when_existing_is_empty() {
        let _lock = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let tmp = tempfile::TempDir::new().unwrap();
        std::env::set_var("AGENTMUX_HOME_OVERRIDE", tmp.path());
        let paths = agentmux_common::DataPaths::resolve(
            "0.0.0-test",
            &agentmux_common::RuntimeMode::Installed,
        )
        .unwrap();
        paths.ensure_dirs().unwrap();
        for (k, v) in paths.to_env_vars() {
            std::env::set_var(k, v);
        }

        let mstore = Store::open_in_memory().unwrap();
        let mut env = std::collections::HashMap::new();
        let (account_id, dir) = compute_and_ensure_account_dir(&mstore, "", "claude", &mut env);
        assert!(!account_id.is_empty(), "must mint a fresh id when none supplied");
        let dir = dir.expect("oauth-class provider must yield a dir");
        let expected = paths.identity_dir(&account_id).unwrap().join("claude");
        assert_eq!(std::path::Path::new(&dir), expected);
        assert!(expected.is_dir());
        assert_eq!(env.get("CLAUDE_CONFIG_DIR").map(String::as_str), Some(dir.as_str()));

        std::env::remove_var("AGENTMUX_HOME_OVERRIDE");
        for (k, _) in paths.to_env_vars() {
            std::env::remove_var(k);
        }
    }

    #[test]
    fn compute_account_dir_reuses_existing_id() {
        let _lock = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let tmp = tempfile::TempDir::new().unwrap();
        std::env::set_var("AGENTMUX_HOME_OVERRIDE", tmp.path());
        let paths = agentmux_common::DataPaths::resolve(
            "0.0.0-test",
            &agentmux_common::RuntimeMode::Installed,
        )
        .unwrap();
        paths.ensure_dirs().unwrap();
        for (k, v) in paths.to_env_vars() {
            std::env::set_var(k, v);
        }

        let mstore = Store::open_in_memory().unwrap();
        let mut env = std::collections::HashMap::new();
        let (account_id, _) = compute_and_ensure_account_dir(&mstore, "acc-reconnect", "claude", &mut env);
        assert_eq!(account_id, "acc-reconnect", "reconnect must reuse the supplied id, not mint a new one");

        std::env::remove_var("AGENTMUX_HOME_OVERRIDE");
        for (k, _) in paths.to_env_vars() {
            std::env::remove_var(k);
        }
    }

    /// Isolated data folders for a test: the env the folders are read from, undone at the end.
    fn isolated(run: impl FnOnce(&agentmux_common::DataPaths)) {
        let _lock = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let tmp = tempfile::TempDir::new().unwrap();
        std::env::set_var("AGENTMUX_HOME_OVERRIDE", tmp.path());
        let paths = agentmux_common::DataPaths::resolve("0.0.0-test", &agentmux_common::RuntimeMode::Installed).unwrap();
        paths.ensure_dirs().unwrap();
        for (k, v) in paths.to_env_vars() {
            std::env::set_var(k, v);
        }
        run(&paths);
        std::env::remove_var("AGENTMUX_HOME_OVERRIDE");
        for (k, _) in paths.to_env_vars() {
            std::env::remove_var(k);
        }
    }

    /// A saved sign-in of an account called `id`, in the shared identities folder.
    fn saved_sign_in(paths: &agentmux_common::DataPaths, id: &str) -> std::path::PathBuf {
        let file = paths.identity_dir(id).unwrap().join("claude").join(".credentials.json");
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, b"saved").unwrap();
        file
    }

    /// srv that runs without the shared store (another version holds it, or it can't be opened) has a store of its own with
    /// none of the accounts added since they moved to the shared one. A new sign-in must not read every real account's
    /// folder as an orphan and delete it.
    #[test]
    fn a_new_sign_in_never_sweeps_the_accounts_folders_with_a_store_that_is_not_the_shared_one() {
        isolated(|paths| {
            let (one, two) = (saved_sign_in(paths, "real-1"), saved_sign_in(paths, "real-2"));
            let own = Store::open_in_memory().unwrap();
            assert!(!own.holds_shared_accounts());
            let mut env = std::collections::HashMap::new();
            // Age zero: both folders count as old enough, as a real one's would after half an hour.
            let (account_id, dir) = compute_account_dir_swept_at(&own, "", "claude", &mut env, 0);
            assert!(!account_id.is_empty() && dir.is_some(), "the new sign-in still gets its folder");
            assert!(one.is_file() && two.is_file(), "the saved sign-ins of the accounts the store does not list are untouched");
        });
    }

    /// With the shared store the sweep still runs: a folder no account of that store owns is an orphan.
    #[test]
    fn a_new_sign_in_still_sweeps_an_orphaned_folder_with_the_shared_store() {
        isolated(|paths| {
            let orphan = saved_sign_in(paths, "abandoned");
            // The sweep acts only on the shared store beside the identities folder.
            let shared = Store::open_shared(&paths.identities_dir().parent().unwrap().join("store.db")).unwrap();
            assert!(shared.holds_shared_accounts());
            // Some other account: a sweep may remove nothing from a store that lists none.
            shared
                .identity_upsert(&crate::backend::storage::store::IdentityAccount {
                    id: "another-account".to_string(),
                    name: "another-account".to_string(),
                    provider: "claude".to_string(),
                    kind: "oauth".to_string(),
                    display_name: String::new(),
                    secret_ref: crate::backend::storage::store::SecretRef::OAuthConfigDir { dir: "elsewhere".to_string() },
                    context: serde_json::json!({}),
                    status: "valid".to_string(),
                    created_at: 0,
                    updated_at: 0,
                })
                .unwrap();
            let mut env = std::collections::HashMap::new();
            let (_, dir) = compute_account_dir_swept_at(&shared, "", "claude", &mut env, 0);
            assert!(dir.is_some());
            assert!(!orphan.exists(), "an abandoned sign-in's folder is swept");
        });
    }

    #[test]
    fn compute_account_dir_skipped_for_api_key_provider() {
        // Same provider_class gate as the bundle path — dir is None,
        // but the account id is still returned (unlike bundle mode,
        // there's no "skip entirely" case here — the account always
        // gets minted/reused, only the isolation dir is conditional).
        let mstore = Store::open_in_memory().unwrap();
        let mut env = std::collections::HashMap::new();
        let (account_id, dir) = compute_and_ensure_account_dir(&mstore, "", "pi", &mut env);
        assert!(!account_id.is_empty());
        assert!(dir.is_none(), "api-key provider class must skip the OAuth dir path");
        assert!(env.is_empty());
    }
}
