// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Reading a secret another channel on this computer keeps, for the one-time import (`channel_import`).

use std::path::Path;

use keyring_core::Entry;
use zeroize::Zeroizing;

use super::writes::off_runtime;
use super::{account_key, credential_store, file, keychain_error, keychain_without_dialogs, SERVICE};

/// The secret `channel` keeps for `account_id`, read where that channel keeps it: its own folder of secret files when
/// `secrets_dir` is given, else the OS keychain under that channel's account name. `Ok(None)` when it has none. Read-only, and
/// never puts the value in this process's list of values to withhold from transcripts: the caller hands it straight on.
pub(crate) fn read_in_channel(account_id: &str, channel: &str, secrets_dir: Option<&Path>) -> Result<Option<Zeroizing<String>>, String> {
    if let Some(dir) = secrets_dir {
        return file::get_optional(dir, &account_key(account_id));
    }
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
