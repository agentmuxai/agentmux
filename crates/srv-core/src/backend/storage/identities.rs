// Copyright 2025-2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Identity subsystem — accounts and the direct junction that ties
//! them to agents.
//!
//! Layered model:
//! - **`IdentityAccount`** (`db_accounts`): a single credential
//!   pointer (provider + kind + secret_ref).
//! - **`AgentIdentityLink`** (`db_agent_identity_links`): the sole
//!   credential-resolution path — binds an agent (definition) to an
//!   account directly, per provider.
//!
//! The Identity *bundle* layer (`Identity`/`IdentityBinding`,
//! `db_identity_bundles`/`db_identity_bindings`) was retired in Phase 4c
//! of `SPEC_PRESET_TO_BUNDLE_REFACTOR_2026_07_02.md` — direct links had
//! already fully superseded it as the credential-resolution path (see
//! `identity/resolver/inject.rs::resolve_bindings_for_instance`).
//!
//! Extracted from `store.rs` in Phase R.2 of the storage
//! modularization plan
//! (`docs/specs/SPEC_STORE_MODULARIZATION_2026_05_27.md`). The
//! method surface is unchanged — `Store::identity_*` and
//! `agent_identity_*` still live on `Store` via this `impl` block;
//! existing imports of the structs from `storage::store::*` keep
//! working thanks to re-exports.

use rusqlite::params;
use serde::{Deserialize, Serialize};

use super::error::StoreError;
use super::store::Store;

/// The account's mark (in `context`): never move an agent onto it by itself.
/// `server::account_episodes::failover` re-exports it.
pub const NEVER_FAILOVER: &str = "never_failover";

/// The context key of an address somebody typed for an account whose sign-in reports none: `{address, by}`, `by` the
/// agent that added it (null: the person). Nothing checked it, so it is kept apart from a reported `email`, which
/// drops it. Written only by `identity_set_typed_address`: a save neither adds nor changes it.
pub const TYPED_ADDRESS: &str = "typed_email";

/// What may be kept as a typed address: something with one `@` in it, no spaces, at most an address's length.
/// `Ok(None)` for an empty field. The error never repeats what was typed.
pub fn typed_address(raw: &str) -> Result<Option<String>, &'static str> {
    let text = raw.trim();
    if text.is_empty() {
        return Ok(None);
    }
    let two_parts = text.split_once('@').is_some_and(|(name, domain)| !name.is_empty() && !domain.is_empty() && !domain.contains('@'));
    if !two_parts || text.len() > 254 || text.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err("not an email address");
    }
    Ok(Some(text.to_string()))
}

/// The address an account is shown by: the one its provider reports, else the typed one. For showing and naming
/// only: what decides whose account it is (merging, matching a sign-in) reads the reported `email` alone.
pub fn shown_address(a: &IdentityAccount) -> Option<&str> {
    let reported = a.context.get("email").and_then(|e| e.as_str()).map(str::trim).filter(|e| e.contains('@'));
    reported.or_else(|| a.context.get(TYPED_ADDRESS)?.get("address")?.as_str().filter(|e| !e.is_empty()))
}

/// An API key: called by the name the person gave it, everywhere, and never by an address. (A GitHub token is its
/// own thing, shown as the GitHub account.)
pub fn is_api_key(a: &IdentityAccount) -> bool {
    a.kind == "api_key" && a.provider != "github"
}

/// Only a browser sign-in takes a typed address: it is somebody's, and its provider may not say whose.
pub fn takes_typed_address(a: &IdentityAccount) -> bool {
    a.kind == "oauth"
}

/// The name given to a key: its display name, else its name. Empty only for a key saved before names were required.
fn given_name(a: &IdentityAccount) -> &str {
    [a.display_name.trim(), a.name.trim()].into_iter().find(|n| !n.is_empty()).unwrap_or("")
}

/// What a key is called. One with no name is called by its provider and the masked end of the key.
pub fn key_name(a: &IdentityAccount) -> String {
    if !given_name(a).is_empty() {
        return given_name(a).to_string();
    }
    let provider = match a.provider.as_str() {
        "anthropic" => "Anthropic",
        "openai" => "OpenAI",
        "google" => "Google",
        other => other,
    };
    let tail = a.context.get("masked_tail").and_then(|t| t.as_str()).unwrap_or("");
    format!("{provider} {tail}").trim().to_string()
}

/// Why an API key cannot be saved under its name, if it cannot: it has none, or another key of its provider has it
/// (ignoring case). `stored` is every account. A key that already shares its name can still be saved under it.
pub fn key_name_refusal(account: &IdentityAccount, stored: &[IdentityAccount]) -> Option<&'static str> {
    if !is_api_key(account) {
        return None;
    }
    let name = given_name(account).to_lowercase();
    if name.is_empty() {
        return Some("Give this key a name");
    }
    let unchanged = stored.iter().any(|o| o.id == account.id && given_name(o).to_lowercase() == name);
    let taken = stored
        .iter()
        .any(|o| o.id != account.id && is_api_key(o) && o.provider.eq_ignore_ascii_case(&account.provider) && given_name(o).to_lowercase() == name);
    (taken && !unchanged).then_some("Another key of this provider has that name")
}

/// Whether two stored `secret_ref`s are the same sign-in: the same place for the key or the login folder.
fn same_sign_in(a: &str, b: &str) -> bool {
    let place = |text: &str| {
        let mut value = serde_json::from_str::<serde_json::Value>(text).ok()?;
        value.as_object_mut()?.remove("link_id");
        Some(value)
    };
    place(a) == place(b)
}

