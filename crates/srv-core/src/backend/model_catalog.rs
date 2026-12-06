// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Model catalog — authoritative Claude model list from the Anthropic Models
//! API (`GET /v1/models`), fetched with the agent's OAuth Bearer token.
//!
//! Why this exists: the agent-pane model dropdown was a hand-curated list whose
//! version labels ("Sonnet 4.6", …) drift every time Anthropic ships a model.
//! The CLI has no list-models surface, and prompting a model for the list is
//! hallucination-prone — so we read the authoritative catalog from
//! `GET /v1/models`. Verified 2026-07-02: a Claude **Max subscription** OAuth
//! token returns HTTP 200 (no API key, no `oauth-2025-04-20` beta header) with
//! the current models incl. `claude-sonnet-5` | "Claude Sonnet 5".
//!
//! This is a **metadata read only** — never call `/v1/messages` with this token
//! (that would cross the subscription-vs-API billing line). Access is treated as
//! best-effort: any failure (missing token on macOS Keychain, 401/expiry,
//! network) returns `None`, and the caller falls back to the bundled curated
//! catalog. See `docs/specs/SPEC_MODEL_CATALOG_REFRESH_2026_07_02.md`.
//!
//! STATUS: fetch + parse layer (this file). Remaining wiring per the spec —
//! not yet implemented here:
//!   - cache the result per `(provider, cli_version)` under the data dir;
//!   - expose via a `providers.models` RPC (+ add `models` to Rust
//!     `ProviderConfig`, `backend/providers.rs`);
//!   - trigger a refresh on CLI install/upgrade (`install_handlers.rs` /
//!     `cli_handlers.rs`), plus an optional lazy ">30d & token valid" refetch
//!     modeled on `backend/cron/mod.rs` / `memory_heartbeat.rs`;
//!   - frontend: overlay `providers/index.ts` `models` with the cached catalog
//!     and converge the strip / `/model` dropdowns to read it.

use std::path::Path;

use crate::identity::key_validator::client;
use crate::identity::secret_store;

/// Fixed, sentinel account id for the user-supplied long-lived
/// `CLAUDE_CODE_OAUTH_TOKEN` (from `claude setup-token`), persisted via
/// `identity::secret_store::put`/`get`. Those wrap it in `account_key()`
/// (`"acct:{account_id}"`), so the actual keychain entry is
/// `"acct:system:claude-code-oauth-token"` — this constant only needs to be
/// distinct as an *account id* from the per-identity account ids used
/// elsewhere (see `identity::resolver`, `identity::oauth_client`), which are
/// account UUIDs and would never collide with this sentinel string. This is a
/// single, system-wide fallback token, not tied to any AgentMux identity.
const CLAUDE_OAUTH_TOKEN_ACCOUNT: &str = "system:claude-code-oauth-token";

/// One entry in the model dropdown. `id` is the concrete `--model` value the
/// CLI accepts (e.g. `claude-sonnet-5`); `display_name` is the label to show
/// (e.g. "Claude Sonnet 5"), taken verbatim from the API.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct CatalogModel {
    pub id: String,
    pub display_name: String,
    /// The reasoning efforts this model takes, in the CLI's order (Codex:
    /// `low` … `ultra`, different per model). Empty when the source doesn't
    /// say (Claude's catalog), and the frontend keeps its own levels.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[ts(optional, as = "Option<Vec<String>>")]
    pub efforts: Vec<String>,
    /// The effort the CLI uses when none is passed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub default_effort: Option<String>,
}

/// Read the Claude OAuth access token from an isolated auth dir's
/// `.credentials.json` (`claudeAiOauth.accessToken`). Returns `None` when the
/// file/token is absent — notably on **macOS**, where the CLI stores creds in
/// the Keychain rather than this file (see the `COMMAND_CHECK_CLI_AUTH`
/// handler in `cli_handlers.rs`); [`resolve_access_token`] then tries its
/// other sources before falling back to the bundled catalog. Windows/Linux
/// keep the token here.
pub fn read_oauth_access_token(config_dir: &Path) -> Option<String> {
    let creds_path = config_dir.join(".credentials.json");
    let content = std::fs::read_to_string(&creds_path).ok()?;
    let json: serde_json::Value = serde_json::from_str(&content).ok()?;
    let token = json
        .get("claudeAiOauth")
        .and_then(|o| o.get("accessToken"))
        .and_then(|v| v.as_str())?;
    if token.is_empty() {
        None
    } else {
        Some(token.to_string())
    }
}

