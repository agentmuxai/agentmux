// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! `agentmux channel import`: copy accounts, agents, memory and Vault entries from another channel on this computer, once
//! (SPEC_CHANNELS_FULLY_ISOLATED_2026_12_17.md section 4). The work is done by `agentmux-srv channel-import`, the server
//! program (the code identity the OS keychain trusts); this hands it the channel's folders and the person's terminal.

use std::process::Command;

use agentmux_common::win32::NoWindow;

use crate::{exe_dir, find_srv_in, running, settings, DataPaths};

#[derive(clap::Args, Debug)]
pub struct ChannelArgs {
    #[command(subcommand)]
    pub command: ChannelCmd,
}

#[derive(clap::Subcommand, Debug)]
pub enum ChannelCmd {
    /// Copy what you name from another channel on this computer into this one, once. It shows what it would copy and asks;
    /// accounts and the Vault are separate answers. Nothing is linked afterwards, and nothing already here is overwritten.
    Import(ImportArgs),
}

#[derive(clap::Args, Debug)]
pub struct ImportArgs {
    /// The channel to copy from (`stable`, or another channel's name).
    #[arg(long, value_name = "CHANNEL")]
    pub from: String,
    /// Accounts and their keys. A provider's own sign-in is listed to sign in again here, not copied.
    #[arg(long)]
    pub accounts: bool,
    /// With --accounts, also copy a provider's own sign-in. A copy can sign the original out when either side refreshes it.
    #[arg(long)]
    pub copy_oauth: bool,
    /// Agent definitions (not their conversations).
    #[arg(long)]
    pub agents: bool,
    /// Global Memory and agents' native memory.
    #[arg(long)]
    pub memory: bool,
    /// Vault entries: `all`, `tag:<tag>`, `kind:<kind>` or `id:<entry id>`. Each is opened and sealed again for this channel.
    #[arg(long, value_name = "FILTER")]
    pub vault: Option<String>,
    /// Answer yes to the questions. Type it yourself: it is your consent, not a script's.
    #[arg(long)]
    pub yes: bool,
}

pub(super) fn cmd_channel(paths: &DataPaths, args: &ChannelArgs) -> i32 {
    let ChannelCmd::Import(a) = &args.command;
    if let Some(server) = running(paths) {
        eprintln!(
            "{}: this channel is running (pid {}). Stop it with `agentmux stop`, import, then `agentmux start`: a running server would not see what was copied. Nothing was changed.",
            crate::invoked_name(),
            server.pid
        );
        return 1;
    }
    let isolated = std::env::var_os("AGENTMUX_HOME_OVERRIDE").is_some_and(|v| !v.is_empty());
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
    let srv = match exe_dir().and_then(|dir| find_srv_in(&dir, None)) {
        Ok(srv) => srv,
        Err(e) => {
            eprintln!("{}: {e}", crate::invoked_name());
            return 3;
        }
    };
    let mut command = Command::new(&srv);
    command.no_window().arg("channel-import").arg("--from").arg(&a.from);
    for (on, flag) in [(a.accounts, "--accounts"), (a.copy_oauth, "--copy-oauth"), (a.agents, "--agents"), (a.memory, "--memory"), (a.yes, "--yes")] {
        if on {
            command.arg(flag);
        }
    }
    if let Some(filter) = &a.vault {
        command.arg("--vault").arg(filter);
    }
    command.args(["--secret-store", store.flag(), "--state-dir"]).arg(&paths.state_dir);
    command.arg("--data-dir").arg(&paths.data_dir);
    command.arg("--home-dir").arg(&paths.home_dir);
    // The channel the secrets and rows are named for is this one, whatever the shell has exported.
    command.env("AGENTMUX_CHANNEL", &paths.channel);
    match command.status() {
        Ok(status) => status.code().unwrap_or(3),
        Err(e) => {
            eprintln!("{}: cannot run {}: {e}", crate::invoked_name(), srv.display());
            3
        }
    }
}
