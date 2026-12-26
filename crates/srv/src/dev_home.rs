// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A srv built from source and started by hand stays off the person's own AgentMux home.
//!
//! The rule is the launcher's (`agentmux_common::dev_home_guard`). srv needs it too: started without a launcher it opens
//! `~/.agentmux` by itself, and its schema setup and migrations move the stores ahead of the installed AgentMux. What starts
//! srv in a dev build (`task dev`) has said which home to use, so this passes.

use std::ffi::OsString;

use crate::config::{CliArgs, SrvCommand};

/// Exits with one line on stderr when this start would write to the person's own home from a build folder. Called before
/// srv's first write: a headless start's key file, the logs.
pub fn refuse_or_continue() {
    if writes_data(std::env::args_os()) {
        agentmux_common::dev_home_guard::refuse_or_continue_current_exe();
    }
}

/// Whether srv started with `args` opens the stores to write: the server and the migrations. `--help`, `--version` and words
/// srv doesn't know are `load_config`'s to answer; `migrate --verify` and a fork-slug plan only read. `--list` and `--dry-run`
/// count, since they open the stores the way the server does, schema setup included.
fn writes_data(args: impl IntoIterator<Item = OsString>) -> bool {
    let Ok(cli) = <CliArgs as clap::Parser>::try_parse_from(args) else { return false };
    match cli.command {
        None => true,
        Some(SrvCommand::Migrate { verify, .. }) => !verify,
        Some(SrvCommand::MigrateForkSlugs { apply, rollback, restore, .. }) => apply || rollback.is_some() || restore.is_some(),
        Some(_) => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn writes(words: &[&str]) -> bool {
        writes_data(std::iter::once("agentmux-srv").chain(words.iter().copied()).map(OsString::from))
    }

    #[test]
    fn the_server_and_the_migrations_are_asked_and_what_only_reads_is_not() {
        for words in [
            &[][..],
            &["--headless"],
            &["--wavedata", "/tmp/x"],
            &["migrate"],
            &["migrate", "--prepare"],
            &["migrate", "--list"],
            &["migrate", "--dry-run"],
        ] {
            assert!(writes(words), "{words:?}");
        }
        for words in [&["--help"][..], &["--version"], &["migrate", "--verify"], &["migrate", "--help"], &["--no-such-word"]] {
            assert!(!writes(words), "{words:?}");
        }
    }
}
