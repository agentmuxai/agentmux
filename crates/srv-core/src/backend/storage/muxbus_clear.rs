// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Clearing a channel's MuxBus sign-in: the keychain entries, the SQL row and the per-agent credentials, under one
//! gateway's storage scope. `Store::muxbus_clear` clears the gateway in use; `muxbus_clear_bound` clears the gateway
//! recorded in `cloud-gateway.json` when it differs, so signing out on a channel that belongs to another gateway
//! leaves none of that gateway's sign-in behind to reconnect with on a later start there.
//! `Store::muxbus_sign_ins_to_end` reads those sign-ins first, so a sign-out can end them at their sign-in services.

use std::time::Duration;

use rusqlite::{params, OptionalExtension};

use super::error::StoreError;
use super::muxbus::{
    agent_credential_prefix_for, blob_key, delete_split_tokens, lock_namespace, namespace_for, read_any_layout, read_split_settled, row_id_for, store_is_channel_local,
    MuxBusCredentials, SplitRead, GLOBAL_KEYCHAIN_NS,
};
use super::muxbus_load::adopt_host_wide_session;
use super::muxbus_lock::{lock_keychain, wait_out_busy, LOCAL_LOCK_WAIT};
use super::store::Store;
use crate::identity::secret_store;

/// Why a token the installed release holds too is left valid.
const SHARED_WITH_HOST: &str = "AgentMux's installed release on this computer uses the same sign-in, and revoking it would sign that one out too";
/// Why a token is left valid when the installed release's own could not be read.
const HOST_UNREAD: &str = "it could not be checked whether AgentMux's installed release on this computer uses the same sign-in";

/// A stored sign-in that a sign-out clears, as ending it at its sign-in service needs it.
pub struct SignInToEnd {
    /// The recorded gateway's label, for a sign-in under a gateway other than the one in use.
    pub other_gateway: Option<String>,
    /// Its sign-in service, client and refresh token, or why they could not be read.
    pub creds: Result<MuxBusCredentials, StoreError>,
    /// Why its refresh token must not be revoked.
    pub keep: Option<String>,
}

/// The refresh token stored under `ns`, in whichever layout; a torn set still gives it up when its own field is whole.
fn stored_refresh_token(ns: &str) -> Result<Option<String>, StoreError> {
    let split = read_split_settled(ns)?;
    if let Some(tokens) = read_any_layout(ns).filter(|t| !t.refresh_token.is_empty()) {
        return Ok(Some(tokens.refresh_token));
    }
    if let SplitRead::Torn { refresh: Some(refresh) } = split {
        return Ok(Some(refresh));
    }
    // Nothing found: a blob that could not be read is an error, not an absent one.
    secret_store::get_optional(&blob_key(ns)).map_err(|e| StoreError::Other(format!("muxbus: keychain read failed: {e}")))?;
    Ok(None)
}

/// Why `token`, stored under a channel's own names, must not be revoked: the installed release holds the same one (a channel
/// from before per-channel sign-in adopted it), and revoking it would sign that release out too.
fn shared_with_host(scope: Option<&str>, token: &str) -> Option<String> {
    let host = crate::muxbus::gateway::scoped_in(GLOBAL_KEYCHAIN_NS.to_string(), scope);
    if token.is_empty() || namespace_for_scope(scope) == host {
        return None;
    }
    let held = lock_namespace(&host).and_then(|_global| stored_refresh_token(&host));
    match held {
        Ok(Some(theirs)) if theirs == token => Some(SHARED_WITH_HOST.to_string()),
        Ok(_) => None,
        Err(e) => {
            tracing::warn!(error = %e, "muxbus: couldn't read the host-wide sign-in; not revoking this channel's");
            Some(HOST_UNREAD.to_string())
        }
    }
}

fn channel() -> Option<String> {
    std::env::var("AGENTMUX_CHANNEL").ok()
}

