// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What a pane's last turn failed on is stored on the pane, and says nothing of the account or model route its agent is on next.
//! A running agent drops it when it is relaunched there (`spawn_env::run_account`); one that has no process would keep it until
//! something starts it, so the change itself takes it off here.

use crate::agents::failure::FailureClass;
use crate::backend::agent_state::{failure_of_block, launch_blocked_on_sign_in};
use crate::backend::blockcontroller::{self, STATUS_RUNNING};
use crate::backend::model_gateway::switch::Moved;
use crate::backend::obj::{self, Block};
use crate::backend::spawn_env::run_account::stored_failure_is_the_accounts;
use crate::backend::storage::store::Store;
use crate::identity::resolver::effective_links::agents_on_template_links;
use crate::server::AppState;

use super::{canonical, clear_pane_failure_and_mark, key_account, run_accounts_of_block, tab_blocks};

/// A pane whose stored failure is its account's, read before the account changes.
pub struct FailedPane {
    pub(super) block_id: String,
    /// The accounts its run counts against.
    pub(super) accounts: Vec<String>,
    /// Its agent has the link that changes. Not so for one that only uses its template's.
    pub(super) own_link: bool,
}

/// Whether the agent's process runs in the pane now: it is on the account and route it was launched on.
pub(crate) fn process_runs(block_id: &str) -> bool {
    blockcontroller::get_controller(block_id).is_some_and(|c| {
        let status = c.get_runtime_status();
        status.turn_active || status.shellprocstatus == STATUS_RUNNING
    })
}

/// The panes of `agent_id` for `provider` whose stored failure is one an account causes, or whose launch waits for a sign-in, with
/// the accounts their runs count against. When `agent_id` is a template, also the panes of the agents that use its links and don't
/// run. Read before a link changes: a pane from before `agent:run_account` counts against the links its agent uses, which the change
/// replaces.
pub fn failed_panes(mstore: &Store, identity: &Store, agent_id: &str, provider: &str) -> Vec<FailedPane> {
    let provider = canonical(provider);
    let on_its_links = agents_on_template_links(mstore, identity, agent_id);
    let of = |b: &Block| obj::meta_get_string(&b.meta, "agentId", "");
    tab_blocks(mstore)
        .into_iter()
        .filter(|b| of(b) == agent_id || (on_its_links.contains(&of(b)) && !process_runs(&b.oid)))
        .filter(|b| key_account::is_link_of(&canonical(&obj::meta_get_string(&b.meta, "agentProvider", "")), &provider))
        .filter(|b| stored_failure_is_the_accounts(b) || launch_blocked_on_sign_in(b))
        .map(|b| {
            let own_link = of(&b) == agent_id;
            let mut accounts = run_accounts_of_block(identity, &b);
            if accounts.is_empty() && !own_link {
                let links = identity.agent_identity_list_for_agent(agent_id).unwrap_or_default();
                accounts = links.into_iter().map(|l| l.account_id).collect();
            }
            FailedPane { block_id: b.oid, accounts, own_link }
        })
        .collect()
}

/// The agent `def_id` made `moved`. On another route, or off one, what its panes last failed on belongs to the place it left: it is
/// taken off each pane that doesn't run, and off the running ones too when they are `relaunched`. The account's failure stays on the
/// panes of its other agents. On a route a launch waits for no sign-in, so that mark goes too. Returns how many were cleared. BLOCKING.
pub(crate) fn after_route_change(state: &AppState, def_id: &str, moved: &Moved, relaunched: bool) -> usize {
    let route = |place: &Option<crate::backend::model_gateway::launch::Choice>| place.as_ref().map(|c| c.route.clone());
    if route(&moved.from) == route(&moved.to) {
        return 0;
    }
    use FailureClass::{AccountRefused, Auth, RouteRefused, UsageLimit};
    let on_a_route = moved.to.is_some();
    let cleared = super::panes_of(state, def_id)
        .into_iter()
        .filter(|b| relaunched || !process_runs(&b.oid))
        .filter(|b| {
            let failed = failure_of_block(b).is_some_and(|f| matches!(f.code, UsageLimit | Auth | AccountRefused | RouteRefused));
            clear_pane_failure_and_mark(&state.mstore, &state.event_bus, &b.oid, failed, on_a_route)
        })
        .count();
    if cleared > 0 {
        tracing::info!(agent = %def_id, cleared, "model route: a change of route cleared what the agent's panes had failed on");
        super::after_clearing();
    }
    cleared
}
