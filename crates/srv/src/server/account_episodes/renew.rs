// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A repeat sign-in of an account already held renews the login its agents are on, so none of them moves. No path
//! here removes the newest working sign-in: it is moved, or its login stays.

use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use crate::backend::storage::store::{IdentityAccount, SecretRef};
use crate::identity::account_merge::Merge;
use crate::identity::resolver::{oauth_status, probe_oauth_status, OAuthProbeStatus};
use crate::server::AppState;

use super::{canonical, moves::signed_in};

/// A lock of the CLI older than this was left by a process that ended.
const STALE_LOCK: Duration = Duration::from_secs(60);
const LOCK_TRIES: u32 = 35;
const LOCK_WAIT: Duration = Duration::from_millis(200);

/// When the person last signed in to this login. Stored, and not read from the file: a token refresh rewrites the
/// file and must not pass for a newer sign-in.
fn signed_in_at(a: &IdentityAccount) -> i64 {
    a.context.get("signed_in_at").and_then(|v| v.as_i64()).unwrap_or(0).max(a.created_at)
}

fn set_signed_in_at(state: &AppState, id: &str, at: i64) {
    for store in [&state.id_store, &state.identity_store] {
        if let Err(e) = store.identity_set_signed_in_at(id, at) {
            tracing::warn!(target: "identity", error = %e, "identity.merge: could not save when a login was signed in");
        }
    }
}

/// The person just signed in to `id`.
pub(super) fn record_sign_in(state: &AppState, id: &str) {
    set_signed_in_at(state, id, agentmux_common::time::now_ms());
}

/// What the merge of one account does.
pub(super) enum Plan {
    /// Keep this login and remove the others, but not the one named: its sign-in is still to be moved.
    Keep(Merge, Option<String>),
    /// The newer sign-in can't be moved now: every login stays. Each one in `logins` should stay on `kept`.
    Wait { kept: String, logins: Vec<String> },
}

/// Whether a newer sign-in of this provider can be moved: not Claude on macOS (the Keychain, never read), and not one
/// sealed at rest, which may have no file. For those the merge keeps the newest login, as planned.
fn movable(provider: &str) -> bool {
    !(provider == "claude" && cfg!(target_os = "macos")) && !crate::identity::signin_seal::seals(provider)
}

/// How many agents hold the merge to this login.
pub(super) fn held(state: &AppState, a: &IdentityAccount) -> usize {
    if !movable(&canonical(&a.provider)) {
        return 0;
    }
    super::merge::agents_on(state, &a.id).len()
}

/// `planned` keeps the newest login. Keep the login most agents are on instead, with the newest sign-in moved into
/// its folder first.
pub(super) fn in_place(state: &AppState, all: &mut [IdentityAccount], planned: Merge) -> Plan {
    let ids: Vec<String> = std::iter::once(&planned.keep).chain(&planned.drop).cloned().collect();
    let Some(provider) = all.iter().find(|a| a.id == planned.keep).map(|a| canonical(&a.provider)) else { return Plan::Keep(planned, None) };
    if !movable(&provider) {
        return Plan::Keep(planned, None);
    }
    read_again(state, &provider, all, &ids);
    let logins: Vec<&IdentityAccount> = ids.iter().filter_map(|id| all.iter().find(|a| a.id == *id)).collect();
    let Some(home) = logins.iter().copied().max_by_key(|a| (held(state, a), signed_in(&a.status), a.created_at, a.id.clone())) else {
        return Plan::Keep(planned, None);
    };
    // The newest working sign-in: the one the person made last (a tie stays put).
    let newest = logins
        .iter()
        .copied()
        .filter(|a| signed_in(&a.status))
        .filter_map(|a| dir_of(a).and_then(|d| written(&provider, d).map(|at| (a, d, at))))
        .max_by_key(|(a, _, _)| (signed_in_at(a), a.id == home.id));
    let (Some((source, from, from_at)), Some(home_dir)) = (newest, dir_of(home)) else { return Plan::Keep(planned, None) };
    let others = |keep: &str| {
        let mut others: Vec<String> = ids.iter().filter(|id| id.as_str() != keep).cloned().collect();
        others.sort();
        others
    };
    let keeping = |keep: &IdentityAccount, hold: Option<String>| Plan::Keep(Merge { keep: keep.id.clone(), drop: others(&keep.id) }, hold);
    // No agent holds the merge anywhere: the newest sign-in's login is simply the one kept.
    if held(state, home) == 0 {
        return keeping(source, None);
    }
    if source.id == home.id || from == home_dir {
        return keeping(home, None);
    }
    if super::merge::pane_runs_on(state, &source.id) {
        // In use, so its file stays. Agents of a signed-in login change over to it after their turn and it is removed
        // only once the file has moved; a signed-out login changes over to this one instead.
        return match signed_in(&home.status) {
            true => keeping(home, Some(source.id.clone())),
            false => keeping(source, None),
        };
    }
    let to_at = written(&provider, home_dir);
    // Asked again once the CLI's locks are held: a sign-in may have landed in either folder meanwhile.
    let unchanged = || {
        let account = super::merge::key_of(home);
        account.is_some() && account == super::merge::key_of(source) && written(&provider, from) == Some(from_at) && written(&provider, home_dir) == to_at
    };
    // Marked before the move: a stop in between leaves the file where the next pass still finds it.
    set_status(state, &home.id, oauth_status::VALID);
    if let Err(e) = move_sign_in(&provider, Path::new(from), Path::new(home_dir), &unchanged) {
        set_status(state, &home.id, &home.status);
        tracing::warn!(target: "identity", provider = %provider, error = %e, "identity.merge: the new sign-in could not be moved to the login kept");
        // A pane is sent to `home` only while it holds the same account and a sign-in that works.
        let account = super::merge::key_of(home);
        let usable = signed_in(&home.status) && account.is_some() && account == super::merge::key_of(source);
        return Plan::Wait { kept: home.id.clone(), logins: if usable { others(&home.id) } else { Vec::new() } };
    }
    // `home` holds that sign-in now, and so its time: an older one left over never replaces it.
    let at = signed_in_at(source);
    set_signed_in_at(state, &home.id, at);
    // Its tokens are kept out of transcripts, and its agents stop showing signed out.
    let _ = probe_oauth_status(&provider, home_dir, agentmux_common::time::now_ms());
    super::after_sign_in(&home.id);
    tracing::info!(target: "identity", provider = %provider, "identity.merge: a login was renewed in place by a newer sign-in");
    let plan = keeping(home, None);
    let renewed = home.id.clone();
    // The pass goes on with what is on disk now.
    if let Some(login) = all.iter_mut().find(|a| a.id == renewed) {
        login.status = oauth_status::VALID.to_string();
        if !login.context.is_object() {
            login.context = serde_json::json!({});
        }
        login.context["signed_in_at"] = at.into();
    }
    plan
}

