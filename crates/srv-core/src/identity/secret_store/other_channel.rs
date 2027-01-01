// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Reading a secret another channel on this computer keeps, for the one-time import (`channel_import`).

use std::path::Path;

use keyring_core::Entry;
use zeroize::Zeroizing;

use super::writes::off_runtime;
use super::{account_key, credential_store, file, keychain_error, keychain_without_dialogs, SERVICE};
use crate::backend::vault::seal;
use crate::identity::secret_sealing;

/// The secret `channel` keeps for `account_id`, read where that channel keeps it: its own folder of secret files when
/// `secrets_dir` is given, else the OS keychain under that channel's account name. `Ok(None)` when it has none. Read-only, and
/// never puts the value in this process's list of values to withhold from transcripts: the caller hands it straight on.
pub(crate) fn read_in_channel(account_id: &str, channel: &str, secrets_dir: Option<&Path>) -> Result<Option<Zeroizing<String>>, String> {
    if let Some(dir) = secrets_dir {
        return read_file_in(dir, &account_key(account_id));
    }
    crate::identity::linux_keyring::refuse_while_locked()?;
    off_runtime("read", || {
        keychain_without_dialogs()?;
        credential_store()?;
        let name = super::super::keychain_names::keychain_account_in(account_id, channel);
        let entry = Entry::new(SERVICE, &name).map_err(|e| format!("keychain entry init failed: {e}"))?;
        match entry.get_password() {
            Ok(pw) => Ok(Some(Zeroizing::new(pw))),
            Err(keyring_core::Error::NoEntry) => Ok(None),
            Err(e) => Err(keychain_error("read", &e)),
        }
    })
}

/// The source's file for `key`. One it sealed with its Vault key is opened with that channel's key, which its folder
/// holds, never with this process's own.
fn read_file_in(dir: &Path, key: &str) -> Result<Option<Zeroizing<String>>, String> {
    match std::fs::read(file::path_for(dir, key)) {
        Ok(bytes) if bytes.starts_with(secret_sealing::VAULT_MARKER) => {
            let hex = file::get_optional(dir, &account_key(seal::KEY_ID))?
                .ok_or("this entry is sealed with the source channel's Vault key, which its folder does not hold")?;
            secret_sealing::vault_open_with(&seal::key_from_hex(&hex)?, &file::name_of(key), bytes).map(Some)
        }
        _ => file::get_optional(dir, key),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_source_entry_sealed_with_the_sources_vault_key_is_opened_with_that_key() {
        let dir = tempfile::tempdir().unwrap();
        let hex = Zeroizing::new("11".repeat(32));
        file::put_plain(dir.path(), &account_key(seal::KEY_ID), &hex).unwrap();
        let entry = account_key("acct-1");
        let body = secret_sealing::vault_seal(&seal::key_from_hex(&hex).unwrap(), &file::name_of(&entry), "a-test-value").unwrap();
        std::fs::write(file::path_for(dir.path(), &entry), body).unwrap();
        let read = read_in_channel("acct-1", "another", Some(dir.path())).unwrap();
        assert_eq!(read.as_deref().map(String::as_str), Some("a-test-value"));
        assert!(read_in_channel("acct-2", "another", Some(dir.path())).unwrap().is_none());
    }
}
