// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A sign-in value the CLI has just refreshed is hidden from transcripts within moments of the write, not at the
//! next account tick.
//!
//! The values in an account's sign-in file are withheld where srv reads the file (`oauth_probe`), which the spawn
//! check and the 15 s account tick do. A CLI renews its tokens in between, so [`start`] watches each account's
//! sign-in file (Claude's `.credentials.json`, Codex's and Grok's `auth.json`, Muse's `muse/auth.json`) through the
//! shared [`FsWatchPool`] and reads the file again when it changes, whether the CLI writes it in place or replaces it
//! (a temp file renamed over it). The accounts followed are read again every [`RECONCILE`], so an account that is added
//! or deleted is followed or let go. It only reads: it never writes a sign-in file or logs a value.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use tokio::sync::broadcast::error::{RecvError, TryRecvError};

use crate::backend::fs_watch::{FsWatchEventKind, FsWatchPool, Subscription};
use crate::backend::providers::resolve_provider_alias;
use crate::backend::storage::store::{SecretRef, Store};
use crate::identity::resolver::{probe_oauth_status, sign_in_file};

/// How often the accounts to follow are read again.
const RECONCILE: Duration = Duration::from_secs(15);

/// How long a burst of events (a file written in pieces, or replaced) settles before the file is read.
const SETTLE: Duration = Duration::from_millis(150);

/// A sign-in file followed, and what it is.
struct Followed {
    provider: String,
    dir: String,
    account_id: String,
    subscription: Subscription,
}

/// `path` as the pool reports it: the directory made canonical (the pool watches the canonical directory).
fn normal(path: &Path) -> PathBuf {
    let canonical_parent = path.parent().and_then(|p| p.canonicalize().ok());
    match (canonical_parent, path.file_name()) {
        (Some(parent), Some(name)) => parent.join(name),
        _ => path.to_path_buf(),
    }
}

/// The sign-in files of every account that keeps its sign-in in a config dir: file -> (provider, dir).
fn wanted(accounts: &Store) -> HashMap<PathBuf, (String, String, String)> {
    let mut out = HashMap::new();
    for account in accounts.identity_list(None).unwrap_or_default() {
        let SecretRef::OAuthConfigDir { dir } = &account.secret_ref else { continue };
        let provider = resolve_provider_alias(&account.provider).to_string();
        if let Some(file) = sign_in_file(&provider, Path::new(dir)) {
            out.insert(normal(&file), (provider, dir.clone(), account.id.clone()));
        }
    }
    out
}

/// Follows the files in `wanted` and lets go of the ones no longer in it. Returns the files it
/// started following, so the caller can seal one that is already there: a fresh login is written
/// before the account row is persisted, and a pre-upgrade plaintext file has no journal row, so
/// neither would see a later event (and both would stay readable at rest until a launch).
fn reconcile(pool: &Arc<FsWatchPool>, wanted: HashMap<PathBuf, (String, String, String)>, followed: &mut HashMap<PathBuf, Followed>) -> Vec<(String, String, String)> {
    let gone: Vec<PathBuf> = followed.keys().filter(|file| !wanted.contains_key(*file)).cloned().collect();
    for file in gone {
        if let Some(f) = followed.remove(&file) {
            pool.unsubscribe(f.subscription);
        }
    }
    let mut added = Vec::new();
    for (file, (provider, dir, account_id)) in wanted {
        if !followed.contains_key(&file) {
            added.push((provider.clone(), dir.clone(), account_id.clone()));
        }
        followed
            .entry(file.clone())
            .or_insert_with(|| Followed { subscription: pool.subscribe_file(&file), provider, dir, account_id });
    }
    added
}

/// Seals files that were already present when they were first followed (see `reconcile`).
async fn seal_new(files: Vec<(String, String, String)>, secrets: Arc<Store>) {
    if files.is_empty() {
        return;
    }
    let _ = tokio::task::spawn_blocking(move || {
        for (provider, dir, account_id) in files {
            let _ = crate::identity::signin_seal::resync(&secrets, &provider, &account_id, Path::new(&dir));
        }
    })
    .await;
}

