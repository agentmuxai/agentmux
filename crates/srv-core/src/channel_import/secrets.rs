// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The secrets side of an import: reading the source channel's, writing the destination's.

use std::path::PathBuf;

use zeroize::Zeroizing;

use crate::backend::vault::seal::Key;

/// Where the two channels' secrets are. A value read here is never logged or printed by the importer.
pub trait Secrets {
    /// The secret kept for account id `account_id` in the source channel; `Ok(None)` when it keeps none.
    fn source_secret(&self, account_id: &str) -> Result<Option<Zeroizing<String>>, String>;
    /// Keep `secret` for `account_id` in the destination channel. Returns whether this call created the entry.
    fn dest_put(&self, account_id: &str, secret: &str) -> Result<bool, String>;
    /// Remove a destination entry created by this import.
    fn dest_delete(&self, account_id: &str) -> Result<(), String>;
    /// The source channel's Vault key (to open its entries).
    fn source_vault_key(&self) -> Result<Key, String>;
    /// The destination channel's Vault key (to seal copies).
    fn dest_vault_key(&self) -> Result<Key, String>;
}

/// The real thing: the destination is this process's channel (its secret store is the process's), the source is another
/// channel on this computer, read from the OS keychain under that channel's names or from its own folder of secret files.
pub struct ProcessSecrets {
    pub source_channel: String,
    /// The source's folder of secret files, when it keeps them there instead of in the OS keychain.
    pub source_secrets_dir: Option<PathBuf>,
}

impl Secrets for ProcessSecrets {
    fn source_secret(&self, account_id: &str) -> Result<Option<Zeroizing<String>>, String> {
        crate::identity::secret_store::read_in_channel(account_id, &self.source_channel, self.source_secrets_dir.as_deref())
    }

    fn dest_put(&self, account_id: &str, secret: &str) -> Result<bool, String> {
        let new = match crate::identity::secret_store::get_optional(account_id) {
            Ok(value) => value.is_none(),
            Err(error) if crate::identity::secret_store::is_needs_consent(&error) => false,
            Err(error) => return Err(error),
        };
        crate::identity::secret_store::put(account_id, secret)?;
        Ok(new)
    }

    fn dest_delete(&self, account_id: &str) -> Result<(), String> {
        crate::identity::secret_store::delete(account_id)
    }

    fn source_vault_key(&self) -> Result<Key, String> {
        match self.source_secret(crate::backend::vault::seal::KEY_ID)? {
            Some(hex) => crate::backend::vault::seal::key_from_hex(&hex),
            None => Err(format!("channel {} has no Vault key to open its entries with", self.source_channel)),
        }
    }

    fn dest_vault_key(&self) -> Result<Key, String> {
        // Never made here: a new key could not open what an old one sealed. A caller that may have one made (the server's
        // start) does it first, by the Vault's own rule, and this finds it read.
        crate::backend::vault::seal::key(false).map_err(|_| {
            "this channel has no Vault key yet: start it once, stop it, then import".to_string()
        })
    }
}