/// A stop between a move and its status leaves the file in a login that still says signed out: read it again, before
/// anything is removed.
fn read_again(state: &AppState, provider: &str, all: &mut [IdentityAccount], ids: &[String]) {
    let holds = |a: &IdentityAccount| dir_of(a).is_some_and(|d| written(provider, d).is_some());
    // A move leaves one login with no file; the status read of this pass may already call that one signed out.
    let group: Vec<(bool, bool)> = all.iter().filter(|a| ids.contains(&a.id)).map(|a| (holds(a), signed_in(&a.status))).collect();
    if !group.iter().any(|(file, _)| !file) || group.iter().any(|(file, signed)| *file && *signed) {
        return;
    }
    for a in all.iter_mut().filter(|a| ids.contains(&a.id) && !signed_in(&a.status)) {
        let read = dir_of(a).and_then(|d| probe_oauth_status(provider, d, agentmux_common::time::now_ms()));
        if matches!(read, Some(OAuthProbeStatus::Valid | OAuthProbeStatus::Expired)) {
            set_status(state, &a.id, oauth_status::VALID);
            a.status = oauth_status::VALID.to_string();
        }
    }
}

fn set_status(state: &AppState, id: &str, status: &str) {
    for store in [&state.id_store, &state.identity_store] {
        if let Err(e) = store.identity_set_status(id, status) {
            tracing::warn!(target: "identity", error = %e, "identity.merge: could not save a login's status");
        }
    }
}

fn dir_of(a: &IdentityAccount) -> Option<&str> {
    match &a.secret_ref {
        SecretRef::OAuthConfigDir { dir } => Some(dir.as_str()),
        _ => None,
    }
}

/// When the sign-in file of `dir` was written; `None` when there is none.
fn written(provider: &str, dir: &str) -> Option<SystemTime> {
    let file = crate::identity::resolver::oauth_probe::sign_in_file(provider, Path::new(dir))?;
    std::fs::metadata(file).ok()?.modified().ok()
}

/// Moves the sign-in file of `from` over the one in `to`, under the locks Claude's CLI refreshes under. A rename,
/// so at no moment are there two copies of one refresh token, or none.
fn move_sign_in(provider: &str, from: &Path, to: &Path, unchanged: &dyn Fn() -> bool) -> Result<(), String> {
    let file = |dir: &Path| crate::identity::resolver::oauth_probe::sign_in_file(provider, dir).ok_or("no sign-in file for this provider");
    let (new, old) = (file(from)?, file(to)?);
    let _locks = if provider == "claude" { Some((Lock::take(to.join(".oauth_refresh.lock"))?, Lock::take(to.join(".storage-write.lock"))?)) } else { None };
    if !unchanged() {
        return Err("the sign-ins changed meanwhile".to_string());
    }
    std::fs::rename(&new, &old).map_err(|e| format!("the sign-in file could not be moved: {e}"))
}

/// A lock of the CLI: a directory, held while it exists.
struct Lock(PathBuf);

impl Lock {
    fn take(dir: PathBuf) -> Result<Self, String> {
        for _ in 0..LOCK_TRIES {
            match std::fs::create_dir(&dir) {
                Ok(()) => return Ok(Self(dir)),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                    let age = std::fs::metadata(&dir).and_then(|m| m.modified()).ok().and_then(|at| at.elapsed().ok());
                    if age.is_some_and(|age| age > STALE_LOCK) {
                        let _ = std::fs::remove_dir_all(&dir);
                    } else {
                        std::thread::sleep(LOCK_WAIT);
                    }
                }
                Err(e) => return Err(format!("the sign-in could not be locked: {e}")),
            }
        }
        Err("the sign-in is in use".to_string())
    }
}

impl Drop for Lock {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir(&self.0);
    }
}
