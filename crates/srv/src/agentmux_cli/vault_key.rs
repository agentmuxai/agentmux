// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! `agentmux vault-key`: back up the Vault key to a password-protected `.vaultkey` file, or restore it
//! from one (`SPEC_VAULT_KEY_BACKUP_AND_RESTORE_2026_12_14.md`). The work is done by `agentmux-srv
//! vault-key` (the server program, the code identity the OS keychain trusts); this hands it the
//! channel's paths, the server's secret store, and the person's terminal.

use std::path::PathBuf;
use std::process::Command;

use agentmux_common::win32::NoWindow;

use crate::{exe_dir, find_srv_in, running, settings, DataPaths};

#[derive(clap::Args, Debug)]
pub struct VaultKeyArgs {
    #[command(subcommand)]
    pub command: VaultKeyCmd,
}

#[derive(clap::Subcommand, Debug)]
pub enum VaultKeyCmd {
    /// Back up the Vault key to a password-protected file (.vaultkey). It opens the Vault and this
    /// machine's sealed keys (its LAN/WAN identity and pins) when restored; it is not a backup of the
    /// entries or the data.
    Backup {
        /// The backup file to write.
        #[arg(value_name = "FILE")]
        file: PathBuf,
        /// A file whose first line is the passphrase, instead of typing it at the terminal.
        #[arg(long, value_name = "FILE")]
        passphrase_file: Option<PathBuf>,
    },
    /// Restore the Vault key from a backup file: checked against every sealed row on this machine
    /// before it is stored. Stop AgentMux Headless first (`agentmux stop`), then start it again.
    Restore {
        /// The backup file to read.
        #[arg(value_name = "FILE")]
        file: PathBuf,
        /// A file whose first line is the passphrase, instead of typing it at the terminal.
        #[arg(long, value_name = "FILE")]
        passphrase_file: Option<PathBuf>,
    },
}

pub(super) fn cmd_vault_key(paths: &DataPaths, args: &VaultKeyArgs) -> i32 {
    let (action, file, passphrase_file) = match &args.command {
        VaultKeyCmd::Backup { file, passphrase_file } => ("backup", file, passphrase_file),
        VaultKeyCmd::Restore { file, passphrase_file } => ("restore", file, passphrase_file),
    };
    // An isolated home (--home) keeps its secrets in its own files, never the person's keychain.
    let isolated = std::env::var_os(HOME_VAR).is_some_and(|v| !v.is_empty());
    let store = if isolated {
        settings::SecretStore::File
    } else {
        match settings::read(&paths.instance_dir) {
            Ok(s) => s.secret_store,
            Err(e) => {
                eprintln!("{}: {e}", crate::invoked_name());
                return 3;
            }
        }
    };
    if action == "restore" {
        if let Some(server) = running(paths) {
            eprintln!(
                "{}: AgentMux Headless is running (pid {}). Stop it with `agentmux stop`, restore the Vault key, then `agentmux start` so it starts with the restored key. Nothing was changed.",
                crate::invoked_name(),
                server.pid
            );
            return 1;
        }
    }
    let srv = match exe_dir().and_then(|dir| find_srv_in(&dir, None)) {
        Ok(srv) => srv,
        Err(e) => {
            eprintln!("{}: {e}", crate::invoked_name());
            return 3;
        }
    };
    let mut command = Command::new(&srv);
    command.no_window().arg("vault-key").arg(action).arg(file);
    command.args(["--secret-store", store.flag(), "--shared-dir"]).arg(&paths.shared_dir);
    command.arg("--data-dir").arg(&paths.data_dir);
    command.arg("--instance-dir").arg(&paths.instance_dir);
    command.arg("--home-dir").arg(&paths.home_dir);
    if let Some(pf) = passphrase_file {
        command.arg("--passphrase-file").arg(pf);
    }
    match command.status() {
        Ok(status) => status.code().unwrap_or(3),
        Err(e) => {
            eprintln!("{}: cannot run {}: {e}", crate::invoked_name(), srv.display());
            3
        }
    }
}

/// The root override the server's paths read (the CLI's `context` keeps only this one).
const HOME_VAR: &str = "AGENTMUX_HOME_OVERRIDE";