/// The folders holding a Claude login, the most recently written first: the shared one and each account's own
/// (`<identities>/<account>/<auth_dir_name>`). An agent bound to an account runs on that account's login, so with every
/// agent bound the shared folder may hold none; the catalog is the same whichever account asks, and the login the CLI
/// used last is the one most likely to be unexpired.
pub fn claude_login_dirs(shared: &Path, identities: &Path, auth_dir_name: &str) -> Vec<std::path::PathBuf> {
    let own = std::fs::read_dir(identities)
        .map(|rd| rd.filter_map(|e| e.ok()).map(|e| e.path().join(auth_dir_name)).collect::<Vec<_>>())
        .unwrap_or_default();
    let mut found: Vec<(std::time::SystemTime, std::path::PathBuf)> = std::iter::once(shared.to_path_buf())
        .chain(own)
        .filter_map(|dir| {
            let written = std::fs::metadata(dir.join(".credentials.json")).and_then(|m| m.modified()).ok()?;
            Some((written, dir))
        })
        .collect();
    found.sort_by(|a, b| b.0.cmp(&a.0));
    found.into_iter().map(|(_, dir)| dir).collect()
}

/// Resolve the Claude OAuth access token to use for the model-catalog fetch,
/// trying multiple sources in order before giving up (→ caller falls back to
/// the bundled curated catalog, unchanged from before this existed). Order:
///
///   1. [`read_oauth_access_token`] — the `.credentials.json` file written by
///      the Claude Code CLI. Covers Linux/Windows with zero behavior change.
///   2. The `CLAUDE_CODE_OAUTH_TOKEN` env var — the long-lived token a user
///      gets by running `claude setup-token` themselves in a real terminal
///      (Anthropic's documented recipe for headless/CI use of Claude Code)
///      and exporting before launching AgentMux. This is how macOS — where
///      Claude Code keeps its token in the Keychain, not a plain file — gets
///      a token at all. When found, it is persisted into AgentMux's own
///      OS-keychain-backed secret store (`identity::secret_store`) under
///      [`CLAUDE_OAUTH_TOKEN_ACCOUNT`] so a later run still has it even
///      without the env var set (e.g. the app relaunched from the Dock
///      rather than from the terminal that had it exported).
///   3. AgentMux's own secret store — a token persisted by a previous run of
///      step 2.
///
/// Callers should use this instead of calling [`read_oauth_access_token`]
/// directly. Never logs the token.
///
/// `allow_keychain_fallback` gates the two operations in steps 2/3 that
/// actually touch the OS keychain (via `identity::secret_store`, which
/// wraps blocking `keyring` syscalls): *persisting* a freshly-read env-var
/// token, and reading back a *previously-persisted* one. Either can trigger
/// an interactive macOS "App wants to use your confidential information"
/// password prompt whenever a stored entry exists under a code signature
/// the OS doesn't already trust (e.g. a rebuilt local dev binary). That's
/// fine for a flow the user explicitly triggered, but this function's only
/// caller today (`providers.models`) is a silent, fire-and-forget background
/// refresh fired on every app launch (`frontend/app-init.ts`) — a keychain
/// prompt appearing unprompted at startup, for a purely cosmetic
/// model-label refresh, is not acceptable.
///
/// Reading the `CLAUDE_CODE_OAUTH_TOKEN` env var itself is a plain
/// process-env read with no keychain interaction, so it's always
/// attempted regardless of this flag (Codex P2, PR #2654) — only the
/// persist-on-find and read-the-stored-copy operations are skipped when
/// `false`. Pass `false` from any automatic/background caller; pass `true`
/// only from a path the user explicitly initiated.
pub async fn resolve_access_token(config_dir: &Path, allow_keychain_fallback: bool) -> Option<String> {
    if let Some(token) = read_oauth_access_token(config_dir) {
        return Some(token);
    }
    tokio::task::spawn_blocking(move || {
        resolve_fallback_access_token(
            || std::env::var("CLAUDE_CODE_OAUTH_TOKEN").ok(),
            |token| {
                if !allow_keychain_fallback {
                    return;
                }
                if let Err(e) = secret_store::put(CLAUDE_OAUTH_TOKEN_ACCOUNT, token) {
                    tracing::warn!("model catalog: failed to persist CLAUDE_CODE_OAUTH_TOKEN: {e}");
                }
            },
            || {
                if !allow_keychain_fallback {
                    return None;
                }
                secret_store::get(CLAUDE_OAUTH_TOKEN_ACCOUNT)
                    .ok()
                    .map(|z| z.to_string())
            },
        )
    })
    .await
    .unwrap_or(None)
}

