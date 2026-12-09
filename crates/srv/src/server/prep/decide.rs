// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Whether an agent is asked at all (spec §3.2). Only one that has something to lose and can take a
//! turn to say so; for every other agent the action runs at once, as it did before this existed.

use crate::backend::agent_state::AgentState;
use crate::server::AppState;

use super::Prep;

/// Ask the agent, or run the action now and say why not.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Decision {
    Ask,
    /// The reason, in the words of the audit row (`not_asked:<reason>`).
    Skip(&'static str),
}

/// What the decision reads, gathered once.
struct Inputs {
    /// The state of each of the agent's panes (`None`: no controller).
    states: Vec<Option<AgentState>>,
    /// Whether a message to the pane that would be asked starts a turn its offline model API fails.
    api_offline: bool,
    /// Whether the account the pane runs on is out of quota or signed out: the turn the note starts would fail on it.
    account_unavailable: bool,
    /// What a restart would cost the agent, apart from a turn in flight.
    lost: Option<&'static str>,
}

fn can_take_a_turn(s: Option<AgentState>) -> bool {
    matches!(s, Some(AgentState::Working | AgentState::Waiting | AgentState::Idle))
}

fn in_a_turn(s: Option<AgentState>) -> bool {
    matches!(s, Some(AgentState::Working | AgentState::Waiting))
}

fn decide_from(i: &Inputs) -> Decision {
    if !i.states.iter().any(|s| can_take_a_turn(*s)) {
        // Out of quota, signed out, stopped, or not up: a prep turn would only be held.
        return Decision::Skip("cannot_take_a_turn");
    }
    if i.api_offline {
        return Decision::Skip("api_offline");
    }
    if i.account_unavailable && !i.states.iter().any(|s| in_a_turn(*s)) {
        // An idle agent on a full account looks able to answer, but the turn the note starts fails with the
        // plan's limit and marks it limited, which is the state the switch was meant to leave. One already
        // in a turn is not started anew, and if that turn fails the agent is limited and not asked at all.
        return Decision::Skip("account_unavailable");
    }
    if i.states.iter().any(|s| in_a_turn(*s)) || i.lost.is_some() {
        return Decision::Ask;
    }
    Decision::Skip("nothing_to_lose")
}

/// What the agent in `block` would lose. Its claimed tasks are on the Kanban's own store (`work_store`),
/// which is a separate one in a build with its own work queue, not the identity store.
fn lost_of(state: &AppState, block: &str) -> Option<&'static str> {
    crate::backend::continuity_facts::something_to_lose(&state.mstore, Some(&state.work_store), block)
}

/// Whether the account `block_id` runs on can't take a turn now: signed out, a pane on it has hit the plan's usage
/// limit (`account_blocks`), or the provider's own report has a window used up that hasn't reset. BLOCKING.
pub(super) fn account_unavailable(state: &AppState, block_id: &str, now_ms: u64) -> bool {
    let Ok(Some(block)) = state.mstore.get::<crate::backend::obj::Block>(block_id) else { return false };
    let accounts = state.id_store.identity_list(None).unwrap_or_default();
    let blocked = crate::server::app_api::agent_spawn::account_blocks_at(state, &accounts, now_ms);
    crate::backend::agent_state::run_accounts_of_block(&state.identity_store, &block)
        .iter()
        .any(|a| blocked.contains_key(a) || crate::backend::account_usage::of_account(a, now_ms).values().any(|w| w.used_percent >= 100.0))
}

/// [`Decision`] for `prep`. BLOCKING (store reads).
pub fn decide(state: &AppState, prep: &Prep) -> Decision {
    let states: Vec<Option<AgentState>> = prep.blocks.iter().map(|b| crate::backend::agent_state::current_state(&state.mstore, b)).collect();
    let Some(asked) = prep.blocks.iter().zip(&states).find(|(_, s)| can_take_a_turn(**s)).map(|(b, _)| b) else {
        return decide_from(&Inputs { states, api_offline: false, account_unavailable: false, lost: None });
    };
    let api_offline = crate::server::jekt_hold::api_is_offline_for(&state.mstore, asked, &crate::connectivity::status(), agentmux_common::time::now_ms_u64());
    let lost = lost_of(state, asked);
    let account_unavailable = account_unavailable(state, asked, agentmux_common::time::now_ms_u64());
    let decision = decide_from(&Inputs { states, api_offline, account_unavailable, lost });
    tracing::debug!(agent = %prep.agent_name, ?decision, lost = ?lost, "prep: decided");
    decision
}

#[cfg(test)]
mod tests {
    use super::*;

    fn inputs(states: &[Option<AgentState>], api_offline: bool, lost: Option<&'static str>) -> Inputs {
        Inputs { states: states.to_vec(), api_offline, account_unavailable: false, lost }
    }

    #[test]
    fn an_agent_in_a_turn_is_asked() {
        for s in [AgentState::Working, AgentState::Waiting] {
            assert_eq!(decide_from(&inputs(&[Some(s)], false, None)), Decision::Ask, "{s:?}");
        }
    }

    #[test]
    fn an_idle_agent_is_asked_only_when_it_holds_something() {
        assert_eq!(decide_from(&inputs(&[Some(AgentState::Idle)], false, Some("holds a claimed task"))), Decision::Ask);
        assert_eq!(decide_from(&inputs(&[Some(AgentState::Idle)], false, None)), Decision::Skip("nothing_to_lose"));
    }

