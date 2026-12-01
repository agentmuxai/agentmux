// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//! An agent's `pane.open` reaches only panes in its own window tab (docs/specs/SPEC_DEEP_LINKS_ONE_FRAMEWORK_2026_11_20.md
//! G3, D1). The pane it names to open beside (`split_reference_block_id`) or to stack onto (`stack_onto_block_id`) is a
//! field of the request, so a pane in another tab is not reached: the open goes beside the agent's own pane instead, and
//! the answer says so. A tab named outright (`tab_id`) is not this rule's: it is a tab of its own for the new pane.

use crate::backend::rpc_types::CommandPaneOpenData;
use crate::backend::storage::store::Store;

/// The agent's own panes, each with its tab (`None` when parked): a container agent's is the one its credential was
/// made for; a host agent's are the panes of its identity. The first is the one an open goes beside.
pub(crate) fn own_panes(mstore: &Store, container_pane: Option<&str>, agent_uid: Option<&str>) -> Vec<(String, Option<String>)> {
    if let Some(pane) = container_pane {
        return vec![(pane.to_string(), super::resolve_tab_id_for_block(mstore, pane).ok())];
    }
    let Some(uid) = agent_uid else { return Vec::new() };
    let blocks = super::agent_block::agent_blocks_by_uid(mstore, uid).unwrap_or_default();
    blocks.into_iter().map(|b| (b.block.oid, b.tab_id)).collect()
}