/// Provider-specific credential reference. Stored as JSON in
/// `db_accounts.secret_ref`. `backend` is the discriminator.
/// The actual secret value is NEVER stored in the DB — only how to
/// look it up at launch time (env var, secrets-manager path, etc.).
/// `PlaintextDev` exists for local dev convenience and must never be
/// the default path in production builds.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
#[serde(tag = "backend", rename_all = "snake_case")]
pub enum SecretRef {
    Env {
        env_var: String,
    },
    SecretsManager {
        sm_path: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[ts(optional)]
        sm_json_path: Option<String>,
    },
    PlaintextDev {
        plaintext_dev: String,
    },
    /// **OAuth credentials stored as a filesystem pointer.** The CLI
    /// (Claude Code, codex, openclaw, …) reads its OAuth tokens from
    /// this directory at spawn time — agentmux only holds the path,
    /// never the tokens themselves. Token refresh is the CLI's job;
    /// the path stays stable across refreshes. Used by oauth-class
    /// providers; the resolver (PR B) dispatches to a config-dir
    /// env-var injection mode rather than the api-key env-var path.
    /// See `docs/specs/archive/SPEC_OAUTH_IDENTITY_BUNDLES_2026_05_22.md`.
    ///
    /// Explicit `rename` — the enum-wide `rename_all = "snake_case"` splits
    /// at every capital letter, including inside "OAuth" itself, producing
    /// `o_auth_config_dir` (verified: that's what a live deserialization
    /// failure actually expected). Every real account on disk was written
    /// with `oauth_config_dir` (no extra underscore — how "OAuth" is
    /// conventionally spelled), so the derived name silently stopped
    /// matching stored data — this makes the wire format explicit instead
    /// of relying on the derive macro to guess right for an acronym.
    ///
    /// The `alias` keeps accepting the derive-produced `o_auth_config_dir`
    /// tag too: any account persisted by a backend running between this
    /// variant's introduction and this fix would have round-tripped
    /// self-consistently under that buggy tag, and `identity_list()` aborts
    /// entirely on the first unparseable row — so dropping read support for
    /// it would just move the "My Agents empty" incident to a different set
    /// of accounts. Serialization always writes the canonical
    /// `oauth_config_dir`; only deserialization accepts both.
    /// ts-rs does NOT pick up the `serde(rename)` above — it emits the
    /// derive-default `o_auth_config_dir`, i.e. exactly the legacy tag this
    /// rename exists to stop writing. Without the `ts(rename)` below, the
    /// generated binding would tell the frontend to discriminate on a tag the
    /// server never serializes, silently reintroducing the "My Agents empty"
    /// incident described above. No CI gate catches this: tsc passes (the
    /// union simply never matches at runtime) and check-rpc-bindings passes
    /// (the type exists and is current).
    #[serde(rename = "oauth_config_dir", alias = "o_auth_config_dir")]
    OAuthConfigDir {
        /// Absolute path to the per-bundle, per-provider config
        /// directory — e.g. `~/.agentmux/shared/identities/<id>/claude/`,
        /// or the legacy `~/.claude/` for the Default migration bundle
        /// (PR E).
        dir: String,
    },
    /// **API key / token stored in the OS-native secret store** (macOS
    /// Keychain / Windows Credential Manager / Linux Secret Service),
    /// addressed by `(service, account)`. The plaintext is NEVER held in
    /// the DB — only this pointer. Written by the account key flow
    /// after a successful live validation; resolved to the real value at
    /// agent spawn time via `crate::identity::secret_store`. See
    /// docs/specs/archive/SPEC_TRUST_CENTER_2026_06_15.md §7/§12.2.
    Keychain {
        /// Keychain service string — always `"agentmux"`.
        service: String,
        /// Keychain account string — `"acct:<account_id>"`.
        account: String,
    },
    /// **API key kept as an `api-key` entry of the Vault**, addressed by the entry's id. Written when a key is added in
    /// Connectors > Accounts; the key is sealed in the entry and never held in the DB. Resolved with the Vault store
    /// (`vault::account_key`); an account made before this holds `Keychain` and still reads from there.
    Vault {
        /// The Vault entry's id.
        entry: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[ts(optional)]
        link_id: Option<String>,
    },
}

/// An identity account (reusable credential, linked to agents via the
/// `db_agent_identity_links` junction). Replaces the browser
/// localStorage identity store.
#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct IdentityAccount {
    pub id: String,
    pub name: String,
    pub provider: String, // "github" | "aws" | "anthropic" | "custom"
    pub kind: String,     // "pat" | "role" | "api_key" | "env_ref"
    #[serde(default)]
    pub display_name: String,
    pub secret_ref: SecretRef,
    /// Free-form JSON context (username, scopes, role ARN, etc.). Stored
    /// verbatim; frontend types it by `provider`.
    /// ts-rs has no `TS` impl for `serde_json::Value`, so this needs an
    /// explicit type. `Record<string, unknown>` rather than bare `unknown`:
    /// `default_context_json` is `{}` and every writer stores an object, so
    /// the hand-written declaration's narrower type was accurate and emitting
    /// `unknown` would lose real information (the same mistake a bare
    /// `string` would be for a closed-set field).
    #[serde(default = "default_context_json")]
    #[ts(type = "Record<string, unknown>")]
    pub context: serde_json::Value,
    #[serde(default = "default_identity_status")]
    pub status: String, // "unknown" | "ok" | "expired" | "invalid"
    // `#[serde(default)]` — the `upsertidentityaccount` handler (agent_handlers/
    // identity.rs) server-stamps both fields with `now` when they're `0`, but
    // that logic runs AFTER `serde_json::from_value` succeeds. Every real
    // frontend caller (persistSeededAccount, register-seeded-account.ts) omits
    // both fields entirely, expecting the server to fill them in — without
    // `default` here, deserialization rejects the payload before the handler's
    // own timestamp logic ever runs, so every login's account-persist call
    // failed 100% of the time with no visible
    // error (report: REPORT_LOGIN_PERSIST_FAILURE_AND_STUCK_WORKING_2026_07_27.md).
    #[serde(default)]
    #[ts(type = "number")]
    pub created_at: i64,
    #[serde(default)]
    #[ts(type = "number")]
    pub updated_at: i64,
}

fn default_context_json() -> serde_json::Value {
    serde_json::json!({})
}

fn default_identity_status() -> String {
    "unknown".to_string()
}

/// Junction row: which identity an agent uses for a given provider.
#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct AgentIdentityLink {
    pub agent_id: String,
    pub account_id: String,
    pub provider: String,
}

/// What [`Store::identity_delete`] removed — the account row plus the
/// cascaded `db_agent_identity_links` junction rows. Consumed by the
/// `deleteidentityaccount` handler for `identity.delete:` logging and
/// the layer-2/4 affected-agent disclosure
/// (`SPEC_ACCOUNT_DELETE_DEAUTH_LAYERS_2_4_2026_07_14.md` §3/§4).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IdentityDeleteOutcome {
    /// True iff the `db_accounts` row existed and was deleted.
    pub deleted: bool,
    /// Number of `db_agent_identity_links` rows removed in the same
    /// transaction.
    pub links_cascaded: usize,
    /// The `agent_id`s whose links were cascaded — captured by SELECT
    /// inside the same transaction, BEFORE the delete, so the set is
    /// exact even though the rows are gone by the time this returns.
    /// Any of these agents that has a live process still holds working
    /// tokens until restarted; the handler publishes a per-agent
    /// revocation event so the UI can disclose that (spec §3).
    pub affected_agents: Vec<String>,
}

impl Store {
    // ---- Identity account CRUD ----

    /// List identity accounts. If `provider` is `Some`, filter to that
    /// provider; otherwise return every account, ordered by most recent
    /// update first (so the identity panel shows live accounts on top).
    ///
    /// A row whose `secret_ref`/`context` JSON fails to parse is skipped
    /// (logged with its account id) rather than aborting the whole query —
    /// one corrupted row must never hide every other account. This is the
    /// isolation the `oauth_config_dir` tag-alias comment above already
    /// flagged as missing ("`identity_list()` aborts entirely on the first
    /// unparseable row") after that incident; this closes it at the source
    /// instead of only patching the one wire-format mismatch that triggered
    /// it. See `ANALYSIS_ARMORY_STASH_CREDENTIAL_VISIBILITY_GAP_2026_08_04 (never committed to this repo)`.
    pub fn identity_list(
        &self,
        provider: Option<&str>,
    ) -> Result<Vec<IdentityAccount>, StoreError> {
        let conn = self.conn.lock().unwrap();
        let mut rows_vec = Vec::new();
        let map_row = |row: &rusqlite::Row| -> rusqlite::Result<IdentityAccount> {
            let id: String = row.get(0)?;
            let secret_ref_json: String = row.get(5)?;
            let context_json: String = row.get(6)?;
            let secret_ref = match serde_json::from_str(&secret_ref_json) {
                Ok(s) => s,
                Err(e) => {
                    tracing::warn!(
                        target: "identity",
                        account_id = %id,
                        error = %e,
                        "identity_list: skipping account with malformed secret_ref JSON",
                    );
                    return Err(rusqlite::Error::FromSqlConversionFailure(
                        5,
                        rusqlite::types::Type::Text,
                        Box::new(e),
                    ));
                }
            };
            Ok(IdentityAccount {
                id,
                name: row.get(1)?,
                provider: row.get(2)?,
                kind: row.get(3)?,
                display_name: row.get(4)?,
                secret_ref,
                context: serde_json::from_str(&context_json)
                    .unwrap_or_else(|_| serde_json::json!({})),
                status: row.get(7)?,
                created_at: row.get(8)?,
                updated_at: row.get(9)?,
            })
        };
        match provider {
            Some(p) => {
                let mut stmt = conn.prepare(
                    "SELECT id, name, provider, kind, display_name, secret_ref, context,
                            status, created_at, updated_at
                     FROM db_accounts
                     WHERE provider = ?1
                     ORDER BY updated_at DESC",
                )?;
                let iter = stmt.query_map(params![p], map_row)?;
                for r in iter {
                    if let Ok(account) = r {
                        rows_vec.push(account);
                    }
                }
            }
            None => {
                let mut stmt = conn.prepare(
                    "SELECT id, name, provider, kind, display_name, secret_ref, context,
                            status, created_at, updated_at
                     FROM db_accounts
                     ORDER BY updated_at DESC",
                )?;
                let iter = stmt.query_map([], map_row)?;
                for r in iter {
                    if let Ok(account) = r {
                        rows_vec.push(account);
                    }
                }
            }
        }
        Ok(rows_vec)
    }

