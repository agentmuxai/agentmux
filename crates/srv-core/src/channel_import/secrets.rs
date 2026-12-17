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
    /// Keep `secret` for `account_id` in the destination channel.
    fn dest_put(&self, account_id: &str, secret: &str) -> Result<(), String>;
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
    /// Whether a destination with no Vault key may be given one. Only a caller that has already told the process about any
    /// sealed data the destination holds (the server's start does) may say yes: a new key could not open that data.
    pub may_make_dest_key: bool,
}

impl Secrets for ProcessSecrets {
    fn source_secret(&self, account_id: &str) -> Result<Option<Zeroizing<String>>, String> {
        crate::identity::secret_store::read_in_channel(account_id, &self.source_channel, self.source_secrets_dir.as_deref())
    }

    fn dest_put(&self, account_id: &str, secret: &str) -> Result<(), String> {
        crate::identity::secret_store::put(account_id, secret)
    }

    fn source_vault_key(&self) -> Result<Key, String> {
        match self.source_secret(crate::backend::vault::seal::KEY_ID)? {
            Some(hex) => crate::backend::vault::seal::key_from_hex(&hex),
            None => Err(format!("channel {} has no Vault key to open its entries with", self.source_channel)),
        }
    }

    fn dest_vault_key(&self) -> Result<Key, String> {
        if self.may_make_dest_key {
            return crate::backend::vault::seal::key(true);
        }
        crate::backend::vault::seal::key(false).map_err(|_| {
            "this channel has no Vault key yet, and a new one is made only when it starts: start it once, stop it, then import".to_string()
        })
    }
}
