// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Per-agent M2M Cognito credential for muxbus Tier-4 credential binding.
//! See db_agent_credentials in migrations.rs (SHARED_STORE_SCHEMA_VERSION v4).
//! The relay side is designed in the private cloud repo.
//!
//! One row per locally-registered agent_id — distinct from the single
//! account-level db_muxbus_credentials singleton (muxbus.rs), which stores
//! the human's PKCE login used only to provision these.
//!
//! The Cognito app client behind those rows is ACCOUNT-scoped, not per
//! agent: `/agents/provision` returns the same client_id/client_secret for
//! every agent of an account. Cognito bills every `client_credentials`
//! request, so the access token is cached against that client, not against
//! an agent: a lookup reads whichever of the client's rows holds it, and a
//! fetch is written to all of them. One token per account per token
//! lifetime.

use rusqlite::params;

use super::error::StoreError;
use super::store::Store;

#[derive(Debug, Clone, Default)]
pub struct AgentCredential {
    pub client_id: String,
    pub client_secret: String,
    pub token_endpoint: String,
    /// The account client's cached client_credentials access token — shared
    /// by every agent of the account, and separate from client_secret so a
    /// fresh token fetch doesn't require re-provisioning.
    pub access_token: String,
    pub expires_at: i64,
}

impl AgentCredential {
    /// client_credentials tokens carry no refresh token (per the cloud-side
    /// design) — "valid" just means "not expired yet," with the
    /// same 300s early-refresh margin used by MuxBusCredentials.
    pub fn is_valid(&self) -> bool {
        !self.access_token.is_empty() && self.expires_at - agentmux_common::time::now_secs() > 300
    }
}

/// The row key for `agent_id` in this channel's sign-in: the lowercased agent
/// id, behind the channel's prefix when channels share the store. These cached
/// credentials belong to the account a channel is signed in as, and two
/// channels may be signed in as different accounts.
fn scoped_key(agent_id: &str) -> String {
    format!("{}{}", super::muxbus::current_agent_credential_prefix(), agent_id.to_lowercase())
}

/// The cached token of one account client, from whichever of its agent rows
/// holds it: every agent of the account shares the client, so any of them may
/// be the one that fetched it. The freshest copy wins.
fn cached_client_token(conn: &rusqlite::Connection, client_id: &str) -> Result<Option<(String, i64)>, StoreError> {
    if client_id.is_empty() {
        return Ok(None);
    }
    let mut stmt = conn.prepare(
        "SELECT access_token, expires_at FROM db_agent_credentials
         WHERE client_id = ?1 AND access_token <> ''
         ORDER BY expires_at DESC LIMIT 1",
    )?;
    match stmt.query_row(params![client_id], |row| Ok((row.get(0)?, row.get(1)?))) {
        Ok(token) => Ok(Some(token)),
        Err(rusqlite::Error::QueryReturnedNoRows) => Ok(None),
        Err(e) => Err(e.into()),
    }
}