    pub fn identity_get(&self, id: &str) -> Result<Option<IdentityAccount>, StoreError> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT id, name, provider, kind, display_name, secret_ref, context,
                    status, created_at, updated_at
             FROM db_accounts WHERE id = ?1",
        )?;
        let result = stmt.query_row(params![id], |row| {
            let secret_ref_json: String = row.get(5)?;
            let context_json: String = row.get(6)?;
            Ok(IdentityAccount {
                id: row.get(0)?,
                name: row.get(1)?,
                provider: row.get(2)?,
                kind: row.get(3)?,
                display_name: row.get(4)?,
                secret_ref: serde_json::from_str(&secret_ref_json).map_err(|e| {
                    rusqlite::Error::FromSqlConversionFailure(
                        5,
                        rusqlite::types::Type::Text,
                        Box::new(e),
                    )
                })?,
                context: serde_json::from_str(&context_json)
                    .unwrap_or_else(|_| serde_json::json!({})),
                status: row.get(7)?,
                created_at: row.get(8)?,
                updated_at: row.get(9)?,
            })
        });
        match result {
            Ok(a) => Ok(Some(a)),
            Err(rusqlite::Error::QueryReturnedNoRows) => Ok(None),
            Err(e) => Err(e.into()),
        }
    }

    /// Upsert an identity account. If `account.id` is empty the caller
    /// must generate one first (we don't silently mint ids here — callers
    /// should know whether they're creating vs updating).
    /// Set one account's `context.email`, and nothing else: no other column,
    /// no `updated_at`, and no row created — an account deleted since it was
    /// read stays deleted, and a status or `secret_ref` written meanwhile
    /// stands (SPEC_ACCOUNT_EMAIL_IN_ARMORY_2026_09_23.md §4's backfill runs
    /// inside a list). Returns whether a row was updated.
    pub fn identity_set_context_email(&self, id: &str, email: &str) -> Result<bool, StoreError> {
        let conn = self.conn.lock().unwrap();
        let n = conn.execute(
            "UPDATE db_accounts
                SET context = json_set(
                        CASE WHEN json_valid(context) AND json_type(context) = 'object'
                             THEN context ELSE '{}' END,
                        '$.email', ?2)
              WHERE id = ?1",
            params![id, email],
        )?;
        // An address the provider reports wins over a typed one, which goes. A user name is not one.
        if email.contains('@') {
            conn.execute(
                "UPDATE db_accounts SET context = json_remove(context, '$.typed_email') WHERE id = ?1",
                params![id],
            )?;
        }
        Ok(n > 0)
    }

    /// `identity_set_typed_address` here, then in `mirror` as far as it goes (`identity_upsert_with_mirror`).
    pub fn identity_set_typed_address_with_mirror(&self, mirror: &Store, id: &str, address: Option<(&str, Option<&str>)>) -> Result<bool, StoreError> {
        let found = self.identity_set_typed_address(id, address)?;
        if let Err(e) = mirror.identity_set_typed_address(id, address) {
            tracing::warn!(target: "identity", account_id = %id, error = %e, "typed address: mirror write failed (non-fatal)");
        }
        Ok(found)
    }

    /// Set or take off the typed address of one account (`TYPED_ADDRESS`), and change nothing else. `address` is one
    /// `typed_address` accepted, with the agent that added it. Returns whether the account is there.
    pub fn identity_set_typed_address(&self, id: &str, address: Option<(&str, Option<&str>)>) -> Result<bool, StoreError> {
        let conn = self.conn.lock().unwrap();
        let object = "CASE WHEN json_valid(context) AND json_type(context) = 'object' THEN context ELSE '{}' END";
        let n = match address {
            Some((address, by)) => conn.execute(
                &format!("UPDATE db_accounts SET context = json_set({object}, '$.typed_email', json(?2)) WHERE id = ?1"),
                params![id, serde_json::json!({ "address": address, "by": by }).to_string()],
            )?,
            None => conn.execute(
                &format!("UPDATE db_accounts SET context = json_remove({object}, '$.typed_email') WHERE id = ?1"),
                params![id],
            )?,
        };
        Ok(n > 0)
    }

    /// Take the address off one account, and change nothing else: a new sign-in may be someone else, and a
    /// save keeps a stored address (`identity_upsert`). Returns whether the account is there.
    pub fn identity_forget_address(&self, id: &str) -> Result<bool, StoreError> {
        let conn = self.conn.lock().unwrap();
        let n = conn.execute(
            "UPDATE db_accounts SET context = json_remove(context, '$.email', '$.typed_email') WHERE id = ?1 AND json_valid(context)",
            params![id],
        )?;
        Ok(n > 0)
    }

    /// Mark one account "never fail over to this" (`context.never_failover`) or take the mark
    /// off, and change nothing else (the same narrow write as [`Self::identity_set_context_email`]).
    /// Returns whether a row was updated.
    pub fn identity_set_never_failover(&self, id: &str, never: bool) -> Result<bool, StoreError> {
        let conn = self.conn.lock().unwrap();
        let object = "CASE WHEN json_valid(context) AND json_type(context) = 'object' THEN context ELSE '{}' END";
        let sql = if never {
            format!("UPDATE db_accounts SET context = json_set({object}, '$.never_failover', json('true')) WHERE id = ?1")
        } else {
            format!("UPDATE db_accounts SET context = json_remove({object}, '$.never_failover') WHERE id = ?1")
        };
        Ok(conn.execute(&sql, params![id])? > 0)
    }

    /// When the person last signed in to this account (ms). Merging two logins of one account goes by it.
    pub fn identity_set_signed_in_at(&self, id: &str, at: i64) -> Result<bool, StoreError> {
        let conn = self.conn.lock().unwrap();
        let object = "CASE WHEN json_valid(context) AND json_type(context) = 'object' THEN context ELSE '{}' END";
        let sql = format!("UPDATE db_accounts SET context = json_set({object}, '$.signed_in_at', ?2) WHERE id = ?1");
        Ok(conn.execute(&sql, params![id, at])? > 0)
    }

    /// Set one account's `status`, and nothing else: no row is created, and
    /// a context or `secret_ref` written meanwhile stands. For an OAuth
    /// refresh that finds the grant gone (`needs_reauth`) or working again.
    /// Returns whether a row was updated.
    pub fn identity_set_status(&self, id: &str, status: &str) -> Result<bool, StoreError> {
        let conn = self.conn.lock().unwrap();
        let n = conn.execute("UPDATE db_accounts SET status = ?2 WHERE id = ?1", params![id, status])?;
        Ok(n > 0)
    }

    pub fn identity_upsert(&self, account: &IdentityAccount) -> Result<(), StoreError> {
        let conn = self.conn.lock().unwrap();
        let secret_ref_json = serde_json::to_string(&account.secret_ref)?;
        let mut context = account.context.clone();
        let stored: Option<(String, String)> = conn
            .query_row("SELECT context, secret_ref FROM db_accounts WHERE id = ?1", params![account.id], |r| Ok((r.get(0)?, r.get(1)?)))
            .ok();
        let stored = stored.and_then(|(c, r)| Some((serde_json::from_str::<serde_json::Value>(&c).ok()?, r)));
        if let Some(ctx) = context.as_object_mut() {
            ctx.remove(TYPED_ADDRESS);
        }
        if let Some((stored, stored_ref)) = stored {
            // The operator's "never fail over to this" mark and the account's address survive a save that
            // says nothing about them (registering an existing login, a rebuilt context). A new sign-in
            // drops the address first (`identity_forget_address`).
            if let Some(ctx) = context.as_object_mut() {
                for key in [NEVER_FAILOVER, "email", "signed_in_at"] {
                    if let Some(kept) = stored.get(key) {
                        ctx.entry(key).or_insert_with(|| kept.clone());
                    }
                }
                // A typed address stays while the sign-in is the same one and reports no address of its own.
                let reported = ctx.get("email").and_then(|e| e.as_str()).is_some_and(|e| e.contains('@'));
                if let Some(typed) = stored.get(TYPED_ADDRESS).filter(|_| !reported && same_sign_in(&stored_ref, &secret_ref_json)) {
                    ctx.insert(TYPED_ADDRESS.to_string(), typed.clone());
                }
            }
        }
        let context_json = serde_json::to_string(&context)?;
        conn.execute(
            "INSERT INTO db_accounts
                (id, name, provider, kind, display_name, secret_ref, context,
                 status, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)
             ON CONFLICT(id) DO UPDATE SET
                name = excluded.name,
                provider = excluded.provider,
                kind = excluded.kind,
                display_name = excluded.display_name,
                secret_ref = CASE
                    WHEN json_extract(excluded.secret_ref, '$.backend') = 'vault'
                     AND json_extract(db_accounts.secret_ref, '$.backend') = 'vault'
                     AND json_extract(excluded.secret_ref, '$.entry') = json_extract(db_accounts.secret_ref, '$.entry')
                     AND json_extract(excluded.secret_ref, '$.link_id') IS NULL
                     AND json_extract(db_accounts.secret_ref, '$.link_id') IS NOT NULL
                    THEN db_accounts.secret_ref ELSE excluded.secret_ref END,
                context = excluded.context,
                status = excluded.status,
                updated_at = excluded.updated_at",
            params![
                account.id,
                account.name,
                account.provider,
                account.kind,
                account.display_name,
                secret_ref_json,
                context_json,
                account.status,
                account.created_at,
                account.updated_at,
            ],
        )?;
        Ok(())
    }

    /// `identity_upsert(self)` — the authoritative, primary write — followed
    /// by a BEST-EFFORT mirror write into `identity_store`, so a link
    /// resolved from the always-global identity store (§SPEC_IDENTITY_STORE_
    /// SPLIT_2026_08_17.md) doesn't dead-end resolving the account it
    /// points at on a fresh, per-channel-isolated `self` after a version/
    /// channel switch — see `identity::resolver::inject::resolve_account`.
    ///
    /// Call this instead of plain `identity_upsert` at every LIVE account-
    /// creation/update call site (reagentx P0 review on PR #2632 — the
    /// original fix only backfilled the mirror once, via migration, so any
    /// account created/updated AFTER the fix shipped still had no mirror
    /// entry and reproduced the exact reported bug on its own next channel
    /// switch).
    ///
    /// `self` is the primary (`id_store`) — its result is authoritative and
    /// propagated to the caller. `mirror`'s (`identity_store`'s) result is
    /// logged on failure and otherwise ignored: the mirror existing at all
    /// is a durability nicety for THIS specific continuity scenario, not a
    /// correctness requirement the primary write should ever be blocked or
    /// failed by.
    pub fn identity_upsert_with_mirror(&self, mirror: &Store, account: &IdentityAccount) -> Result<(), StoreError> {
        self.identity_upsert(account)?;
        if let Err(e) = mirror.identity_upsert(account) {
            tracing::warn!(
                target: "identity",
                account_id = %account.id,
                error = %e,
                "identity_upsert_with_mirror: primary write succeeded but mirror write failed \
                 (non-fatal — this account may not resolve after a future channel switch \
                 until the mirror is repaired)"
            );
        }
        Ok(())
    }

    /// Delete an identity account AND every `db_agent_identity_links`
    /// row referencing it, atomically (single transaction under the
    /// connection lock).
    ///
    /// The cascade is EXPLICIT even though the current DDL carries
    /// `FOREIGN KEY (account_id) … ON DELETE CASCADE`: databases whose
    /// links table arrived via legacy `ALTER TABLE … RENAME` (forge era)
    /// never got the FK clause retrofitted — `CREATE TABLE IF NOT EXISTS`
    /// can't alter an existing table — so on real user databases the
    /// DDL-level cascade silently doesn't exist and dangling links
    /// survive the account row (auth-lifecycle gap §2.4,
    /// `ANALYSIS_ACCOUNT_DELETE_AUTH_LIFECYCLE_GAP_2026_07_14`).
    /// `db_identity_bindings` (named by the report) was retired in Phase
    /// 4c and no longer exists; links are the sole junction on accounts.
    pub fn identity_delete(&self, id: &str) -> Result<IdentityDeleteOutcome, StoreError> {
        let mut conn = self.conn.lock().unwrap();
        let tx = conn.transaction()?;
        // Capture the affected agent ids BEFORE the cascade delete, in
        // the same transaction, so the set can't race a concurrent
        // link/unlink (spec §3 — the handler publishes per-agent
        // revocation events off this list).
        let affected_agents: Vec<String> = {
            let mut stmt = tx.prepare(
                "SELECT agent_id FROM db_agent_identity_links
                 WHERE account_id = ?1 ORDER BY agent_id",
            )?;
            let iter = stmt.query_map(params![id], |row| row.get::<_, String>(0))?;
            let mut out = Vec::new();
            for r in iter {
                out.push(r?);
            }
            out
        };
        // Links first, so the count is exact even on fresh databases
        // where the FK cascade would otherwise race this delete.
        let links_cascaded = tx.execute(
            "DELETE FROM db_agent_identity_links WHERE account_id = ?1",
            params![id],
        )?;
        let rows = tx.execute("DELETE FROM db_accounts WHERE id = ?1", params![id])?;
        crate::backend::model_gateway::token::account_removed(id);
        // A sealed harness sign-in and any materialized journal row belong to the account. A store that
        // does not hold those tables (a non-identity store) has none to delete.
        let _ = tx.execute("DELETE FROM db_sealed_signins WHERE account_id = ?1", params![id]);
        let _ = tx.execute("DELETE FROM db_signin_materialized WHERE account_id = ?1", params![id]);
        tx.commit()?;
        Ok(IdentityDeleteOutcome {
            deleted: rows > 0,
            links_cascaded,
            affected_agents,
        })
    }

    // ---- Agent ↔ Identity junction ----

    /// Delete every `db_agent_identity_links` row for `account_id`, on
    /// WHATEVER store this is called on — added for
    /// `docs/specs/SPEC_IDENTITY_STORE_SPLIT_2026_08_17.md`: since links now
    /// live in a different physical store (`identity_store`) than accounts
    /// (`id_store`), `identity_delete`'s own same-connection cascade above
    /// no longer reaches them (it only ever deleted rows in the SAME store
    /// as the account, which was always true before this split). Callers
    /// deleting an account must call this on `identity_store` in addition
    /// to `identity_delete` on `id_store` — see the `deleteidentityaccount`
    /// handler. Returns the same `(count, affected_agents)` shape
    /// `identity_delete` did, captured before the delete in one transaction
    /// for the same race-safety reason.
    pub fn agent_identity_unlink_by_account(&self, account_id: &str) -> Result<(usize, Vec<String>), StoreError> {
        let mut conn = self.conn.lock().unwrap();
        let tx = conn.transaction()?;
        let affected_agents: Vec<String> = {
            let mut stmt = tx.prepare(
                "SELECT agent_id FROM db_agent_identity_links
                 WHERE account_id = ?1 ORDER BY agent_id",
            )?;
            let iter = stmt.query_map(params![account_id], |row| row.get::<_, String>(0))?;
            let mut out = Vec::new();
            for r in iter {
                out.push(r?);
            }
            out
        };
        let links_removed = tx.execute(
            "DELETE FROM db_agent_identity_links WHERE account_id = ?1",
            params![account_id],
        )?;
        tx.commit()?;
        Ok((links_removed, affected_agents))
    }

    /// Link an agent to an identity for a given provider. Overwrites any
    /// existing link for the same (agent_id, provider) — each agent has
    /// at most one account per provider.
    pub fn agent_identity_link(
        &self,
        agent_id: &str,
        account_id: &str,
        provider: &str,
    ) -> Result<(), StoreError> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "INSERT INTO db_agent_identity_links (agent_id, account_id, provider)
             VALUES (?1, ?2, ?3)
             ON CONFLICT(agent_id, provider) DO UPDATE SET account_id = excluded.account_id",
            params![agent_id, account_id, provider],
        )?;
        note_link_change(agent_id, provider);
        Ok(())
    }

    /// Remove the identity link for a given (agent_id, provider).
    /// Returns true iff a link existed.
    pub fn agent_identity_unlink(
        &self,
        agent_id: &str,
        provider: &str,
    ) -> Result<bool, StoreError> {
        let conn = self.conn.lock().unwrap();
        let rows = conn.execute(
            "DELETE FROM db_agent_identity_links WHERE agent_id = ?1 AND provider = ?2",
            params![agent_id, provider],
        )?;
        note_link_change(agent_id, provider);
        Ok(rows > 0)
    }

    /// List every (agent_id, account_id, provider) row in the table.
    /// Used by the startup backfill to seed the shared store.
    pub fn agent_identity_list_all(&self) -> Result<Vec<AgentIdentityLink>, StoreError> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT agent_id, account_id, provider FROM db_agent_identity_links ORDER BY agent_id, provider",
        )?;
        let iter = stmt.query_map([], |row| {
            Ok(AgentIdentityLink {
                agent_id: row.get(0)?,
                account_id: row.get(1)?,
                provider: row.get(2)?,
            })
        })?;
        let mut out = Vec::new();
        for r in iter {
            out.push(r?);
        }
        Ok(out)
    }

    /// List all (agent_id, account_id, provider) triples for an agent.
    pub fn agent_identity_list_for_agent(
        &self,
        agent_id: &str,
    ) -> Result<Vec<AgentIdentityLink>, StoreError> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT agent_id, account_id, provider
             FROM db_agent_identity_links
             WHERE agent_id = ?1
             ORDER BY provider",
        )?;
        let iter = stmt.query_map(params![agent_id], |row| {
            Ok(AgentIdentityLink {
                agent_id: row.get(0)?,
                account_id: row.get(1)?,
                provider: row.get(2)?,
            })
        })?;
        let mut out = Vec::new();
        for r in iter {
            out.push(r?);
        }
        Ok(out)
    }

}