/// Pure resolution-order logic backing steps 2/3 of [`resolve_access_token`],
/// factored out so it is unit-testable without touching a real OS keychain
/// (`identity::secret_store` wraps the `keyring` crate directly with no
/// mockable seam, so tests inject plain closures here instead).
fn resolve_fallback_access_token(
    env_var: impl FnOnce() -> Option<String>,
    persist: impl FnOnce(&str),
    stored: impl FnOnce() -> Option<String>,
) -> Option<String> {
    if let Some(token) = env_var().filter(|t| !t.is_empty()) {
        persist(&token);
        return Some(token);
    }
    stored().filter(|t| !t.is_empty())
}

/// Map a `GET /v1/models` response body (`{ "data": [ { id, display_name }, … ] }`)
/// to our catalog. `display_name` falls back to `id` when absent. Extracted from
/// the network call so it is unit-testable without an outbound request.
fn parse_models(body: &serde_json::Value) -> Vec<CatalogModel> {
    body.get("data")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|m| {
                    let id = m.get("id")?.as_str()?.to_string();
                    let display_name = m
                        .get("display_name")
                        .and_then(|v| v.as_str())
                        .unwrap_or(id.as_str())
                        .to_string();
                    Some(CatalogModel { id, display_name, ..Default::default() })
                })
                .collect()
        })
        .unwrap_or_default()
}

