// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A pane left signed out by a login that has since been signed in again clears itself (#47468).
//!
//! A pane whose last turn was refused on its login keeps that failure until a clean turn or a sign-in
//! that srv saw ([`super::after_sign_in`]) clears it, and a signed-out pane holds its messages, so no
//! turn can run to clear it. A person signing in from a pane's own CLI, or a credentials file that
//! came back, reached neither: the pane stayed "Not authenticated" for hours after the account read
//! signed in, and a restart did not help.
//!
//! On every tick, a signed-out pane whose account holds a token that is still good has its failure
//! cleared and is told, as after a sign-in. For a harness that keeps its sign-in in a file of the account's
//! folder (Codex, Grok, Muse, Antigravity), the sign-in counts when the file reads as signed in, whenever it was written: a CLI may
//! write it after the window that watched its login has closed, and a login that was never bad (a turn refused once by the
//! provider) has a file older than the failure and would otherwise keep its panes signed out for good (#50884). An access token that
//! expired is no longer good, so the token a turn was refused on for that reason cannot pass. A token the provider refuses for another
//! reason (revoked, say) can: it is tried once for a pane per [`TRIED_MS`] and not again, so such a
//! login costs one turn, not one a tick.

use std::collections::HashMap;
use std::sync::{LazyLock, Mutex};

use crate::agents::failure::FailureClass;
use crate::backend::agent_state::failure_of_block;
use crate::backend::obj::Block;
use crate::backend::storage::identities::SecretRef;
use crate::identity::resolver::{claude_token_expiry_ms, probe_oauth_status, sign_in_file, OAuthProbeStatus};
use crate::server::AppState;

use super::machine::BlockedPane;
use super::resume::Failed;
use super::{canonical, AgentState};

/// How long a try is remembered. Clearing a pane removes its failure, so the pane leaves the signed-out
/// set at once: the memory has to outlive that, or a login the provider keeps refusing would be tried
/// again at every failure.
const TRIED_MS: i64 = 6 * 60 * 60 * 1000;

/// The harnesses whose sign-in is a file in the account's folder, read by `probe_oauth_status`.
pub(super) const FILE_PROVIDERS: [&str; 4] = ["codex", "grok", "muse", "agy"];

/// For each pane, the token expiry it was last cleared for and when: the same token is not tried twice
/// within [`TRIED_MS`].
static TRIED: LazyLock<Mutex<HashMap<String, (i64, i64)>>> = LazyLock::new(Default::default);

/// Whether the credentials file holds a token that is still good at `now_ms` (unix ms). The failure
/// being cleared is a past one, so a token good now is not the expired one the turn was refused on; it
/// can still be one the provider refuses for another reason (revoked), which [`first_try`] bounds.
pub(super) fn is_good_token(expiry_ms: Option<i64>, now_ms: i64) -> bool {
    expiry_ms.is_some_and(|expiry| expiry > now_ms)
}

/// The stamp of a sign-in file that reads as signed in: when it was last written (unix ms). A file written before the pane's turn
/// failed counts too: the failure may have been one refused call on a login that was never bad, and [`first_try`] keeps a login the
/// provider really refuses to one turn per [`TRIED_MS`].
pub(super) fn new_file_login(written_ms: Option<i64>, signed_in: bool) -> Option<i64> {
    written_ms.filter(|_| signed_in)
}

/// The stamp of a signed-in login in config dir `dir` of `provider`, as [`new_file_login`] reads it from the provider's sign-in file.
fn file_login_stamp(provider: &str, dir: &str, now_ms: i64) -> Option<i64> {
    let path = sign_in_file(provider, std::path::Path::new(dir))?;
    let written = std::fs::metadata(path).and_then(|m| m.modified()).ok()?.duration_since(std::time::UNIX_EPOCH).ok()?;
    let signed_in = probe_oauth_status(provider, dir, now_ms) == Some(OAuthProbeStatus::Valid);
    new_file_login(i64::try_from(written.as_millis()).ok(), signed_in)
}

/// Records that `expiry_ms` is tried for `block_id` at `now_ms`; `false` when it already was within
/// [`TRIED_MS`]. Entries older than that are dropped.
pub(super) fn first_try(tried: &mut HashMap<String, (i64, i64)>, block_id: &str, expiry_ms: i64, now_ms: i64) -> bool {
    tried.retain(|_, (_, at)| now_ms - *at < TRIED_MS);
    if tried.get(block_id).is_some_and(|(e, _)| *e == expiry_ms) {
        return false;
    }
    tried.insert(block_id.to_string(), (expiry_ms, now_ms));
    true
}