/// Keeps `cmd`'s named panes inside the agent's own tabs (`own`, from [`own_panes`]) or the tab it names outright: one
/// elsewhere is dropped, the open goes beside the agent's own pane (or into the named tab), and the note for the answer
/// says so.
pub(crate) fn keep_in_own_tab(mstore: &Store, own: &[(String, Option<String>)], cmd: &mut CommandPaneOpenData) -> Option<String> {
    let named = |b: &Option<String>| b.as_deref().filter(|b| !b.is_empty()).map(str::to_string);
    let named_tab = named(&cmd.tab_id);
    let reachable = |pane: &str| {
        let tab = super::resolve_tab_id_for_block(mstore, pane).ok();
        own.iter().any(|(id, own_tab)| id == pane || own_tab.is_some() && tab == *own_tab) || named_tab.is_some() && tab == named_tab
    };
    let mut moved = false;
    if named(&cmd.stack_onto_block_id).is_some_and(|b| !reachable(&b)) {
        cmd.stack_onto_block_id = None;
        moved = true;
    }
    if named(&cmd.split_reference_block_id).is_some_and(|b| !reachable(&b)) {
        cmd.split_reference_block_id = None;
        moved = true;
    }
    // Whatever was dropped, the open goes beside the agent's own pane when it names no tab, not to the first tab.
    if moved && named_tab.is_none() && named(&cmd.split_reference_block_id).is_none() {
        cmd.split_reference_block_id = own.first().map(|(id, _)| id.clone());
    }
    let landed = if named_tab.is_some() { "in the tab it named" } else { "beside the agent's own pane" };
    moved.then(|| format!("The pane it named is not in this agent's own tab, so it opened {landed}."))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::obj::Tab;
    use crate::server::app_api::open_pane;
    use crate::server::tests::test_state;
    use agentmux_common::ipc::{Command, Event};

    async fn new_tab(state: &crate::server::AppState) -> String {
        let evs = crate::server::service::dispatch_to_reducer(state, Command::CreateWorkspace { name: "other".into() }).await;
        for ev in &evs {
            crate::persist_subscriber::apply_event_to_mstore(ev, &state.mstore).unwrap();
        }
        let ws = evs.iter().find_map(|e| match e {
            Event::WorkspaceCreated { workspace_id, .. } => Some(workspace_id.clone()),
            _ => None,
        });
        let evs = crate::server::service::dispatch_to_reducer(state, Command::CreateTab { workspace_id: ws.unwrap(), name: "other".into() }).await;
        for ev in &evs {
            crate::persist_subscriber::apply_event_to_mstore(ev, &state.mstore).unwrap();
        }
        evs.iter()
            .find_map(|e| match e {
                Event::TabCreated { tab_id, .. } => Some(tab_id.clone()),
                _ => None,
            })
            .unwrap()
    }

    async fn pane_in(state: &crate::server::AppState, tab: &str) -> String {
        let cmd = CommandPaneOpenData { view: "sysinfo".into(), tab_id: Some(tab.into()), ..Default::default() };
        open_pane(state, cmd).await.expect("a pane opens").block_id
    }

    fn holds(state: &crate::server::AppState, tab: &str, block: &str) -> bool {
        state.mstore.must_get::<Tab>(tab).unwrap().blockids.iter().any(|b| b == block)
    }

    #[tokio::test]
    async fn a_pane_named_in_another_tab_is_not_reached_and_the_open_goes_beside_the_agents_own() {
        let state = test_state();
        let mine = new_tab(&state).await;
        let other = new_tab(&state).await;
        let (own, elsewhere) = (pane_in(&state, &mine).await, pane_in(&state, &other).await);
        let own_panes = own_panes(&state.mstore, Some(&own), None);
        let mut cmd = CommandPaneOpenData {
            view: "sysinfo".into(),
            split_reference_block_id: Some(elsewhere.clone()),
            split_direction: Some("right".into()),
            ..Default::default()
        };
        let note = keep_in_own_tab(&state.mstore, &own_panes, &mut cmd).expect("the answer says why");
        assert!(note.contains("own tab"), "{note}");
        assert_eq!(cmd.split_reference_block_id.as_deref(), Some(own.as_str()));
        let opened = open_pane(&state, cmd).await.unwrap().block_id;
        assert!(holds(&state, &mine, &opened), "the pane is in the agent's own tab");
        assert!(!holds(&state, &other, &opened), "not in the tab the request named a pane of");
    }

    #[tokio::test]
    async fn a_pane_to_stack_onto_in_another_tab_is_dropped() {
        let state = test_state();
        let mine = new_tab(&state).await;
        let other = new_tab(&state).await;
        let (own, elsewhere) = (pane_in(&state, &mine).await, pane_in(&state, &other).await);
        let mut cmd = CommandPaneOpenData {
            view: "sysinfo".into(),
            split_reference_block_id: Some(own.clone()),
            stack_onto_block_id: Some(elsewhere),
            ..Default::default()
        };
        assert!(keep_in_own_tab(&state.mstore, &own_panes(&state.mstore, Some(&own), None), &mut cmd).is_some());
        assert_eq!(cmd.stack_onto_block_id, None);
        assert_eq!(cmd.split_reference_block_id.as_deref(), Some(own.as_str()), "its own pane is kept");
        // Named alone, the dropped stack target leaves the open beside the agent's own pane, in its own tab.
        let mut cmd = CommandPaneOpenData { view: "sysinfo".into(), stack_onto_block_id: Some(pane_in(&state, &other).await), ..Default::default() };
        assert!(keep_in_own_tab(&state.mstore, &own_panes(&state.mstore, Some(&own), None), &mut cmd).is_some());
        assert_eq!(cmd.split_reference_block_id.as_deref(), Some(own.as_str()));
        let opened = open_pane(&state, cmd).await.unwrap().block_id;
        assert!(holds(&state, &mine, &opened), "the pane is in the agent's own tab");
    }

    #[tokio::test]
    async fn its_own_pane_and_another_pane_of_its_own_tab_are_kept_with_no_note() {
        let state = test_state();
        let mine = new_tab(&state).await;
        let (own, beside) = (pane_in(&state, &mine).await, pane_in(&state, &mine).await);
        let own_panes = own_panes(&state.mstore, Some(&own), None);
        for named in [&own, &beside] {
            let mut cmd = CommandPaneOpenData {
                view: "sysinfo".into(),
                split_reference_block_id: Some(named.clone()),
                stack_onto_block_id: Some(beside.clone()),
                ..Default::default()
            };
            assert_eq!(keep_in_own_tab(&state.mstore, &own_panes, &mut cmd), None);
            assert_eq!(cmd.split_reference_block_id.as_deref(), Some(named.as_str()));
            assert_eq!(cmd.stack_onto_block_id.as_deref(), Some(beside.as_str()));
        }
    }

    #[tokio::test]
    async fn in_a_tab_it_names_a_pane_of_that_tab_is_kept_and_one_elsewhere_is_dropped() {
        let state = test_state();
        let (mine, named, other) = (new_tab(&state).await, new_tab(&state).await, new_tab(&state).await);
        let (own, there, elsewhere) = (pane_in(&state, &mine).await, pane_in(&state, &named).await, pane_in(&state, &other).await);
        let own_panes = own_panes(&state.mstore, Some(&own), None);
        let mut cmd = CommandPaneOpenData {
            view: "sysinfo".into(),
            tab_id: Some(named.clone()),
            split_reference_block_id: Some(there.clone()),
            split_direction: Some("right".into()),
            ..Default::default()
        };
        assert_eq!(keep_in_own_tab(&state.mstore, &own_panes, &mut cmd), None, "the named tab's pane is reached");
        assert_eq!(cmd.split_reference_block_id.as_deref(), Some(there.as_str()));
        let mut cmd = CommandPaneOpenData { split_reference_block_id: Some(elsewhere), ..cmd };
        let note = keep_in_own_tab(&state.mstore, &own_panes, &mut cmd).expect("the answer says why");
        assert!(note.contains("in the tab it named"), "{note}");
        assert_eq!(cmd.split_reference_block_id, None, "not the agent's own pane, which is in no named tab");
        let opened = open_pane(&state, cmd).await.unwrap().block_id;
        assert!(holds(&state, &named, &opened), "the pane is in the tab it named");
    }

    #[tokio::test]
    async fn an_agent_with_no_pane_reaches_none_and_a_parked_pane_only_itself() {
        let state = test_state();
        let mine = new_tab(&state).await;
        let some_pane = pane_in(&state, &mine).await;
        let mut cmd = CommandPaneOpenData { view: "sysinfo".into(), split_reference_block_id: Some(some_pane.clone()), ..Default::default() };
        assert!(keep_in_own_tab(&state.mstore, &[], &mut cmd).is_some());
        assert_eq!(cmd.split_reference_block_id, None, "no pane of its own: nothing to open beside");
        let parked = vec![("parked-pane".to_string(), None)];
        let mut cmd = CommandPaneOpenData { view: "sysinfo".into(), split_reference_block_id: Some("parked-pane".into()), ..Default::default() };
        assert_eq!(keep_in_own_tab(&state.mstore, &parked, &mut cmd), None, "its own pane, though parked");
        let mut cmd = CommandPaneOpenData { view: "sysinfo".into(), split_reference_block_id: Some(some_pane), ..Default::default() };
        assert!(keep_in_own_tab(&state.mstore, &parked, &mut cmd).is_some(), "a parked pane's tab is no tab");
    }
}
