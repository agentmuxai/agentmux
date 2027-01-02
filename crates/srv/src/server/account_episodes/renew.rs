// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A repeat sign-in of an account already held renews the login its agents are on, so none of them moves.

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, SystemTime};

use crate::backend::storage::store::{IdentityAccount, SecretRef};
use crate::identity::account_merge::Merge;
use crate::identity::resolver::oauth_status;
use crate::server::AppState;

use super::{canonical, moves::signed_in};

/// A lock of the CLI older than this was left by a process that ended.
const STALE_LOCK: Duration = Duration::from_secs(60);
const LOCK_TRIES: u32 = 35;
const LOCK_WAIT: Duration = Duration::from_millis(200);

/// Sign-ins still to be moved, as (from, to): retried however old the file has become meanwhile.
static PENDING: Mutex<Vec<(String, String)>> = Mutex::new(Vec::new());

fn pending() -> std::sync::MutexGuard<'static, Vec<(String, String)>> {
    PENDING.lock().unwrap_or_else(|e| e.into_inner())
}

/// The person signed in to `login` itself: an older sign-in still waiting must not be written over that.
pub(super) fn signed_in_to(login: &str) {
    pending().retain(|(_, to)| to != login);
}

/// What the merge of one account does.
pub(super) enum Plan {
    /// Keep this login and remove the others.
    Keep(Merge),
    /// The newer sign-in can't be moved now: every login stays, and a later pass tries again.
    Wait { kept: String, logins: Vec<String> },
}

/// How many agents hold the merge to this login. None where a sign-in can't be moved, so the newest is kept:
/// Claude on macOS (the Keychain, never read) and a sign-in sealed at rest, which may have no file.
pub(super) fn held(state: &AppState, a: &IdentityAccount) -> usize {
    let provider = canonical(&a.provider);
    if (provider == "claude" && cfg!(target_os = "macos")) || crate::identity::signin_seal::seals(&provider) {
        return 0;
    }
    super::merge::agents_on(state, &a.id).len()
}

/// `planned` keeps the newest sign-in, which would move every agent to it. Keep the login most agents are on
/// instead, with the newer sign-in moved into its folder first.
pub(super) fn in_place(state: &AppState, all: &mut [IdentityAccount], planned: Merge) -> Plan {
    let logins: Vec<&IdentityAccount> = std::iter::once(&planned.keep).chain(&planned.drop).filter_map(|id| all.iter().find(|a| a.id == *id)).collect();
    let Some(home) = logins.iter().copied().max_by_key(|a| (held(state, a), signed_in(&a.status), (a.created_at, a.id.clone()))) else {
        return Plan::Keep(planned);
    };
    if held(state, home) == 0 {
        return Plan::Keep(planned);
    }
    let provider = canonical(&home.provider);
    let Some(home_dir) = dir_of(home) else { return Plan::Keep(planned) };
    let home_written = written(&provider, home_dir);
    // Only from a login nothing is using: taking the file would sign out whatever runs on it.
    let newer = logins
        .iter()
        .copied()
        .filter(|a| a.id != home.id && signed_in(&a.status) && held(state, a) == 0 && !super::merge::pane_runs_on(state, &a.id))
        .filter_map(|a| dir_of(a).and_then(|d| written(&provider, d).map(|at| (a, d, at))))
        .max_by_key(|(_, _, at)| *at)
        .filter(|(a, _, at)| !signed_in(&home.status) || pending().iter().any(|(from, to)| *from == a.id && *to == home.id) || (a.created_at > home.created_at && home_written.is_none_or(|h| *at > h)));
    let mut moved = None;
    match newer {
        Some((source, from, _)) if from != home_dir => {
            if let Err(e) = move_sign_in(&provider, Path::new(from), Path::new(home_dir)) {
                tracing::warn!(target: "identity", provider = %provider, error = %e, "identity.merge: the new sign-in could not be moved to the login kept");
                pending().push((source.id.clone(), home.id.clone()));
                let others = logins.iter().filter(|a| a.id != home.id).map(|a| a.id.clone()).collect();
                return Plan::Wait { kept: home.id.clone(), logins: others };
            }
            pending().retain(|(from, _)| *from != source.id);
            renewed(state, &provider, home, home_dir);
            moved = Some(home.id.clone());
        }
        // Nothing newer to move: a signed-out login is not worth keeping over one that works.
        _ if !signed_in(&home.status) => return Plan::Keep(planned),
        _ => {}
    }
    let keep = home.id.clone();
    let mut drop: Vec<String> = logins.iter().filter(|a| a.id != keep).map(|a| a.id.clone()).collect();
    drop.sort();
    // The pass goes on with what is on disk now.
    if let Some(login) = all.iter_mut().find(|a| Some(&a.id) == moved.as_ref()) {
        login.status = oauth_status::VALID.to_string();
    }
    Plan::Keep(Merge { keep, drop })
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

/// `home` holds a new sign-in: its status says so, its tokens are kept out of transcripts, and its agents stop
/// showing signed out.
fn renewed(state: &AppState, provider: &str, home: &IdentityAccount, dir: &str) {
    for store in [&state.id_store, &state.identity_store] {
        if let Err(e) = store.identity_set_status(&home.id, oauth_status::VALID) {
            tracing::warn!(target: "identity", error = %e, "identity.merge: could not mark the renewed login signed in");
        }
    }
    let _ = crate::identity::resolver::probe_oauth_status(provider, dir, agentmux_common::time::now_ms());
    super::after_sign_in(&home.id);
    tracing::info!(target: "identity", provider = %provider, "identity.merge: a login was renewed in place by a newer sign-in");
}

/// Moves the sign-in file of `from` over the one in `to`, under the locks Claude's CLI refreshes under. A rename,
/// so at no moment are there two copies of one refresh token, or none.
fn move_sign_in(provider: &str, from: &Path, to: &Path) -> Result<(), String> {
    let file = |dir: &Path| crate::identity::resolver::oauth_probe::sign_in_file(provider, dir).ok_or("no sign-in file for this provider");
    let (new, old) = (file(from)?, file(to)?);
    let _locks = if provider == "claude" { Some((Lock::take(to.join(".oauth_refresh.lock"))?, Lock::take(to.join(".storage-write.lock"))?)) } else { None };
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