/// A key account's link is what a gateway token spends: tell the token registry when one changes.
fn note_link_change(agent_id: &str, provider: &str) {
    let key_route = crate::backend::model_gateway::catalog::KEY_ROUTE_ID;
    if provider.eq_ignore_ascii_case(key_route) {
        crate::backend::model_gateway::token::link_changed(agent_id, key_route);
    }
}

#[cfg(test)]
mod tests {
    use rusqlite::params;

    use super::super::store::{AgentDefinition, Store};
    use super::*;

    /// Pins the on-disk wire format directly, rather than round-tripping
    /// through this crate's own serializer (which would happily agree with
    /// itself even if `rename_all`'s derived tag drifted from what's
    /// actually stored). `oauth_config_dir` here is copied verbatim from a
    /// real account row in `~/.agentmux/shared/store.db` — this is the
    /// literal regression that broke `identity_list()` (and therefore "My
    /// Agents"/recent-sessions, which aborts entirely on the first
    /// unparseable row) for every account written before the enum-wide
    /// `rename_all = "snake_case"` derive silently started expecting
    /// `o_auth_config_dir` instead (serde splits at every capital letter,
    /// including inside "OAuth" itself).
    #[test]
    fn secret_ref_deserializes_real_stored_oauth_config_dir_json() {
        let json = r#"{"backend":"oauth_config_dir","dir":"C:\\Users\\atrium\\.agentmux\\shared\\identities\\bfa59d03-7a99-420e-b912-716bba1c462d\\claude"}"#;
        let parsed: SecretRef = serde_json::from_str(json).expect("must deserialize real stored wire format");
        match parsed {
            SecretRef::OAuthConfigDir { dir } => {
                assert!(dir.ends_with("claude"), "dir should round-trip: {dir}");
            }
            other => panic!("expected OAuthConfigDir, got {other:?}"),
        }
    }

