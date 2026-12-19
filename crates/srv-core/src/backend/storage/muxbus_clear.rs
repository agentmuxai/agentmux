// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Clearing a channel's MuxBus sign-in: the keychain entries, the SQL row and the per-agent credentials, under one
//! gateway's storage scope. `Store::muxbus_clear` clears the gateway in use; `muxbus_clear_bound` clears the gateway
//! recorded in `cloud-gateway.json` when it differs, so signing out on a channel that belongs to another gateway
//! leaves none of that gateway's sign-in behind to reconnect with on a later start there.

use rusqlite::params;

use super::error::StoreError;
use super::muxbus::{agent_credential_prefix_for, blob_key, delete_split_tokens, lock_namespace, namespace_for, row_id_for, store_is_channel_local};
use super::muxbus_lock::{lock_keychain, LOCAL_LOCK_WAIT};
use super::store::Store;
use crate::identity::secret_store;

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

impl Store {
    /// Clear the sign-in stored for the gateway recorded in `cloud-gateway.json`, when it differs from the gateway in
    /// use: the keychain entries, the SQL row and the per-agent credentials under that gateway's scope. A sign-out
    /// runs this after `muxbus_clear` and before the record is forgotten. No mismatch, nothing to clear.
    pub fn muxbus_clear_bound(&self) -> Result<(), StoreError> {
        let Some((label, scope)) = crate::muxbus::gateway::bound_mismatch() else { return Ok(()) };
        tracing::info!(bound = %label, "muxbus_clear_bound: clearing the sign-in stored for the recorded gateway");
        self.muxbus_clear_scoped(scope.as_deref())
    }

    pub(super) fn muxbus_clear_scoped(&self, scope: Option<&str>) -> Result<(), StoreError> {
        // reagent P1 on #2260: without this lock, a concurrent muxbus_save
        // (broker refresh or muxbus.login) can commit its keychain + SQL
        // write after this function's own delete runs, silently
        // resurrecting a credential right after the user disconnected —
        // same race class muxbus_save/muxbus_load_impl already serialize
        // against each other for.
        let _clear_guard = lock_keychain(&self.muxbus_save_lock, LOCAL_LOCK_WAIT)?;
        let ns = namespace_for_scope(scope);
        let _xproc = lock_namespace(&ns)?;
        // Best-effort — a missing/inaccessible keychain entry must not block
        // clearing the (still-useful) SQL row. Clears every chunk + count/gen
        // entry the Windows-only chunked layout could have written (harmless
        // no-ops on macOS/Linux, which never write it, but a pre-fix install
        // there may still have some left over — see `delete_split_tokens`),
        // plus the single combined-blob key every platform's CURRENT write
        // path (`write_single_blob` on macOS/Linux) or legacy migration
        // source (Windows) uses.
        delete_split_tokens(&ns);
        let _ = secret_store::delete(&blob_key(&ns));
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