/// Reads each of `files` once, which withholds what is in it, and re-seals a
/// harness file the CLI just rewrote (the sealed-sign-in design).
async fn look(files: HashSet<PathBuf>, followed: &HashMap<PathBuf, Followed>, secrets: Arc<Store>) {
    let looks: Vec<(String, String, String)> = files
        .iter()
        .filter_map(|f| followed.get(f))
        .map(|f| (f.provider.clone(), f.dir.clone(), f.account_id.clone()))
        .collect();
    let _ = tokio::task::spawn_blocking(move || {
        let now = agentmux_common::time::now_ms();
        for (provider, dir, account_id) in looks {
            probe_oauth_status(&provider, &dir, now);
            let _ = crate::identity::signin_seal::resync(&secrets, &provider, &account_id, Path::new(&dir));
        }
    })
    .await;
}

/// Says which account-home paths a running agent is bound to, so the 15 s
/// reconcile can release a file whose last run ended.
pub type InUse = Arc<dyn Fn() -> HashSet<String> + Send + Sync>;

async fn look_removed(files: HashSet<PathBuf>, followed: &HashMap<PathBuf, Followed>, secrets: Arc<Store>) {
    let looks: Vec<(String, String, String)> = files
        .iter()
        .filter_map(|f| followed.get(f))
        .map(|f| (f.provider.clone(), f.dir.clone(), f.account_id.clone()))
        .collect();
    let _ = tokio::task::spawn_blocking(move || {
        for (provider, dir, account_id) in looks {
            crate::identity::signin_seal::forget_if_signed_out(&secrets, &provider, &account_id, Path::new(&dir));
        }
    })
    .await;
}

/// `accounts` is where the account rows live; `secrets` is the identity store, which holds the sealed sign-ins
/// and the Vault key's tables. They are different stores in production (`state.id_store` and
/// `state.identity_store`), and only the identity store has the tables this module writes.
async fn run(pool: Arc<FsWatchPool>, accounts: Arc<Store>, secrets: Arc<Store>, in_use: InUse) {
    // events() before the first subscription, or a change landing between them is missed.
    let mut events = pool.events();
    let mut followed: HashMap<PathBuf, Followed> = HashMap::new();
    let added = reconcile(&pool, wanted(&accounts), &mut followed);
    seal_new(added, secrets.clone()).await;
    let mut tick = tokio::time::interval(RECONCILE);
    tick.tick().await;
    loop {
        let mut changed: HashSet<PathBuf> = HashSet::new();
        let mut removed: HashSet<PathBuf> = HashSet::new();
        tokio::select! {
            _ = tick.tick() => {
                let accounts = accounts.clone();
                let tick_secrets = secrets.clone();
                let in_use = in_use.clone();
                if let Ok(now_wanted) = tokio::task::spawn_blocking(move || {
                    let wanted = wanted(&accounts);
                    crate::identity::signin_seal::release_unused(&tick_secrets, &in_use());
                    wanted
                }).await {
                    let added = reconcile(&pool, now_wanted, &mut followed);
                    seal_new(added, secrets.clone()).await;
                }
                continue;
            }
            event = events.recv() => match event {
                Ok(e) if matches!(e.kind, FsWatchEventKind::Created | FsWatchEventKind::Modified | FsWatchEventKind::Other) => {
                    changed.insert(normal(&e.path));
                }
                Ok(e) if e.kind == FsWatchEventKind::Removed => {
                    removed.insert(normal(&e.path));
                }
                Ok(_) => continue,
                Err(RecvError::Lagged(_)) => changed.extend(followed.keys().cloned()),
                Err(RecvError::Closed) => break,
            },
        }
        // A burst settles, then each file that changed is read once.
        tokio::time::sleep(SETTLE).await;
        loop {
            match events.try_recv() {
                Ok(e) => match e.kind {
                    FsWatchEventKind::Removed => {
                        removed.insert(normal(&e.path));
                    }
                    _ => {
                        changed.insert(normal(&e.path));
                    }
                },
                Err(TryRecvError::Lagged(_)) => changed.extend(followed.keys().cloned()),
                Err(_) => break,
            }
        }
        changed.retain(|file| followed.contains_key(file));
        removed.retain(|file| followed.contains_key(file) && !changed.contains(file));
        if !removed.is_empty() {
            look_removed(removed, &followed, secrets.clone()).await;
        }
        if !changed.is_empty() {
            look(changed, &followed, secrets.clone()).await;
        }
    }
}

/// Starts following the sign-in files of the accounts in `accounts`; `secrets` is the identity store.
/// Needs a running tokio runtime.
pub fn start(pool: Arc<FsWatchPool>, accounts: Arc<Store>, secrets: Arc<Store>, in_use: InUse) {
    tokio::spawn(run(pool, accounts, secrets, in_use));
}

#[cfg(test)]
#[path = "sign_in_watch_tests.rs"]
mod tests;