/// Fetch the authoritative model catalog (one page of up to 1000: the default page is 20). Returns `None` (→ caller uses the
/// bundled fallback) on network error, non-2xx (incl. 401 token expiry), or an
/// empty/garbled body. Never logs the token.
pub async fn fetch_model_catalog(access_token: &str) -> Option<Vec<CatalogModel>> {
    let resp = match client()
        .get("https://api.anthropic.com/v1/models?limit=1000")
        .header("Authorization", format!("Bearer {access_token}"))
        .header("anthropic-version", "2023-06-01")
        .send()
        .await
    {
        Ok(r) => r,
        Err(e) => {
            tracing::warn!("model catalog: network error: {e}");
            return None;
        }
    };
    if !resp.status().is_success() {
        // 401 here means the OAuth token expired — keep last-good cache and
        // refetch on the next auth/install event (spec §3 caveats).
        tracing::warn!("model catalog: HTTP {} from /v1/models", resp.status());
        return None;
    }
    let body: serde_json::Value = match resp.json().await {
        Ok(b) => b,
        Err(e) => {
            tracing::warn!("model catalog: bad JSON: {e}");
            return None;
        }
    };
    let models = parse_models(&body);
    if models.is_empty() {
        None
    } else {
        Some(models)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn resolve_access_token_never_touches_keychain_when_fallback_disallowed() {
        // The fix for the app-launch keychain-prompt regression: when
        // `allow_keychain_fallback` is false, no `.credentials.json` exists
        // (the macOS case), and the env var isn't set either, this must
        // return None without ever entering the keychain-touching persist/
        // read-back branch — not just "return the same result," but
        // structurally skip it, since even a *read* of a stale keychain
        // entry can trigger an OS prompt. This test can't observe "no
        // syscall happened" directly, but a real keychain entry under
        // CLAUDE_OAUTH_TOKEN_ACCOUNT existing on the machine this test runs
        // on would make the old (pre-fix) code path return Some(..) — so
        // None here is a meaningful assertion, not a vacuous one, whenever
        // such an entry happens to be present.
        let _lock = crate::test_support::ISOLATED_AUTH_ENV_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let had_env = std::env::var("CLAUDE_CODE_OAUTH_TOKEN").ok();
        std::env::remove_var("CLAUDE_CODE_OAUTH_TOKEN");

        let tmp = tempfile::tempdir().unwrap();
        let got = resolve_access_token(tmp.path(), false).await;

        if let Some(v) = had_env {
            std::env::set_var("CLAUDE_CODE_OAUTH_TOKEN", v);
        }
        assert_eq!(got, None);
    }

    #[tokio::test]
    async fn resolve_access_token_still_honors_env_var_when_fallback_disallowed() {
        // Codex P2, PR #2654: reading CLAUDE_CODE_OAUTH_TOKEN is a plain
        // process-env read with no keychain interaction, so it must still
        // resolve even with `allow_keychain_fallback: false` — only
        // persisting it (or reading a previously-persisted copy) is
        // keychain-touching and gated. Before this fix, disallowing
        // keychain fallback also silently dropped this env var, making the
        // only real caller (providers.models) always return an empty
        // catalog for exactly the users this env var exists for.
        let _lock = crate::test_support::ISOLATED_AUTH_ENV_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let had_env = std::env::var("CLAUDE_CODE_OAUTH_TOKEN").ok();
        std::env::set_var("CLAUDE_CODE_OAUTH_TOKEN", "sk-ant-oat-test-token");

        let tmp = tempfile::tempdir().unwrap();
        let got = resolve_access_token(tmp.path(), false).await;

        match had_env {
            Some(v) => std::env::set_var("CLAUDE_CODE_OAUTH_TOKEN", v),
            None => std::env::remove_var("CLAUDE_CODE_OAUTH_TOKEN"),
        }
        assert_eq!(got.as_deref(), Some("sk-ant-oat-test-token"));
    }

    #[test]
    fn logins_are_found_in_the_shared_folder_and_each_accounts_own_newest_first() {
        let root = tempfile::tempdir().unwrap();
        let (shared, ids) = (root.path().join("providers/claude"), root.path().join("identities"));
        let write = |dir: &Path, age_s: u64| {
            std::fs::create_dir_all(dir).unwrap();
            let f = std::fs::File::create(dir.join(".credentials.json")).unwrap();
            f.set_modified(std::time::SystemTime::now() - std::time::Duration::from_secs(age_s)).unwrap();
        };
        write(&ids.join("acct-old/claude"), 3000);
        write(&ids.join("acct-new/claude"), 10);
        std::fs::create_dir_all(ids.join("acct-codex-only/codex")).unwrap();
        assert_eq!(claude_login_dirs(&shared, &ids, "claude"), [ids.join("acct-new/claude"), ids.join("acct-old/claude")], "none in the shared folder, a codex-only account has no login");
        write(&shared, 100);
        assert_eq!(claude_login_dirs(&shared, &ids, "claude"), [ids.join("acct-new/claude"), shared.clone(), ids.join("acct-old/claude")]);
        assert!(claude_login_dirs(&root.path().join("none"), &root.path().join("nothing"), "claude").is_empty());
    }

    #[test]
    fn parses_models_and_falls_back_display_name_to_id() {
        let body = serde_json::json!({
            "data": [
                { "id": "claude-sonnet-5", "display_name": "Claude Sonnet 5" },
                { "id": "claude-opus-4-8" } // no display_name → falls back to id
            ]
        });
        let got = parse_models(&body);
        assert_eq!(got.len(), 2);
        assert_eq!(got[0], CatalogModel { id: "claude-sonnet-5".into(), display_name: "Claude Sonnet 5".into(), ..Default::default() });
        assert_eq!(got[1].display_name, "claude-opus-4-8");
    }

    #[test]
    fn empty_when_data_missing_or_wrong_shape() {
        assert!(parse_models(&serde_json::json!({})).is_empty());
        assert!(parse_models(&serde_json::json!({ "data": "nope" })).is_empty());
    }

    #[test]
    fn skips_entries_without_id() {
        let body = serde_json::json!({ "data": [ { "display_name": "no id here" }, { "id": "claude-haiku-4-5" } ] });
        let got = parse_models(&body);
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].id, "claude-haiku-4-5");
    }

    #[test]
    fn fallback_prefers_env_var_and_persists_it() {
        let mut persisted = None;
        let got = resolve_fallback_access_token(
            || Some("sk-ant-oat-from-env".to_string()),
            |token| persisted = Some(token.to_string()),
            || Some("sk-ant-oat-from-store".to_string()),
        );
        assert_eq!(got.as_deref(), Some("sk-ant-oat-from-env"));
        assert_eq!(persisted.as_deref(), Some("sk-ant-oat-from-env"));
    }

    #[test]
    fn fallback_uses_secret_store_when_env_var_absent() {
        let mut persist_calls = 0;
        let got = resolve_fallback_access_token(
            || None,
            |_| persist_calls += 1,
            || Some("sk-ant-oat-from-store".to_string()),
        );
        assert_eq!(got.as_deref(), Some("sk-ant-oat-from-store"));
        assert_eq!(persist_calls, 0);
    }

    #[test]
    fn fallback_treats_empty_env_var_as_absent() {
        let got = resolve_fallback_access_token(
            || Some(String::new()),
            |_| panic!("must not persist an empty token"),
            || Some("sk-ant-oat-from-store".to_string()),
        );
        assert_eq!(got.as_deref(), Some("sk-ant-oat-from-store"));
    }

    #[test]
    fn fallback_none_when_no_source_has_a_token() {
        let got = resolve_fallback_access_token(|| None, |_| panic!("must not persist"), || None);
        assert!(got.is_none());
    }
}