fn namespace_for_scope(scope: Option<&str>) -> String {
    crate::muxbus::gateway::scoped_in(namespace_for(channel().as_deref()), scope)
}

fn row_id_for_scope(scope: Option<&str>) -> String {
    crate::muxbus::gateway::scoped_in(row_id_for(channel().as_deref(), store_is_channel_local()), scope)
}

fn agent_credential_prefix_for_scope(scope: Option<&str>) -> String {
    crate::muxbus::gateway::scoped_prefix_in(agent_credential_prefix_for(channel().as_deref(), store_is_channel_local()), scope)
}

/// What a sign-out is told while the keyring that holds the sign-in is locked.
pub const SIGN_OUT_LOCKED: &str = "the keyring is locked: unlock the keyring first, then sign out";

impl Store {
    /// Clear the sign-in stored for the gateway recorded in `cloud-gateway.json`, when it differs from the gateway in
    /// use: the keychain entries, the SQL row and the per-agent credentials under that gateway's scope. A sign-out
    /// runs this after `muxbus_clear` and before the record is forgotten. No mismatch, nothing to clear.
    pub fn muxbus_clear_bound(&self) -> Result<(), StoreError> {
        let Some((label, scope)) = crate::muxbus::gateway::bound_mismatch() else { return Ok(()) };
        tracing::info!(bound = %label, "muxbus_clear_bound: clearing the sign-in stored for the recorded gateway");
        self.muxbus_clear_scoped(scope.as_deref())
    }

    /// The sign-ins a sign-out here clears: the gateway in use's, and the recorded gateway's when it differs. To be read
    /// before the clear. The binding is not consulted (a channel signed out by it still holds them) and nothing is written.
    pub fn muxbus_sign_ins_to_end(&self, wait: Duration) -> Vec<SignInToEnd> {
        let mut scopes = vec![(crate::muxbus::gateway::sign_in_scope(), None)];
        if let Some((label, scope)) = crate::muxbus::gateway::bound_mismatch() {
            scopes.push((scope, Some(label)));
        }
        let found = scopes.into_iter().filter_map(|(scope, other_gateway)| {
            let creds = wait_out_busy(|| self.muxbus_stored_scoped(scope.as_deref()), wait).transpose()?;
            let keep = creds.as_ref().ok().and_then(|c| shared_with_host(scope.as_deref(), &c.refresh_token));
            Some(SignInToEnd { other_gateway, creds, keep })
        });
        found.collect()
    }

    /// Where the count of sign-outs stands: taken when a sign-in or a refresh finishes, for the save that follows.
    pub fn muxbus_sign_out_mark(&self) -> u64 {
        self.muxbus_sign_outs.load(std::sync::atomic::Ordering::SeqCst)
    }

    /// Save a finished sign-in, unless the person has signed out since `mark`, however late the keychain takes it.
    pub fn muxbus_save_unless_signed_out(&self, creds: &MuxBusCredentials, mark: u64) -> Result<bool, StoreError> {
        self.muxbus_save_if(creds, mark, &|| Ok(true))
    }

    /// Save a refreshed sign-in only while the store still holds the one the refresh began with: the same account and
    /// refresh token. `Ok(false)` after a sign-out, or a sign-in made meanwhile, which stays as it is.
    pub fn muxbus_save_refreshed(&self, began_with: &MuxBusCredentials, refreshed: &MuxBusCredentials) -> Result<bool, StoreError> {
        let kept = self.muxbus_save_if(refreshed, self.muxbus_sign_out_mark(), &|| {
            // Read as the load that gave `began_with` reads it, so the two can't disagree about which entry is live.
            let held = self.muxbus_read_locked(false)?;
            Ok(held.is_some_and(|held| held.user_sub == began_with.user_sub && held.refresh_token == began_with.refresh_token))
        })?;
        if !kept {
            tracing::info!("muxbus: the stored sign-in changed while it was being refreshed and stays as it is");
        }
        Ok(kept)
    }

