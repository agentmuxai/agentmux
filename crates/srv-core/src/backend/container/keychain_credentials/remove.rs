// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Removing a deleted Claude account's login from the macOS Keychain, where Claude Code keeps it on a Mac (see the
//! parent module). Only the entry named after that account's own config dir is deleted; nothing is read, searched or
//! listed.

/// Deletes the Keychain login of `config_dir` (the account's folder, written as `CLAUDE_CONFIG_DIR` holds it). An entry
/// that isn't there is done already. Nothing to do on other systems, whose login is a file in that folder. Blocking.
pub(crate) fn forget_login(config_dir: &str) -> Result<(), String> {
    // A test never opens the person's own Keychain: tests hand the clean-up a store of their own.
    if cfg!(any(test, feature = "test-support")) {
        return Ok(());
    }
    #[cfg(target_os = "macos")]
    {
        let user = super::SecurityCli::user()?;
        let service = super::service_name(config_dir);
        let (code, _) = super::SecurityCli::run(&delete_args(&service, &user), None)?;
        deleted(code)?;
        tracing::info!(service = %service, "identity.delete: no Keychain login of Claude Code is left for this account");
        Ok(())
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = config_dir;
        Ok(())
    }
}

#[cfg(any(target_os = "macos", test))]
fn delete_args<'a>(service: &'a str, user: &'a str) -> [&'a str; 5] {
    ["delete-generic-password", "-s", service, "-a", user]
}

/// What `security`'s exit code says about a delete.
#[cfg(any(target_os = "macos", test))]
fn deleted(code: i32) -> Result<(), String> {
    match code {
        // 44: errSecItemNotFound.
        0 | 44 => Ok(()),
        other => Err(format!("security exited with {other}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_delete_names_one_entry_and_an_absent_one_is_done() {
        assert_eq!(delete_args("Claude Code-credentials-0a1b2c3d", "ada"), ["delete-generic-password", "-s", "Claude Code-credentials-0a1b2c3d", "-a", "ada"]);
        assert_eq!((deleted(0), deleted(44)), (Ok(()), Ok(())));
        assert!(deleted(36).unwrap_err().contains("36"), "a locked Keychain is a failure, not a delete");
    }
}