/// Clear the signed-out panes among `panes` whose login is new, and tell them. BLOCKING.
pub(super) fn run(state: &AppState, panes: &[BlockedPane]) {
    let signed_out: Vec<&BlockedPane> =
        panes.iter().filter(|p| matches!(p.state, AgentState::SignedOut) && (canonical(&p.provider) == "claude" || FILE_PROVIDERS.contains(&canonical(&p.provider).as_str()))).collect();
    if signed_out.is_empty() {
        return;
    }
    let accounts = state.id_store.identity_list(None).unwrap_or_default();
    let now_ms = agentmux_common::time::now_ms();
    let mut tried = TRIED.lock().unwrap_or_else(|e| e.into_inner());
    let mut cleared = Vec::new();
    for pane in signed_out {
        let Some(account) = accounts.iter().find(|a| a.id == pane.account_id) else { continue };
        let SecretRef::OAuthConfigDir { dir } = &account.secret_ref else { continue };
        let Some(block) = state.mstore.get::<Block>(&pane.block_id).ok().flatten() else { continue };
        let Some(failure) = failure_of_block(&block).filter(|f| f.code == FailureClass::Auth) else { continue };
        let provider = canonical(&pane.provider);
        let stamp = if provider == "claude" {
            claude_token_expiry_ms(dir).filter(|e| is_good_token(Some(*e), now_ms))
        } else {
            file_login_stamp(&provider, dir, now_ms)
        };
        let Some(expiry) = stamp else { continue };
        if !first_try(&mut tried, &pane.block_id, expiry, now_ms) {
            continue;
        }
        crate::backend::blockcontroller::core::persist_last_failure(&block.oid, None, &Some(state.mstore.clone()), &Some(state.event_bus.clone()));
        cleared.push(Failed {
            block_id: block.oid.clone(),
            failed_at_ms: failure.at_ms,
            reason: super::resume::FailedReason::from_title(&failure.title),
        });
    }
    drop(tried);
    if !cleared.is_empty() {
        tracing::info!(cleared = cleared.len(), "account episode: a login signed in again since a pane's turn failed cleared the pane's signed-out state");
        super::after_clearing();
        super::resume::start(cleared, now_ms);
        crate::server::restart_resume::sign_in_returned(state);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_token_good_now_passes() {
        assert!(is_good_token(Some(9000), 2000));
    }

    #[test]
    fn a_token_that_is_expired_missing_or_expiring_now_does_not() {
        assert!(!is_good_token(Some(1500), 2000), "expired");
        assert!(!is_good_token(Some(2000), 2000), "expiring this instant");
        assert!(!is_good_token(None, 2000), "no token");
    }

    #[test]
    fn a_sign_in_file_that_reads_as_signed_in_counts_whenever_it_was_written() {
        // Muse: the turn failed at 9:06:00; the file landed at 9:07:06 (a new login) or was there since 8:00 (a login never bad).
        assert_eq!(new_file_login(Some(9_070_600), true), Some(9_070_600));
        assert_eq!(new_file_login(Some(8_000_000), true), Some(8_000_000), "older than the failure: tried once, not every tick");
    }

    #[test]
    fn a_sign_in_file_not_signed_in_or_missing_does_not() {
        assert_eq!(new_file_login(Some(9_070_600), false), None, "written but not signed in");
        assert_eq!(new_file_login(None, true), None, "no file");
    }

    #[test]
    fn a_file_login_is_tried_once_for_a_pane_by_its_write_time() {
        let mut tried = HashMap::new();
        assert!(first_try(&mut tried, "b1", 9_070_600, 100));
        assert!(!first_try(&mut tried, "b1", 9_070_600, 200), "the same file again");
        assert!(first_try(&mut tried, "b1", 9_090_000, 300), "the file written again");
    }

    #[test]
    fn a_token_is_tried_once_for_a_pane() {
        let mut tried = HashMap::new();
        assert!(first_try(&mut tried, "b1", 9000, 100));
        assert!(!first_try(&mut tried, "b1", 9000, 200), "the same token again");
        assert!(first_try(&mut tried, "b1", 12000, 300), "a newer token");
        assert!(first_try(&mut tried, "b2", 9000, 400), "another pane");
    }

    #[test]
    fn a_try_outlives_the_pane_leaving_the_signed_out_set() {
        // Cleared at 100, the turn fails on the same token and the pane is signed out again much later,
        // with other panes tried in between: still not tried again until the memory runs out.
        let mut tried = HashMap::new();
        assert!(first_try(&mut tried, "b1", 9000, 100));
        assert!(first_try(&mut tried, "b2", 7000, 5_000), "another pane meanwhile");
        assert!(!first_try(&mut tried, "b1", 9000, TRIED_MS - 1), "the same token inside the window");
        assert!(first_try(&mut tried, "b1", 9000, TRIED_MS + 101), "after the window it is tried once more");
    }
}