    /// What is stored under a gateway's scope: its sign-in service, client and refresh token. `None` with no row there.
    fn muxbus_stored_scoped(&self, scope: Option<&str>) -> Result<Option<MuxBusCredentials>, StoreError> {
        let _guard = lock_keychain(&self.muxbus_save_lock, LOCAL_LOCK_WAIT)?;
        let ns = namespace_for_scope(scope);
        let _xproc = lock_namespace(&ns)?;
        let row = {
            let conn = self.conn.lock().unwrap();
            conn.query_row(
                "SELECT cognito_domain, client_id, refresh_token, user_sub FROM db_muxbus_credentials WHERE id = ?1",
                params![row_id_for_scope(scope)],
                |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?, r.get::<_, String>(3)?)),
            )
            .optional()?
        };
        let Some((cognito_domain, client_id, column, user_sub)) = row else { return Ok(None) };
        // The keychain, then the plaintext column of a row from before it.
        let mut refresh_token = stored_refresh_token(&ns)?.unwrap_or(column);
        // A channel from before per-channel sign-in that has not copied the host-wide set yet is signed in with that one.
        if refresh_token.is_empty() && scope.is_none() && ns != GLOBAL_KEYCHAIN_NS {
            refresh_token = adopt_host_wide_session(&ns, &user_sub, false)?.map(|t| t.refresh_token).unwrap_or_default();
        }
        Ok(Some(MuxBusCredentials { cognito_domain, client_id, refresh_token, user_sub, ..Default::default() }))
    }

    pub(super) fn muxbus_clear_scoped(&self, scope: Option<&str>) -> Result<(), StoreError> {
        // Refused before anything goes: a locked keyring keeps the tokens, so removing the row would only look like a sign-out.
        if crate::identity::linux_keyring::refuse_while_locked().is_err() {
            return Err(StoreError::Other(SIGN_OUT_LOCKED.to_string()));
        }
        // reagent P1 on #2260: without this lock, a concurrent muxbus_save
        // (broker refresh or muxbus.login) can commit its keychain + SQL
        // write after this function's own delete runs, silently
        // resurrecting a credential right after the user disconnected —
        // same race class muxbus_save/muxbus_load_impl already serialize
        // against each other for.
        let _clear_guard = lock_keychain(&self.muxbus_save_lock, LOCAL_LOCK_WAIT)?;
        let ns = namespace_for_scope(scope);
        let _xproc = lock_namespace(&ns)?;
        self.muxbus_delete_scoped(scope, &ns)
    }

    /// The clear itself, for a caller that already holds the save locks.
    pub(super) fn muxbus_delete_scoped(&self, scope: Option<&str>, ns: &str) -> Result<(), StoreError> {
        // Best-effort — a missing/inaccessible keychain entry must not block
        // clearing the (still-useful) SQL row. Clears every chunk + count/gen
        // entry the Windows-only chunked layout could have written (harmless
        // no-ops on macOS/Linux, which never write it, but a pre-fix install
        // there may still have some left over — see `delete_split_tokens`),
        // plus the single combined-blob key every platform's CURRENT write
        // path (`write_single_blob` on macOS/Linux) or legacy migration
        // source (Windows) uses.
        delete_split_tokens(ns);
        let _ = secret_store::delete(&blob_key(ns));
        {
            let conn = self.conn.lock().unwrap();
            conn.execute("DELETE FROM db_muxbus_credentials WHERE id = ?1", params![row_id_for_scope(scope)])?;
        }
        // Logging out invalidates any per-agent credentials provisioned
        // under this account too. reagentx P0 on PR #2342.
        if let Err(e) = self.agent_credentials_clear_prefix(&agent_credential_prefix_for_scope(scope)) {
            tracing::warn!(error = %e, "muxbus_clear: failed to clear per-agent credentials");
        }
        Ok(())
    }
}
