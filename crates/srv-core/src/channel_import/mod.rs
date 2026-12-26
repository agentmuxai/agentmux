// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The explicit one-time import from one channel into another (`SPEC_CHANNELS_FULLY_ISOLATED_2026_12_17.md` section 4).
//!
//! A channel keeps its own sign-ins, agents, memory and Vault. The person copies what they want from another channel on
//! this computer, once, and it is theirs from then on:
//!
//! - **Copy, never link, never overwrite.** A row the destination already has is left as it is; a second import adds only
//!   what is still missing. Each copied row is noted in `db_channel_imports` (kind, id, source channel, time).
//! - **Never carried:** the cloud sign-in, LAN and WAN keys and pins, per-agent cloud credentials, people and boards
//!   reached through the cloud. Only the tables named in this module are read, so none of them can ride along.
//! - **Sign-ins that rotate** (a provider's own OAuth login, kept in files the provider's CLI refreshes) are not copied by
//!   default: a copy would sign the original out when either side refreshes. They are listed as "sign in again"; a copy is
//!   made only on an explicit choice.
//! - **The Vault is re-sealed**: an entry is opened with the source channel's Vault key and sealed again with the
//!   destination's, so no plain value is written anywhere.
//!
//! The engine works on already-open store connections and a [`Secrets`] side, so the command and the test builds' launch
//! flag share it. Nothing here asks the person: the caller does, before it calls [`run`] with `dry_run` off.

mod accounts;
mod agents_memory;
pub mod locate;
mod rows;
mod secrets;
mod vault;

#[cfg(test)]
mod tests;

use std::path::PathBuf;

use rusqlite::Connection;

pub use rows::agent_was_imported;
#[cfg(any(test, feature = "test-support"))]
pub(crate) use rows::record_agent_import;
pub use secrets::{ProcessSecrets, Secrets};

/// Which Vault entries to copy.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VaultFilter {
    All,
    /// Entries carrying this tag.
    Tag(String),
    /// Entries of this kind (`login`, `api-key`, ...).
    Kind(String),
    /// One entry, by id.
    Id(String),
}

impl std::str::FromStr for VaultFilter {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, String> {
        let s = s.trim();
        if s.eq_ignore_ascii_case("all") {
            return Ok(Self::All);
        }
        match s.split_once(':') {
            Some(("tag", v)) if !v.is_empty() => Ok(Self::Tag(v.to_string())),
            Some(("kind", v)) if !v.is_empty() => Ok(Self::Kind(v.to_string())),
            Some(("id", v)) if !v.is_empty() => Ok(Self::Id(v.to_string())),
            _ => Err(format!("{s:?} is not a Vault filter: use `all`, `tag:<tag>`, `kind:<kind>` or `id:<entry id>`")),
        }
    }
}

/// What to copy.
#[derive(Debug, Clone, Default)]
pub struct Options {
    /// Accounts: the rows and, for an API-key account, its key.
    pub accounts: bool,
    /// Also copy a provider's own sign-in (it may sign the original out). Off: those accounts are listed as "sign in again".
    pub copy_oauth: bool,
    /// Agent definitions.
    pub agents: bool,
    /// Global Memory entries and agents' native memory.
    pub memory: bool,
    /// Vault entries matching the filter.
    pub vault: Option<VaultFilter>,
    /// Count what would be copied; read and write nothing.
    pub dry_run: bool,
}

/// One side's open stores: any of them may be absent (a channel that never ran has no file).
#[derive(Clone, Copy, Default)]
pub struct Stores<'a> {
    /// `store.db`: accounts, Global Memory, scheduled jobs.
    pub store: Option<&'a Connection>,
    /// `identity-store.db`: agent links, the Vault, memory bundles.
    pub identity: Option<&'a Connection>,
    /// `objects.db`: agent definitions.
    pub objects: Option<&'a Connection>,
}

/// Where a copy goes and what names it.
pub struct Plan<'a> {
    /// The channel copied from, as noted on each row.
    pub from: &'a str,
    pub src: Stores<'a>,
    pub dst: Stores<'a>,
    /// The destination's folder for an account's own sign-in files (`identities/`), for an explicit copy of one.
    pub dst_identities_dir: Option<PathBuf>,
    pub now_ms: i64,
}

/// What one import did (or, on a dry run, would do). Labels are for the person's terminal and hold no secret.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Report {
    /// Each account's connection record that was (or would be) copied, as `<provider>: <name>`.
    pub connections_copied: Vec<String>,
    pub connections_present: usize,
    /// A provider's own sign-in left for the person to do again here, as `<provider>: <name>`.
    pub connections_sign_in_again: Vec<String>,
    pub connections_unreadable: Vec<String>,
    pub agents_copied: Vec<String>,
    pub agents_present: usize,
    pub memory_copied: usize,
    pub memory_present: usize,
    pub vault_copied: Vec<String>,
    pub vault_present: usize,
    pub vault_unreadable: Vec<String>,
    /// Anything that stopped a whole group, in the person's words.
    pub notes: Vec<String>,
}

impl Report {
    pub fn copied_anything(&self) -> bool {
        !self.connections_copied.is_empty()
            || !self.agents_copied.is_empty()
            || self.memory_copied > 0
            || !self.vault_copied.is_empty()
    }
}

/// Copy what `opts` names from `plan.src` into `plan.dst`. Never fails as a whole: a row or group that cannot be copied is
/// named in the report and the rest goes on.
pub fn run(plan: &Plan, secrets: &dyn Secrets, opts: &Options) -> Report {
    let mut report = Report::default();
    let mut vault = vault::Keys::new(secrets, opts.dry_run);
    if opts.accounts {
        accounts::copy(plan, secrets, &mut vault, opts, &mut report);
    }
    if opts.agents {
        agents_memory::copy_agents(plan, opts, &mut report);
    }
    if opts.memory {
        agents_memory::copy_memory(plan, opts, &mut report);
    }
    if let Some(filter) = &opts.vault {
        vault::copy(plan, &mut vault, filter, opts, &mut report);
    }
    report
}