    #[test]
    fn an_agent_that_cannot_take_a_turn_is_never_asked() {
        for s in [Some(AgentState::Limited), Some(AgentState::SignedOut), Some(AgentState::Stopped), Some(AgentState::Error), None] {
            assert_eq!(decide_from(&inputs(&[s], false, Some("holds a claimed task"))), Decision::Skip("cannot_take_a_turn"), "{s:?}");
        }
        assert_eq!(decide_from(&inputs(&[], false, Some("x"))), Decision::Skip("cannot_take_a_turn"), "no pane");
    }

    #[test]
    fn a_pane_that_can_answer_is_enough_when_another_cannot() {
        assert_eq!(decide_from(&inputs(&[Some(AgentState::Limited), Some(AgentState::Working)], false, None)), Decision::Ask);
    }

    #[tokio::test]
    async fn a_task_claimed_on_the_work_store_counts_when_the_identity_store_holds_none() {
        use crate::backend::obj::Block;
        use crate::backend::storage::store::Store;
        use crate::backend::storage::work_queue::{ClaimFilter, WorkItem};
        let mut state = crate::server::tests::test_state();
        // The test state aliases the stores; a build with its own work queue has a separate one.
        let own = Store::open_in_memory().unwrap();
        own.apply_identity_schema_for_tests().unwrap();
        state.work_store = std::sync::Arc::new(own);
        let mut block = Block { oid: uuid::Uuid::new_v4().to_string(), ..Default::default() };
        block.meta.insert("agentId".into(), serde_json::json!("Held-p47796"));
        state.mstore.insert(&mut block).unwrap();
        let item = WorkItem {
            id: "w-p47796".into(),
            title: "Hold something".into(),
            payload: String::new(),
            kind: String::new(),
            target_agent: String::new(),
            target_group: String::new(),
            priority: 0,
            state: String::new(),
            claimed_by: String::new(),
            target_agent_uid: String::new(),
            claimed_by_uid: String::new(),
            claim_expires: None,
            attempts: 0,
            max_attempts: 3,
            created_by: "tester".into(),
            created_by_uid: String::new(),
            created_at: 1000,
            updated_at: 1000,
            not_before: None,
            result: String::new(),
        };
        state.work_store.work_queue_enqueue(&item).unwrap();
        let claim = ClaimFilter { kind: None, agent_id: "Held-p47796".into(), agent_uid: String::new(), groups: vec![] };
        state.work_store.work_queue_claim(&claim, 2000, 600_000).unwrap().expect("the task is claimed");
        assert_eq!(lost_of(&state, &block.oid), Some("holds a claimed task"));
    }

    #[test]
    fn an_agent_on_an_account_that_cannot_run_is_not_asked() {
        // Idle, with a task claimed: asked on any other day. Its first turn on the full account would fail
        // and leave it limited, so the move runs at once.
        let i = Inputs { states: vec![Some(AgentState::Idle)], api_offline: false, account_unavailable: true, lost: Some("holds a claimed task") };
        assert_eq!(decide_from(&i), Decision::Skip("account_unavailable"));
        // A turn already running is not started by the note: it may still answer.
        let working = Inputs { states: vec![Some(AgentState::Working)], ..i };
        assert_eq!(decide_from(&working), Decision::Ask);
    }

    fn pane_on(state: &AppState, agent: &str, run_account: &str, failure: Option<serde_json::Value>) -> String {
        use crate::backend::obj::Block;
        let mut block = Block { oid: uuid::Uuid::new_v4().to_string(), ..Default::default() };
        block.meta.insert("agentId".into(), serde_json::json!(agent));
        block.meta.insert(crate::backend::agent_state::RUN_ACCOUNT_META_KEY.into(), serde_json::json!(run_account));
        block.meta.insert(crate::persist_subscriber::parked::PARKED_META_KEY.into(), serde_json::json!(true));
        if let Some(f) = failure {
            block.meta.insert(crate::backend::blockcontroller::core::META_LAST_FAILURE.into(), f);
        }
        state.mstore.insert(&mut block).unwrap();
        block.oid
    }

    #[tokio::test]
    async fn an_account_another_pane_found_full_is_unavailable_until_its_reset() {
        use crate::backend::storage::identities::{IdentityAccount, SecretRef};
        let state = crate::server::tests::test_state();
        for id in ["full", "spare"] {
            let account = IdentityAccount {
                id: id.to_string(),
                name: "claude-oauth".to_string(),
                provider: "claude".to_string(),
                kind: "oauth".to_string(),
                display_name: String::new(),
                secret_ref: SecretRef::OAuthConfigDir { dir: format!("/tmp/{id}") },
                context: serde_json::json!({ "email": format!("{id}@example.com") }),
                status: "valid".to_string(),
                created_at: 0,
                updated_at: 0,
            };
            state.id_store.identity_upsert(&account).unwrap();
        }
        let now = agentmux_common::time::now_ms_u64();
        let limited = serde_json::json!({ "code": "usage_limit", "title": "t", "detail": "d", "retryable": false, "resetsAtMs": now + 60_000 });
        pane_on(&state, "worked-out", "full", Some(limited));
        let idle_on_full = pane_on(&state, "idle-one", "full", None);
        let idle_on_spare = pane_on(&state, "idle-two", "spare", None);
        assert!(account_unavailable(&state, &idle_on_full, now), "an idle agent on the account a pane found full");
        assert!(!account_unavailable(&state, &idle_on_spare, now), "an account nothing has found full");
        assert!(!account_unavailable(&state, &idle_on_full, now + 60_000), "the limit reset");
    }

    #[test]
    fn an_offline_api_is_not_asked() {
        assert_eq!(decide_from(&inputs(&[Some(AgentState::Working)], true, None)), Decision::Skip("api_offline"));
    }
}