    /// Pins the OTHER wire format still sitting in some accounts: whatever
    /// backend was running between this variant's introduction and the
    /// `oauth_config_dir` rename above wrote (and read back) the
    /// derive-produced `o_auth_config_dir` tag. Losing read support for it
    /// reproduces the exact "My Agents empty" incident for those accounts —
    /// `identity_list()` aborts entirely on the first unparseable row.
    #[test]
    fn secret_ref_deserializes_legacy_derive_produced_tag_json() {
        let json = r#"{"backend":"o_auth_config_dir","dir":"C:\\Users\\atrium\\.agentmux\\shared\\identities\\269c028b-3894-4231-b884-fa5d0ecfabdf\\claude"}"#;
        let parsed: SecretRef = serde_json::from_str(json).expect("must deserialize legacy derive-produced wire format");
        match parsed {
            SecretRef::OAuthConfigDir { dir } => {
                assert!(dir.ends_with("claude"), "dir should round-trip: {dir}");
            }
            other => panic!("expected OAuthConfigDir, got {other:?}"),
        }
    }

    /// Pins the exact `upsertidentityaccount` payload shape sent by
    /// `persistSeededAccount` (frontend/app/view/agent/flows/
    /// register-seeded-account.ts) — no `created_at`/`updated_at` at all,
    /// since the handler is documented to server-stamp them. Before
    /// `#[serde(default)]` was added to those two fields, this exact shape
    /// failed `serde_json::from_value` with "missing field `created_at`" on
    /// every call, so every login silently never persisted an account row
    /// (the credential landed on
    /// disk, but no `db_accounts` row or agent link ever existed — see
    /// REPORT_LOGIN_PERSIST_FAILURE_AND_STUCK_WORKING_2026_07_27.md).
    #[test]
    fn identity_account_deserializes_frontend_seed_payload_missing_timestamps() {
        let json = r#"{
            "id": "8d34a369-6ba6-4071-93bd-d4e051cdb457",
            "name": "claude-oauth",
            "provider": "claude",
            "kind": "oauth",
            "secret_ref": {"backend": "oauth_config_dir", "dir": "/tmp/claude"},
            "status": "valid"
        }"#;
        let parsed: IdentityAccount =
            serde_json::from_value(serde_json::from_str(json).unwrap())
                .expect("must deserialize the frontend's timestamp-less seed payload");
        assert_eq!(parsed.created_at, 0);
        assert_eq!(parsed.updated_at, 0);
        assert_eq!(parsed.status, "valid");
    }

    /// Serialization must always emit the canonical tag, never the legacy
    /// alias — the alias is read-only backward compat, not a second valid
    /// output format.
    #[test]
    fn secret_ref_serializes_oauth_config_dir_with_canonical_tag() {
        let value = SecretRef::OAuthConfigDir {
            dir: "/tmp/claude".to_string(),
        };
        let json = serde_json::to_string(&value).unwrap();
        assert!(json.contains(r#""backend":"oauth_config_dir""#), "got: {json}");
        assert!(!json.contains("o_auth_config_dir"), "got: {json}");
    }

    fn sample_account(id: &str, provider: &str) -> IdentityAccount {
        IdentityAccount {
            id: id.to_string(),
            name: format!("asaf-{provider}"),
            provider: provider.to_string(),
            kind: "oauth".to_string(),
            display_name: String::new(),
            secret_ref: SecretRef::OAuthConfigDir {
                dir: format!("/var/agentmux/identities/{id}/claude"),
            },
            context: serde_json::json!({}),
            status: "ok".to_string(),
            created_at: 0,
            updated_at: 0,
        }
    }

    fn sample_agent(id: &str, slug: &str) -> AgentDefinition {
        AgentDefinition {
            slug: slug.to_string(),
            icon: "✦".to_string(),
            ..crate::backend::storage::agents::test_agent_def(id, id, "claude", "host", 0, "")
        }
    }

    fn count_links_for_account(store: &Store, account_id: &str) -> i64 {
        let conn = store.conn.lock().unwrap();
        conn.query_row(
            "SELECT count(*) FROM db_agent_identity_links WHERE account_id = ?1",
            params![account_id],
            |r| r.get(0),
        )
        .unwrap()
    }

    /// Recreate `db_agent_identity_links` in the LEGACY shape: no
    /// `FOREIGN KEY (account_id) … ON DELETE CASCADE`. This is the shape a
    /// production `store.db`/`objects.db` still has when the table arrived
    /// via `ALTER TABLE … RENAME` from the forge era —
    /// `CREATE TABLE IF NOT EXISTS` never retrofits FK clauses onto an
    /// existing table, so the DDL-level cascade only exists on fresh
    /// databases. `identity_delete` must therefore cascade EXPLICITLY
    /// rather than lean on the FK (the account-delete auth-lifecycle gap,
    /// ANALYSIS_ACCOUNT_DELETE_AUTH_LIFECYCLE_GAP_2026_07_14 §2.4).
    fn strip_links_fk(store: &Store) {
        let conn = store.conn.lock().unwrap();
        conn.execute_batch(
            "DROP TABLE db_agent_identity_links;
             CREATE TABLE db_agent_identity_links (
                agent_id   TEXT NOT NULL,
                account_id TEXT NOT NULL,
                provider   TEXT NOT NULL,
                PRIMARY KEY (agent_id, provider)
             );",
        )
        .unwrap();
    }

    #[test]
    fn identity_set_status_changes_only_the_status_of_an_existing_row() {
        let store = Store::open_in_memory().unwrap();
        let mut account = sample_account("acc-s", "google");
        account.context = serde_json::json!({ "email": "me@example.com" });
        store.identity_upsert(&account).unwrap();
        assert!(store.identity_set_status("acc-s", "needs_reauth").unwrap());
        let got = store.identity_get("acc-s").unwrap().unwrap();
        assert_eq!(got.status, "needs_reauth");
        assert_eq!(got.context, account.context);
        assert_eq!(got.name, account.name);
        // No row is created for an account that isn't there.
        assert!(!store.identity_set_status("acc-gone", "valid").unwrap());
        assert!(store.identity_get("acc-gone").unwrap().is_none());
    }

    #[test]
    fn saving_an_account_without_an_address_keeps_the_stored_one() {
        let store = Store::open_in_memory().unwrap();
        let mut account = sample_account("acc-e", "claude");
        account.context = serde_json::json!({ "email": "me@example.com" });
        store.identity_upsert(&account).unwrap();
        let email = |store: &Store| store.identity_get("acc-e").unwrap().unwrap().context.get("email").cloned();

        // "Register existing login" sends no context at all.
        account.context = serde_json::json!({});
        store.identity_upsert(&account).unwrap();
        assert_eq!(email(&store), Some(serde_json::json!("me@example.com")));

        // A new sign-in forgets it first, and the save then has nothing to keep.
        assert!(store.identity_forget_address("acc-e").unwrap());
        store.identity_upsert(&account).unwrap();
        assert_eq!(email(&store), None);
    }

    #[test]
    fn a_key_goes_by_its_name_and_one_saved_without_by_its_provider_and_tail() {
        let key = |name: &str, display: &str| -> IdentityAccount {
            serde_json::from_value(serde_json::json!({
                "id": "k", "name": name, "display_name": display, "provider": "anthropic", "kind": "api_key",
                "secret_ref": { "backend": "env", "env_var": "K" }, "context": { "masked_tail": "…wxyz" },
            }))
            .unwrap()
        };
        assert_eq!(key_name(&key("work", "Work key")), "Work key");
        assert_eq!(key_name(&key("work", "")), "work");
        assert_eq!(key_name(&key("", " ")), "Anthropic …wxyz");
        assert_eq!(key_name_refusal(&key("", ""), &[]), Some("Give this key a name"));
        // Two that already share a name, from before this was refused, can each still be saved.
        let other = IdentityAccount { id: "o".into(), ..key("work", "") };
        assert_eq!(key_name_refusal(&key("Work", ""), &[other.clone()]), Some("Another key of this provider has that name"));
        assert_eq!(key_name_refusal(&key("work", ""), &[other, key("work", "")]), None);
    }

    #[test]
    fn a_typed_address_is_one_address_and_nothing_else() {
        assert_eq!(typed_address("  me@example.com "), Ok(Some("me@example.com".to_string())));
        assert_eq!(typed_address("   "), Ok(None));
        for wrong in ["me", "@example.com", "me@", "a@b@c", "me @example.com", "me@exa\nmple.com"] {
            assert!(typed_address(wrong).is_err(), "{wrong:?}");
        }
        assert!(typed_address(&format!("{}@example.com", "x".repeat(250))).is_err());
    }

    #[test]
    fn a_typed_address_lasts_as_long_as_the_sign_in_it_was_typed_for() {
        let store = Store::open_in_memory().unwrap();
        let mut account = sample_account("acc-t", "openrouter");
        account.context = serde_json::json!({});
        store.identity_upsert(&account).unwrap();
        let typed = |store: &Store| store.identity_get("acc-t").unwrap().unwrap().context.get(TYPED_ADDRESS).cloned();
        let set = |store: &Store| assert!(store.identity_set_typed_address("acc-t", Some(("me@example.com", None))).unwrap());

        set(&store);
        let kept = serde_json::json!({ "address": "me@example.com", "by": null });
        assert_eq!(typed(&store), Some(kept.clone()));
        // A save of the same sign-in keeps it, and cannot write one of its own.
        account.context = serde_json::json!({ "typed_email": { "address": "stale@example.com" } });
        store.identity_upsert(&account).unwrap();
        assert_eq!(typed(&store), Some(kept));

        // The provider's own address drops it; a user name is not one.
        store.identity_set_context_email("acc-t", "octocat").unwrap();
        assert!(typed(&store).is_some());
        store.identity_set_context_email("acc-t", "real@example.com").unwrap();
        assert_eq!(typed(&store), None);

        // Another place for the key is another sign-in.
        store.identity_forget_address("acc-t").unwrap();
        account.context = serde_json::json!({});
        store.identity_upsert(&account).unwrap();
        set(&store);
        account.secret_ref = SecretRef::OAuthConfigDir { dir: "/another".to_string() };
        store.identity_upsert(&account).unwrap();
        assert_eq!(typed(&store), None);

        // Emptying the field takes it off.
        set(&store);
        store.identity_set_typed_address("acc-t", None).unwrap();
        assert_eq!(typed(&store), None);
    }

    #[test]
    fn identity_delete_cascades_links_on_legacy_no_fk_schema() {
        let store = Store::open_in_memory().unwrap();
        strip_links_fk(&store);
        store
            .identity_upsert(&sample_account("acct-1", "anthropic"))
            .unwrap();
        store
            .agent_identity_link("ag1", "acct-1", "anthropic")
            .unwrap();
        assert_eq!(count_links_for_account(&store, "acct-1"), 1);

        let out = store.identity_delete("acct-1").unwrap();

        assert!(store.identity_get("acct-1").unwrap().is_none());
        assert_eq!(
            count_links_for_account(&store, "acct-1"),
            0,
            "junction row must not survive the account row (dangling link)"
        );
        assert!(out.deleted);
        assert_eq!(out.links_cascaded, 1, "explicit cascade must report the link row");
        assert_eq!(
            out.affected_agents,
            vec!["ag1".to_string()],
            "agent ids must be captured before the cascade delete (spec §3)"
        );

        // Second delete is a no-op on both tables.
        let again = store.identity_delete("acct-1").unwrap();
        assert!(!again.deleted);
        assert_eq!(again.links_cascaded, 0);
        assert!(again.affected_agents.is_empty());
    }

    #[test]
    fn identity_delete_cascades_links_on_current_schema() {
        // Fresh schema — the DDL-level FK cascade also exists here; the
        // explicit cascade must coexist with it (and still report the row).
        let store = Store::open_in_memory().unwrap();
        let mut agent = sample_agent("ag1", "agent-x");
        store.agent_def_insert(&mut agent).unwrap();
        store
            .identity_upsert(&sample_account("acct-1", "anthropic"))
            .unwrap();
        store
            .agent_identity_link("ag1", "acct-1", "anthropic")
            .unwrap();

        let out = store.identity_delete("acct-1").unwrap();

        assert!(store.identity_get("acct-1").unwrap().is_none());
        assert_eq!(count_links_for_account(&store, "acct-1"), 0);
        assert!(out.deleted);
        assert_eq!(
            out.links_cascaded, 1,
            "explicit cascade runs before the FK cascade, so the count is exact"
        );
        assert_eq!(
            out.affected_agents,
            vec!["ag1".to_string()],
            "capture must run before both the explicit and the FK cascade"
        );
    }

    /// Multiple linked agents → all captured, in deterministic (sorted)
    /// order. Account with NO links → empty set (the delete-time
    /// disclosure must not fire).
    #[test]
    fn identity_delete_captures_all_affected_agents() {
        let store = Store::open_in_memory().unwrap();
        // Fresh schema enforces the links FK on agent_id, so the agent
        // definitions must exist before linking.
        for (id, slug) in [("ag-b", "agent-b"), ("ag-a", "agent-a"), ("ag-other", "agent-o")] {
            let mut agent = sample_agent(id, slug);
            store.agent_def_insert(&mut agent).unwrap();
        }
        store
            .identity_upsert(&sample_account("acct-1", "anthropic"))
            .unwrap();
        store
            .identity_upsert(&sample_account("acct-2", "anthropic"))
            .unwrap();
        store
            .agent_identity_link("ag-b", "acct-1", "anthropic")
            .unwrap();
        store
            .agent_identity_link("ag-a", "acct-1", "anthropic")
            .unwrap();
        // A link on a DIFFERENT account must not leak into the set.
        store
            .agent_identity_link("ag-other", "acct-2", "anthropic")
            .unwrap();

        let out = store.identity_delete("acct-1").unwrap();
        assert!(out.deleted);
        assert_eq!(out.links_cascaded, 2);
        assert_eq!(
            out.affected_agents,
            vec!["ag-a".to_string(), "ag-b".to_string()],
            "all linked agents captured, sorted, and scoped to the deleted account"
        );

        // Account with NO links → empty affected set (disclosure must
        // not fire for it).
        store
            .identity_upsert(&sample_account("acct-3", "anthropic"))
            .unwrap();
        let out3 = store.identity_delete("acct-3").unwrap();
        assert!(out3.deleted);
        assert_eq!(out3.links_cascaded, 0);
        assert!(
            out3.affected_agents.is_empty(),
            "linkless account delete must report an empty affected set"
        );
    }

    /// The analysis report (§2.4) names `db_identity_bindings` as a second
    /// cascade target. That table was retired in Phase 4c of
    /// SPEC_PRESET_TO_BUNDLE_REFACTOR_2026_07_02.md and is DROPPED by the
    /// schema (`DEAD_TABLE_DROPS`) — `db_agent_identity_links` is the sole
    /// junction referencing `db_accounts.id`. Pin that here so the cascade
    /// in `identity_delete` is provably complete.
    #[test]
    fn identity_bindings_table_is_retired() {
        let store = Store::open_in_memory().unwrap();
        let conn = store.conn.lock().unwrap();
        let count: i64 = conn
            .query_row(
                "SELECT count(*) FROM sqlite_master
                 WHERE type='table' AND name IN ('db_identity_bindings', 'db_identity_bundles')",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(count, 0, "retired bundle-binding tables must not exist");
    }

    // ---- Malformed secret_ref tolerance (ANALYSIS_ARMORY_STASH_CREDENTIAL_VISIBILITY_GAP_2026_08_04) ----

    /// `identity_list` must return the good rows and skip the malformed
    /// one — not abort the whole query. This is the actual bug: one
    /// corrupted account made 9 real accounts invisible everywhere
    /// `identity_list` is called (Connectors → Accounts' list, boot-time
    /// identity sweep, post-login cache refresh).
    #[test]
    fn identity_list_skips_a_malformed_row_instead_of_failing_the_whole_query() {
        let store = Store::open_in_memory().unwrap();
        store
            .identity_upsert(&sample_account("acct-good-1", "claude"))
            .unwrap();
        store
            .identity_upsert(&sample_account("acct-good-2", "claude"))
            .unwrap();
        {
            let conn = store.conn.lock().unwrap();
            conn.execute(
                "INSERT INTO db_accounts
                    (id, name, provider, kind, display_name, secret_ref, context,
                     status, created_at, updated_at)
                 VALUES ('acct-bad', 'broken', 'claude', 'oauth', '',
                         '{\"backend\":\"oauth_config_dir\",\"dir\":\"C:\\bad\\path\"}',
                         '{}', 'unknown', 0, 0)",
                [],
            )
            .unwrap();
        }

        let accounts = store
            .identity_list(None)
            .expect("must not fail even with a malformed row present");
        let ids: Vec<&str> = accounts.iter().map(|a| a.id.as_str()).collect();
        assert!(ids.contains(&"acct-good-1"));
        assert!(ids.contains(&"acct-good-2"));
        assert!(!ids.contains(&"acct-bad"), "malformed row must be excluded, not error the whole call");
        assert_eq!(accounts.len(), 2);
    }

    /// The actual bug this whole store split fixes
    /// (docs/specs/REPORT_HISTORY_CONTINUITY_ACROSS_VERSION_UPGRADE_2026_08_17.md):
    /// a link written in one process's lifetime must be findable by a LATER,
    /// independent process opening the same always-global path — simulating
    /// "close AgentMux, a new version/channel starts, reopen the agent."
    ///
    /// Before this fix, the equivalent lookup went through `id_store`
    /// (`resolve_shared_store_path()`), which resolves to a fresh, empty
    /// per-channel file on every non-`"stable"` channel — the second `Store`
    /// below would have opened a DIFFERENT physical file in that world, and
    /// this assertion would fail. `Store::open_identity_store` takes
    /// its path as given, so two independent opens
    /// of the same path always see the same data regardless of what channel
    /// either "process" believes it's running on.
    #[test]
    fn identity_store_link_written_by_one_process_is_visible_to_a_later_independent_open() {
        let tmp = tempfile::NamedTempFile::new().unwrap();

        // "Process 1" — e.g. the old version's srv instance.
        {
            let store = Store::open_identity_store(tmp.path()).unwrap();
            store
                .agent_identity_link("agent-continuing", "acct-real-login", "claude")
                .unwrap();
        } // dropped — simulates the process exiting (version closed).

        // "Process 2" — e.g. the new version's srv instance, a completely
        // independent Store handle opening the identical always-global path.
        let store2 = Store::open_identity_store(tmp.path()).unwrap();
        let links = store2.agent_identity_list_for_agent("agent-continuing").unwrap();
        assert_eq!(
            links.len(),
            1,
            "the agent's account link must survive a full close/reopen cycle \
             (a version/channel switch) — this is conversation continuity"
        );
        assert_eq!(links[0].account_id, "acct-real-login");
        assert_eq!(links[0].provider, "claude");
    }

    /// `db_agent_identity_links.account_id` must NOT carry a live FK to
    /// `db_accounts` in this store (unlike the per-channel `objects.db`
    /// schema) — even as of v2, `db_accounts` here is a read-through
    /// FALLBACK MIRROR only (reagentx P0 review on PR #2632), not the
    /// authoritative write path, and isn't guaranteed complete: a link can
    /// legitimately resolve to an account that hasn't been mirrored yet.
    /// A hard FK would make that (already-tolerated-elsewhere) case fail
    /// the write outright instead of just missing on read.
    #[test]
    fn identity_store_link_write_does_not_require_a_matching_accounts_row() {
        let store = Store::open_identity_store(":memory:".as_ref()).unwrap();
        // No db_accounts row for "acct-orphan-by-design" exists in this
        // store's (mirror-only) db_accounts table — the write must still
        // succeed.
        store
            .agent_identity_link("agent-x", "acct-orphan-by-design", "claude")
            .unwrap();
        let links = store.agent_identity_list_for_agent("agent-x").unwrap();
        assert_eq!(links.len(), 1);
    }
}

#[cfg(test)]
mod secret_ref_wire_tests {
    use super::*;
    use serde_json::json;

    // THE REASON `#[ts(rename)]` EXISTS ON OAuthConfigDir.
    //
    // ts-rs does not pick up `#[serde(rename = "oauth_config_dir")]`; left
    // alone it emits the derive-default `o_auth_config_dir` — the legacy tag
    // this rename exists to STOP writing. A frontend discriminating on that
    // tag would never match a real OAuth account, which is the
    // "My Agents empty" incident the variant's doc comment describes.
    //
    // No CI gate catches that: tsc passes (the union simply never matches at
    // runtime) and check-rpc-bindings passes (the type exists and is current).
    // So pin the serialized tag here, in Rust, where it is checkable.
    #[test]
    fn oauth_config_dir_serializes_with_the_canonical_tag() {
        let v = serde_json::to_value(SecretRef::OAuthConfigDir {
            dir: "/home/u/.claude".to_string(),
        })
        .expect("serializable");
        assert_eq!(v["backend"], "oauth_config_dir");
        assert_ne!(
            v["backend"], "o_auth_config_dir",
            "the derive-default tag must never be written; it is read-only legacy"
        );
    }

    // The alias is still accepted on the way in — dropping it would strand
    // accounts persisted while the buggy tag was canonical.
    #[test]
    fn both_tags_still_deserialize() {
        for tag in ["oauth_config_dir", "o_auth_config_dir"] {
            let parsed: SecretRef =
                serde_json::from_value(json!({"backend": tag, "dir": "/d"})).unwrap_or_else(|e| {
                    panic!("tag {tag} must still deserialize: {e}")
                });
            assert!(matches!(parsed, SecretRef::OAuthConfigDir { .. }));
        }
    }

    // display_name and status are #[serde(default)] on non-Option fields with
    // no skip_serializing_if, so the server ALWAYS writes them. The
    // hand-written declaration marked both optional, which the wire never was;
    // the generated binding makes them required.
    #[test]
    fn identity_account_always_writes_display_name_and_status() {
        let a: IdentityAccount = serde_json::from_value(json!({
            "id": "a1", "name": "n", "provider": "anthropic", "kind": "api_key",
            "secret_ref": {"backend": "env", "env_var": "K"},
        }))
        .expect("minimal account");
        let v = serde_json::to_value(&a).expect("serializable");
        let obj = v.as_object().expect("object");
        assert!(obj.contains_key("display_name"), "display_name is never omitted");
        assert!(obj.contains_key("status"), "status is never omitted");
        assert_eq!(v["context"], json!({}), "context defaults to an object, not null");
    }
}
