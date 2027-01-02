// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A `signed_out` or `limited` state that is stale, cleared on the word of the agent's lead or the super seat (#50884).
//!
//! Such a state is a failure srv stored on the agent's pane after a turn. It lifts by itself when a turn runs clean, a sign-in srv saw
//! completes ([`super::after_sign_in`]), a login that signed in again is found ([`super::login_recheck`]) or the provider's reset time
//! passes. None of those reaches a state whose cause went away without any of them: a login that was never bad (the failure was
//! one refused call), a prepaid balance topped up (it has no reset time), a provider that answers again. A held message and a stopped
//! turn then keep each other waiting, and until now only a person's click in the pane cleared it.
//!
//! `Agents start` on an agent that is already running but `signed_out` or `limited` calls [`clear`] for a caller allowed to
//! ([`may_clear`]): the stored failure is removed, what was held for the agent is replayed, and the next turn finds out whether the cause
//! is still there (when it is, the state comes back, at the cost of that one turn).

use crate::agents::failure::FailureClass;
use crate::backend::agent_state::{self, failure_of_block, AgentState};
use crate::backend::obj::Block;
use crate::server::AppState;

use super::resume::Failed;

/// The state a pane was in when its stale failure was cleared.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Cleared {
    SignedOut,
    Limited,
}

impl Cleared {
    pub(crate) fn word(self) -> &'static str {
        match self {
            Cleared::SignedOut => "signed_out",
            Cleared::Limited => "limited",
        }
    }
}

/// Whether `caller` may clear the state of `target`: the super seat, or the primary lead of `target` (a further lead has the work, not the agent's account).
///
/// An agent on another machine calls as `remote:slug@machine` (`agent_lifecycle::run_remote`), while a seat stores its lead as `slug@machine`:
/// that caller is compared by the name after the prefix, the way `may_change_seat` compares a remote caller with the primary lead.
pub(crate) fn may_clear(state: &AppState, caller_uid: &str, target_uid: &str) -> bool {
    if crate::server::sensitive_handlers::is_super(state, caller_uid) {
        return true;
    }
    match remote_name(caller_uid) {
        Some(who) => crate::backend::agent_seat::primary_lead_of(&state.mstore, target_uid).is_some_and(|lead| lead.eq_ignore_ascii_case(who)),
        None => crate::backend::agent_seat::lead_relation(&state.mstore, caller_uid, target_uid).is_primary(),
    }
}

/// The `slug@machine` of a caller that is an agent on another machine (`remote:slug@machine`); `None` for an agent here.
fn remote_name(caller_uid: &str) -> Option<&str> {
    caller_uid.strip_prefix("remote:").filter(|who| !who.is_empty())
}

/// The state a clearing is for: only `signed_out` and `limited` are.
fn clearable(state: Option<AgentState>) -> Option<Cleared> {
    match state? {
        AgentState::SignedOut => Some(Cleared::SignedOut),
        AgentState::Limited => Some(Cleared::Limited),
        _ => None,
    }
}

/// Removes the stored failure of the pane `block_id` when it is what makes the agent `signed_out` or `limited`, replays what was held
/// for it, and (for a sign-in failure) tells it that it may carry on. `None` when the pane is in neither state or holds no failure
/// of its own (a pane that stopped at "needs sign-in" has none: it clears when the sign-in completes). BLOCKING.
pub(crate) fn clear(state: &AppState, block_id: &str) -> Option<Cleared> {
    let now = agentmux_common::time::now_ms_u64();
    let unavailable = agent_state::unavailable_of_block(&state.mstore, Some(&*state.id_store), block_id, now)?;
    let cleared = clearable(Some(unavailable.state))?;
    let block = state.mstore.get::<Block>(block_id).ok().flatten()?;
    let failure = failure_of_block(&block)?;
    crate::backend::blockcontroller::core::persist_last_failure(&block.oid, None, &Some(state.mstore.clone()), &Some(state.event_bus.clone()));
    tracing::info!(block = %block.oid, state = cleared.word(), "account episode: a stale {} state was cleared on the word of its lead or the super seat", cleared.word());
    super::after_clearing();
    if failure.code == FailureClass::Auth {
        crate::server::restart_resume::sign_in_returned(state);
        super::resume::start(vec![Failed {
            block_id: block.oid.clone(),
            failed_at_ms: failure.at_ms,
            reason: super::resume::FailedReason::from_title(&failure.title),
        }], now as i64);
    }
    Some(cleared)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_signed_out_and_limited_are_cleared() {
        assert_eq!(clearable(Some(AgentState::SignedOut)), Some(Cleared::SignedOut));
        assert_eq!(clearable(Some(AgentState::Limited)), Some(Cleared::Limited));
        assert_eq!(clearable(Some(AgentState::Idle)), None);
        assert_eq!(clearable(Some(AgentState::Working)), None);
        assert_eq!(clearable(None), None);
    }

    #[test]
    fn a_remote_caller_is_named_by_what_follows_its_prefix() {
        assert_eq!(remote_name("remote:lead@other-machine"), Some("lead@other-machine"));
        assert_eq!(remote_name("remote:"), None);
        assert_eq!(remote_name("lead@other-machine"), None);
        assert_eq!(remote_name("a1b2c3"), None);
    }

    #[test]
    fn the_answer_names_the_state_in_the_words_the_runtime_uses() {
        assert_eq!(Cleared::SignedOut.word(), "signed_out");
        assert_eq!(Cleared::Limited.word(), "limited");
    }
}
