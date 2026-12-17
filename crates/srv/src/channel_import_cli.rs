// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! `agentmux-srv channel-import`: copy accounts, agents, memory and Vault entries from another channel on this computer into
//! this one, once, with the person's yes (`agentmux channel import`; SPEC_CHANNELS_FULLY_ISOLATED_2026_12_17.md section 4).
//!
//! It runs as this program so on macOS it is the code identity the OS keychain items trust. It starts no server, and the
//! destination channel must be stopped: the server keeps what it loaded in memory, and a running one would not see the copy.

use std::io::{BufRead, IsTerminal, Write};
use std::path::{Path, PathBuf};

use rusqlite::Connection;

use crate::channel_import::{locate, run, Options, Plan, ProcessSecrets, Report, Stores, VaultFilter};
use crate::config::SecretStoreKind;

pub(crate) struct Args {
    pub from: String,
    pub accounts: bool,
    pub copy_oauth: bool,
    pub agents: bool,
    pub memory: bool,
    pub vault: Option<String>,
    pub yes: bool,
    pub secret_store: SecretStoreKind,
    pub state_dir: PathBuf,
    pub data_dir: PathBuf,
    pub home_dir: PathBuf,
}

fn open_dest(path: &Path) -> Result<Option<Connection>, String> {
    if !path.is_file() {
        return Ok(None);
    }
    let c = Connection::open(path).map_err(|e| format!("cannot open {}: {e}", path.display()))?;
    c.busy_timeout(std::time::Duration::from_secs(5)).map_err(|e| e.to_string())?;
    Ok(Some(c))
}

fn open_source(path: &Option<PathBuf>) -> Option<Connection> {
    let flags = rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX;
    path.as_ref().and_then(|p| Connection::open_with_flags(p, flags).ok())
}

fn say_plan(r: &Report, opts: &Options) {
    if opts.accounts {
        println!("  accounts: {} to copy ({} already here)", r.accounts_copied.len(), r.accounts_present);
        for s in &r.accounts_sign_in_again {
            println!("    sign in again here (a copy could sign the original out): {s}");
        }
    }
    if opts.agents {
        println!("  agents: {} to copy ({} already here)", r.agents_copied.len(), r.agents_present);
    }
    if opts.memory {
        println!("  memory: {} entries to copy ({} already here)", r.memory_copied, r.memory_present);
    }
    if opts.vault.is_some() {
        println!("  Vault: {} entries to copy ({} already here)", r.vault_copied.len(), r.vault_present);
    }
}

/// A yes from the person's own terminal, or `--yes`.
fn confirm(question: &str, yes: bool) -> Result<bool, String> {
    if yes {
        return Ok(true);
    }
    if !std::io::stdin().is_terminal() {
        return Err("this needs a yes from the person at a terminal; there is none here (--yes is theirs to type)".to_string());
    }
    print!("{question} [y/N] ");
    std::io::stdout().flush().ok();
    let mut line = String::new();
    std::io::stdin().lock().read_line(&mut line).map_err(|e| e.to_string())?;
    Ok(matches!(line.trim().to_ascii_lowercase().as_str(), "y" | "yes"))
}

pub(crate) fn run_command(args: Args) -> i32 {
    match run_inner(args) {
        Ok(code) => code,
        Err(e) => {
            eprintln!("agentmux-srv channel-import: {e}");
            1
        }
    }
}

fn run_inner(args: Args) -> Result<i32, String> {
    let vault = args.vault.as_deref().map(str::parse::<VaultFilter>).transpose()?;
    if !(args.accounts || args.agents || args.memory || vault.is_some()) {
        return Err("name what to copy: --accounts, --agents, --memory and/or --vault <all|tag:<tag>|kind:<kind>|id:<id>>".to_string());
    }
    let dest_channel = std::env::var("AGENTMUX_CHANNEL").unwrap_or_default();
    let own = agentmux_common::data_paths::owns_legacy_state;
    if args.from == dest_channel || (own(&args.from) && own(&dest_channel)) {
        return Err("that is this channel's own data (stable and the headless service share one folder): there is nothing to copy".to_string());
    }
    let source = locate::locate_source(&args.home_dir, &args.from)?;
    if args.secret_store == SecretStoreKind::File {
        crate::identity::secret_store::use_file_store(args.state_dir.join("secrets"))?;
        crate::identity::secret_sealing::enable();
    }
    let dst_store = open_dest(&args.state_dir.join("store.db"))?;
    let dst_identity = open_dest(&args.state_dir.join("identity-store.db"))?;
    let dst_objects = open_dest(&args.data_dir.join("db").join("objects.db"))?;
    if dst_store.is_none() && dst_identity.is_none() && dst_objects.is_none() {
        return Err("this channel has no data yet: start it once, stop it, then import".to_string());
    }
    let (s_store, s_identity, s_objects) = (open_source(&source.store), open_source(&source.identity), open_source(&source.objects));
    let plan = Plan {
        from: &args.from,
        src: Stores { store: s_store.as_ref(), identity: s_identity.as_ref(), objects: s_objects.as_ref() },
        dst: Stores { store: dst_store.as_ref(), identity: dst_identity.as_ref(), objects: dst_objects.as_ref() },
        dst_identities_dir: Some(args.state_dir.join("identities")),
        now_ms: std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as i64),
    };
    let secrets = ProcessSecrets { source_channel: args.from.clone(), source_secrets_dir: source.secrets_dir.clone() };
    let mut opts = Options {
        accounts: args.accounts,
        copy_oauth: args.copy_oauth,
        agents: args.agents,
        memory: args.memory,
        vault: vault.clone(),
        dry_run: true,
    };
    let counted = run(&plan, &secrets, &opts);
    println!("Copy from channel {} into this one:", args.from);
    say_plan(&counted, &opts);
    if !counted.copied_anything() {
        println!("Nothing to copy.");
        return Ok(0);
    }
    // Accounts and the Vault are each their own yes.
    if opts.accounts && !counted.accounts_copied.is_empty() && !confirm("Copy these accounts and their keys?", args.yes)? {
        opts.accounts = false;
    }
    if opts.vault.is_some() && !counted.vault_copied.is_empty() && !confirm("Copy these Vault entries (opened and sealed again for this channel)?", args.yes)? {
        opts.vault = None;
    }
    if (opts.agents || opts.memory) && !confirm("Copy the agents and memory named above?", args.yes)? {
        opts.agents = false;
        opts.memory = false;
    }
    opts.dry_run = false;
    let done = run(&plan, &secrets, &opts);
    println!("Copied: {} accounts, {} agents, {} memory entries, {} Vault entries.", done.accounts_copied.len(), done.agents_copied.len(), done.memory_copied, done.vault_copied.len());
    for s in done.accounts_unreadable.iter().chain(done.vault_unreadable.iter()).chain(done.notes.iter()) {
        println!("  skipped: {s}");
    }
    Ok(0)
}