impl Store {
    /// The credential provisioned for `agent_id`, carrying its account
    /// client's cached access token when one has been fetched (by this agent
    /// or by any other agent of the same account).
    pub fn agent_credential_load(&self, agent_id: &str) -> Result<Option<AgentCredential>, StoreError> {
        let key = scoped_key(agent_id);
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT client_id, client_secret, token_endpoint
             FROM db_agent_credentials WHERE agent_id = ?1",
        )?;
        let mut cred = match stmt.query_row(params![key], |row| {
            Ok(AgentCredential {
                client_id: row.get(0)?,
                client_secret: row.get(1)?,
                token_endpoint: row.get(2)?,
                ..Default::default()
            })
        }) {
            Ok(c) => c,
            Err(rusqlite::Error::QueryReturnedNoRows) => return Ok(None),
            Err(e) => return Err(e.into()),
        };
        // The token belongs to the account client, not to this agent's row:
        // read it through client_id, so an agent provisioned after the fetch
        // reuses it instead of minting another (billed) Cognito token.
        if let Some((access_token, expires_at)) = cached_client_token(&conn, &cred.client_id)? {
            cred.access_token = access_token;
            cred.expires_at = expires_at;
        }
        crate::backend::transcript::withhold_sources::agent_relay_credential(
            agent_id,
            &cred.client_secret,
            &cred.access_token,
            cred.expires_at,
        );
        Ok(Some(cred))
    }

    /// Save a newly-provisioned client_id/client_secret (access_token/
    /// expires_at left at their defaults — the caller fetches a token
    /// separately via agent_credential_save_token). A token this row held is
    /// cleared when the (re)provisioning names a DIFFERENT client, so a token
    /// minted from the old client cannot be served under the new one; the
    /// same client again keeps it. Another agent's row of the account client
    /// keeps its copy either way.
    pub fn agent_credential_save(
        &self,
        agent_id: &str,
        client_id: &str,
        client_secret: &str,
        token_endpoint: &str,
    ) -> Result<(), StoreError> {
        crate::backend::transcript::withhold_sources::agent_relay_credential(agent_id, client_secret, "", 0);
        let key = scoped_key(agent_id);
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "INSERT INTO db_agent_credentials
                 (agent_id, client_id, client_secret, token_endpoint, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(agent_id) DO UPDATE SET
                 client_id = excluded.client_id,
                 client_secret = excluded.client_secret,
                 token_endpoint = excluded.token_endpoint,
                 access_token = CASE WHEN client_id <> excluded.client_id THEN '' ELSE access_token END,
                 expires_at = CASE WHEN client_id <> excluded.client_id THEN 0 ELSE expires_at END",
            params![key, client_id, client_secret, token_endpoint, agentmux_common::time::now_secs()],
        )?;
        Ok(())
    }

    /// Cache a freshly-fetched client_credentials access token against the
    /// agent's ACCOUNT CLIENT — every agent row sharing that client_id gets
    /// it, so the next agent to ask is served from this one fetch. No-op if
    /// the agent has no row yet (the caller should provision first).
    pub fn agent_credential_save_token(
        &self,
        agent_id: &str,
        access_token: &str,
        expires_at: i64,
    ) -> Result<(), StoreError> {
        crate::backend::transcript::withhold_sources::agent_relay_credential(agent_id, "", access_token, expires_at);
        let key = scoped_key(agent_id);
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "UPDATE db_agent_credentials SET access_token = ?2, expires_at = ?3
             WHERE client_id <> ''
               AND client_id = (SELECT client_id FROM db_agent_credentials WHERE agent_id = ?1)",
            params![key, access_token, expires_at],
        )?;
        Ok(())
    }

    /// Clear the account client's cached access token (client_id/secret are
    /// left intact — only the token is suspect), for every agent row sharing
    /// it. Used when the server rejects a request with 401 despite our cached
    /// expires_at still looking valid (revoked/rotated out-of-band): forces
    /// the next ensure_agent_credential call to re-fetch via fetch_m2m_token
    /// instead of retrying the exact same rejected token. No-op if the agent
    /// has no row.
    pub fn agent_credential_invalidate_token(&self, agent_id: &str) -> Result<(), StoreError> {
        let key = scoped_key(agent_id);
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "UPDATE db_agent_credentials SET access_token = '', expires_at = 0
             WHERE client_id <> ''
               AND client_id = (SELECT client_id FROM db_agent_credentials WHERE agent_id = ?1)",
            params![key],
        )?;
        Ok(())
    }

    /// Delete every agent row for one account client — for a client the cloud
    /// no longer recognizes (`invalid_client`), which is dead for the whole
    /// account, not just the agent whose fetch found out. One recovery
    /// re-provisions every agent instead of one failing round trip each.
    pub fn agent_credentials_delete_client(&self, client_id: &str) -> Result<usize, StoreError> {
        if client_id.is_empty() {
            return Ok(0);
        }
        let conn = self.conn.lock().unwrap();
        Ok(conn.execute("DELETE FROM db_agent_credentials WHERE client_id = ?1", params![client_id])?)
    }

    /// Delete one agent's credential row outright. Used when provisioning
    /// itself was rejected, so this row is the only thing to drop; when a
    /// stored client is dead, `agent_credentials_delete_client` removes every
    /// row that names it. The next `ensure_agent_credential` re-provisions.
    /// No-op if there is no row.
    /// docs/specs/SPEC_CLOUD_SETTINGS_DISCOVERY_2026_09_27.md §3.4.
    pub fn agent_credential_delete(&self, agent_id: &str) -> Result<(), StoreError> {
        let key = scoped_key(agent_id);
        let conn = self.conn.lock().unwrap();
        conn.execute("DELETE FROM db_agent_credentials WHERE agent_id = ?1", params![key])?;
        Ok(())
    }

    /// Wipe every cached per-agent M2M credential. `db_agent_credentials`
    /// carries no account/user_sub column of its own — each row is only
    /// ever meaningful under the muxbus account that provisioned it — so a
    /// genuine account switch (muxbus_save with a different user_sub) or a
    /// logout (muxbus_clear) must wipe this cache wholesale; otherwise a
    /// stale row keeps authenticating this agent_id's requests as the
    /// PREVIOUS account after the human has switched to a different one.
    /// Re-provisioning is cheap and idempotent on the cloud side, so clearing on every account transition —
    /// not just the ones that turn out to matter — is the safe default.
    /// reagentx P0 on PR #2342.
    pub fn agent_credentials_clear_all(&self) -> Result<(), StoreError> {
        self.agent_credentials_clear_prefix(&super::muxbus::current_agent_credential_prefix())
    }

    /// Every channel's row for one agent: what deleting the agent removes.
    pub fn agent_credentials_purge_agent(&self, agent_id: &str) -> Result<usize, StoreError> {
        let conn = self.conn.lock().unwrap();
        Ok(conn.execute(
            "DELETE FROM db_agent_credentials
             WHERE agent_id = ?1 OR (instr(agent_id, '/') > 0 AND substr(agent_id, instr(agent_id, '/') + 1) = ?1)",
            params![agent_id.to_lowercase()],
        )?)
    }

    /// The rows behind `prefix` (a channel's `<channel>/`), or, with an empty
    /// prefix, the unprefixed ones. Rows scoped to a gateway (`gateway:<scope>/`
    /// after the prefix) belong to that gateway's sign-in and survive a clear
    /// that is not scoped to it.
    pub(super) fn agent_credentials_clear_prefix(&self, prefix: &str) -> Result<(), StoreError> {
        let conn = self.conn.lock().unwrap();
        if prefix.is_empty() {
            // The host-wide set (and a channel's own store): rows with no
            // channel prefix. Other channels' rows are theirs.
            conn.execute("DELETE FROM db_agent_credentials WHERE instr(agent_id, '/') = 0", [])?;
        } else {
            conn.execute(
                "DELETE FROM db_agent_credentials
                 WHERE substr(agent_id, 1, length(?1)) = ?1 AND substr(agent_id, length(?1) + 1, 8) != 'gateway:'",
                params![prefix],
            )?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // A shared-schema store built on a temp file (open_shared needs a real
    // path; :memory: would be re-created per connection) — db_agent_credentials
    // lives in the shared schema (SHARED_STORE_SCHEMA_VERSION v3), not objects.db.
    fn shared_store() -> Store {
        Store::open_shared(std::path::Path::new(":memory:")).unwrap()
    }

    /// Channels sharing the store keep their cached credentials apart; the
    /// host-wide set (`stable`) and each channel clear only their own.
    #[test]
    fn a_channels_credentials_are_its_own_rows_and_clear_all_clears_only_those() {
        let store = shared_store();
        let conn = store.conn.lock().unwrap();
        for key in ["agentx", "local-main-x/agentx", "local-main-y/agentx"] {
            conn.execute(
                "INSERT INTO db_agent_credentials (agent_id, client_id) VALUES (?1, 'c')",
                params![key],
            )
            .unwrap();
        }
        let count = |conn: &rusqlite::Connection| -> i64 {
            conn.query_row("SELECT COUNT(*) FROM db_agent_credentials", [], |r| r.get(0)).unwrap()
        };
        assert_eq!(count(&conn), 3);
        drop(conn);
        let left = |store: &Store| -> Vec<String> {
            let conn = store.conn.lock().unwrap();
            let mut stmt = conn.prepare("SELECT agent_id FROM db_agent_credentials ORDER BY agent_id").unwrap();
            stmt.query_map([], |r| r.get(0)).unwrap().collect::<Result<_, _>>().unwrap()
        };
        // The host-wide set clears only the unprefixed row.
        store.agent_credentials_clear_prefix("").unwrap();
        assert_eq!(left(&store), vec!["local-main-x/agentx".to_string(), "local-main-y/agentx".to_string()]);
        // A channel clears only its own.
        store.agent_credentials_clear_prefix("local-main-x/").unwrap();
        assert_eq!(left(&store), vec!["local-main-y/agentx".to_string()]);
    }

    /// Deleting an agent removes its row in every channel and no one else's.
    #[test]
    fn purging_an_agent_removes_its_rows_in_every_channel() {
        let store = shared_store();
        {
            let conn = store.conn.lock().unwrap();
            for key in ["agentx", "local-main-x/agentx", "dev-main-y/agentx", "agentxy", "local-main-x/agenty"] {
                conn.execute("INSERT INTO db_agent_credentials (agent_id, client_id) VALUES (?1, 'c')", params![key])
                    .unwrap();
            }
        }
        assert_eq!(store.agent_credentials_purge_agent("AgentX").unwrap(), 3);
        let conn = store.conn.lock().unwrap();
        let left: Vec<String> = conn
            .prepare("SELECT agent_id FROM db_agent_credentials ORDER BY agent_id")
            .unwrap()
            .query_map([], |r| r.get(0))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        assert_eq!(left, vec!["agentxy".to_string(), "local-main-x/agenty".to_string()]);
    }

    #[test]
    fn load_returns_none_when_unprovisioned() {
        let store = shared_store();
        assert!(store.agent_credential_load("agentx").unwrap().is_none());
    }

    #[test]
    fn save_then_load_round_trips() {
        let store = shared_store();
        store
            .agent_credential_save("AgentX", "client-1", "secret-1", "https://auth.example.com/oauth2/token")
            .unwrap();

        // Lookup is case-insensitive — normalized the same way agent_id is
        // normalized everywhere else in this codebase.
        let loaded = store.agent_credential_load("agentx").unwrap().unwrap();
        assert_eq!(loaded.client_id, "client-1");
        assert_eq!(loaded.client_secret, "secret-1");
        assert_eq!(loaded.token_endpoint, "https://auth.example.com/oauth2/token");
        assert_eq!(loaded.access_token, "");
        assert!(!loaded.is_valid()); // no access_token yet
    }

    #[test]
    fn save_is_idempotent_and_updates_in_place() {
        let store = shared_store();
        store.agent_credential_save("agentx", "client-1", "secret-1", "endpoint-1").unwrap();
        store.agent_credential_save("agentx", "client-2", "secret-2", "endpoint-2").unwrap();

        let loaded = store.agent_credential_load("agentx").unwrap().unwrap();
        assert_eq!(loaded.client_id, "client-2");
        assert_eq!(loaded.client_secret, "secret-2");
    }

    #[test]
    fn save_token_caches_access_token_and_expiry() {
        let store = shared_store();
        store.agent_credential_save("agentx", "client-1", "secret-1", "endpoint-1").unwrap();

        let future = agentmux_common::time::now_secs() + 3600;
        store.agent_credential_save_token("agentx", "tok-abc", future).unwrap();

        let loaded = store.agent_credential_load("agentx").unwrap().unwrap();
        assert_eq!(loaded.access_token, "tok-abc");
        assert_eq!(loaded.expires_at, future);
        assert!(loaded.is_valid());
    }

    #[test]
    fn save_token_is_a_noop_when_not_provisioned() {
        let store = shared_store();
        // No agent_credential_save call first -- row doesn't exist.
        store.agent_credential_save_token("agentx", "tok-abc", agentmux_common::time::now_secs() + 3600).unwrap();
        assert!(store.agent_credential_load("agentx").unwrap().is_none());
    }

    #[test]
    fn invalidate_token_clears_token_and_expiry_but_keeps_client() {
        let store = shared_store();
        store.agent_credential_save("agentx", "client-1", "secret-1", "endpoint-1").unwrap();
        store
            .agent_credential_save_token("agentx", "tok-abc", agentmux_common::time::now_secs() + 3600)
            .unwrap();

        store.agent_credential_invalidate_token("agentx").unwrap();

        let loaded = store.agent_credential_load("agentx").unwrap().unwrap();
        assert_eq!(loaded.access_token, "");
        assert_eq!(loaded.expires_at, 0);
        assert!(!loaded.is_valid());
        // Provisioned client identity survives — only the token was suspect.
        assert_eq!(loaded.client_id, "client-1");
        assert_eq!(loaded.client_secret, "secret-1");
    }

    #[test]
    fn invalidate_token_is_a_noop_when_not_provisioned() {
        let store = shared_store();
        store.agent_credential_invalidate_token("agentx").unwrap();
        assert!(store.agent_credential_load("agentx").unwrap().is_none());
    }

    #[test]
    fn delete_removes_only_that_agents_row() {
        let store = shared_store();
        store.agent_credential_save("agentx", "client-1", "secret-1", "endpoint-1").unwrap();
        store.agent_credential_save("agenty", "client-2", "secret-2", "endpoint-2").unwrap();

        store.agent_credential_delete("AgentX").unwrap();

        assert!(store.agent_credential_load("agentx").unwrap().is_none());
        assert!(store.agent_credential_load("agenty").unwrap().is_some());
        // Deleting a missing row is fine.
        store.agent_credential_delete("agentx").unwrap();
    }

    #[test]
    fn clear_all_wipes_every_agent_credential() {
        let store = shared_store();
        store.agent_credential_save("agentx", "client-1", "secret-1", "endpoint-1").unwrap();
        store.agent_credential_save("agenty", "client-2", "secret-2", "endpoint-2").unwrap();

        store.agent_credentials_clear_all().unwrap();

        assert!(store.agent_credential_load("agentx").unwrap().is_none());
        assert!(store.agent_credential_load("agenty").unwrap().is_none());
    }

    #[test]
    fn clear_all_is_a_noop_on_an_empty_table() {
        let store = shared_store();
        store.agent_credentials_clear_all().unwrap();
        assert!(store.agent_credential_load("agentx").unwrap().is_none());
    }

    #[test]
    fn is_valid_respects_the_300s_early_refresh_margin() {
        let mut cred = AgentCredential {
            client_id: "c".to_string(),
            client_secret: "s".to_string(),
            token_endpoint: "e".to_string(),
            access_token: "tok".to_string(),
            expires_at: agentmux_common::time::now_secs() + 301,
        };
        assert!(cred.is_valid());

        cred.expires_at = agentmux_common::time::now_secs() + 299;
        assert!(!cred.is_valid());
    }

    #[test]
    fn is_valid_false_with_no_access_token() {
        let cred = AgentCredential {
            expires_at: agentmux_common::time::now_secs() + 3600,
            ..Default::default()
        };
        assert!(!cred.is_valid());
    }

    // ── The token is cached against the ACCOUNT client, not the agent ──────
    // `/agents/provision` returns one client for every agent of an account,
    // and Cognito bills every token request, so all of its agents share one
    // cached token instead of one fetch each.

    #[test]
    fn one_account_clients_token_is_shared_by_every_agent_of_the_account() {
        let store = shared_store();
        store.agent_credential_save("agentx", "client-1", "secret-1", "endpoint-1").unwrap();
        let future = agentmux_common::time::now_secs() + 86_400;
        store.agent_credential_save_token("agentx", "tok-shared", future).unwrap();

        // A row provisioned after the fetch reads the client's token.
        store.agent_credential_save("agenty", "client-1", "secret-1", "endpoint-1").unwrap();
        let y = store.agent_credential_load("agenty").unwrap().unwrap();
        assert_eq!(y.access_token, "tok-shared");
        assert_eq!(y.expires_at, future);

        // A refresh on either agent is the client's token for both.
        let later = future + 60;
        store.agent_credential_save_token("agenty", "tok-newer", later).unwrap();
        assert_eq!(store.agent_credential_load("agentx").unwrap().unwrap().access_token, "tok-newer");
    }

    #[test]
    fn saving_a_new_client_clears_that_rows_cached_token() {
        let store = shared_store();
        store.agent_credential_save("agentx", "client-1", "secret-1", "endpoint-1").unwrap();
        store.agent_credential_save_token("agentx", "tok", agentmux_common::time::now_secs() + 3600).unwrap();

        // Re-provisioned against a different client: the old client's token
        // must not be served under the new one.
        store.agent_credential_save("agentx", "client-2", "secret-2", "endpoint-2").unwrap();

        let loaded = store.agent_credential_load("agentx").unwrap().unwrap();
        assert_eq!(loaded.access_token, "");
        assert_eq!(loaded.expires_at, 0);
        assert_eq!(loaded.client_id, "client-2");
    }

    #[test]
    fn saving_the_same_client_again_keeps_its_cached_token() {
        let store = shared_store();
        store.agent_credential_save("agentx", "client-1", "secret-1", "endpoint-1").unwrap();
        let future = agentmux_common::time::now_secs() + 3600;
        store.agent_credential_save_token("agentx", "tok", future).unwrap();

        // The idempotent provisioning path names the same client again: the
        // valid cached token must survive, not force a billed refetch.
        store.agent_credential_save("agentx", "client-1", "secret-1", "endpoint-1").unwrap();

        let loaded = store.agent_credential_load("agentx").unwrap().unwrap();
        assert_eq!(loaded.access_token, "tok");
        assert_eq!(loaded.expires_at, future);
    }

    #[test]
    fn different_account_clients_do_not_share_a_token() {
        let store = shared_store();
        store.agent_credential_save("agentx", "client-1", "secret-1", "endpoint-1").unwrap();
        store.agent_credential_save("agenty", "client-2", "secret-2", "endpoint-2").unwrap();
        store.agent_credential_save_token("agentx", "tok-x", agentmux_common::time::now_secs() + 3600).unwrap();

        assert_eq!(store.agent_credential_load("agenty").unwrap().unwrap().access_token, "");
    }

    #[test]
    fn invalidating_a_token_clears_it_for_every_agent_of_the_client() {
        let store = shared_store();
        store.agent_credential_save("agentx", "client-1", "secret-1", "endpoint-1").unwrap();
        store.agent_credential_save("agenty", "client-1", "secret-1", "endpoint-1").unwrap();
        store.agent_credential_save_token("agentx", "tok", agentmux_common::time::now_secs() + 3600).unwrap();

        store.agent_credential_invalidate_token("agenty").unwrap();

        for agent in ["agentx", "agenty"] {
            let loaded = store.agent_credential_load(agent).unwrap().unwrap();
            assert_eq!(loaded.access_token, "", "{agent}");
            assert_eq!(loaded.expires_at, 0, "{agent}");
            // The provisioned identity survives: only the token was suspect.
            assert_eq!(loaded.client_id, "client-1", "{agent}");
        }
    }

    #[test]
    fn deleting_a_client_removes_its_rows_in_every_channel_and_no_other_clients() {
        let store = shared_store();
        store.agent_credential_save("agentx", "client-1", "s", "e").unwrap();
        store.agent_credential_save("agenty", "client-1", "s", "e").unwrap();
        store.agent_credential_save("agentz", "client-2", "s", "e").unwrap();
        {
            let conn = store.conn.lock().unwrap();
            conn.execute(
                "INSERT INTO db_agent_credentials (agent_id, client_id) VALUES ('local-main-x/agentx', 'client-1')",
                [],
            )
            .unwrap();
        }

        assert_eq!(store.agent_credentials_delete_client("client-1").unwrap(), 3);

        assert!(store.agent_credential_load("agentx").unwrap().is_none());
        assert!(store.agent_credential_load("agenty").unwrap().is_none());
        assert!(store.agent_credential_load("agentz").unwrap().is_some());
        // An empty client id names nothing to drop.
        assert_eq!(store.agent_credentials_delete_client("").unwrap(), 0);
    }
}
