// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Moving an agent to another account of its CLI provider keeps the other accounts it used through its template.

use super::*;

/// A seeded template `tpl` linked to a Claude account `a` and a GitHub account `gh`; `kid` is made from it with no link of
/// its own, so it uses the template's.
fn kid_of_a_template(state: &AppState) {
    for a in [mail("a", "valid", "a@x.com"), mail("b", "valid", "b@x.com"), account("gh", "github", "valid")] {
        state.id_store.identity_upsert(&a).unwrap();
    }
    let mut tpl = crate::backend::storage::agents::test_agent_def("tpl", "Template", "claude", "host", 1, "");
    tpl.is_seeded = 1;
    state.mstore.agent_def_insert(&mut tpl).unwrap();
    let mut kid = crate::backend::storage::agents::test_agent_def("kid", "Kid", "claude", "host", 1, "");
    kid.parent_id = "tpl".to_string();
    state.mstore.agent_def_insert(&mut kid).unwrap();
    state.identity_store.agent_identity_link("tpl", "a", "claude").unwrap();
    state.identity_store.agent_identity_link("tpl", "gh", "github").unwrap();
}

fn effective(state: &AppState, agent: &str) -> Vec<(String, String)> {
    let def = state.mstore.agent_def_list().unwrap().into_iter().find(|d| d.id == agent).unwrap();
    let mut links: Vec<(String, String)> =
        crate::identity::resolver::effective_identity_links(&state.mstore, &state.identity_store, &def).unwrap().into_iter().map(|l| (l.provider, l.account_id)).collect();
    links.sort();
    links
}

/// The move writes one link of the agent's own, which ends its use of the template's: the GitHub account is carried over first.
#[tokio::test]
async fn moving_an_agent_that_uses_its_templates_accounts_keeps_its_other_accounts() {
    let state = test_state();
    kid_of_a_template(&state);
    assert_eq!(effective(&state, "kid"), [("claude".to_string(), "a".to_string()), ("github".to_string(), "gh".to_string())]);
    let to = state.id_store.identity_list(None).unwrap().into_iter().find(|a| a.id == "b").unwrap();

    moves::relink(&state, "kid", &to, "claude").unwrap();

    assert_eq!(effective(&state, "kid"), [("claude".to_string(), "b".to_string()), ("github".to_string(), "gh".to_string())]);
    assert_eq!(effective(&state, "tpl"), [("claude".to_string(), "a".to_string()), ("github".to_string(), "gh".to_string())], "the template is not touched");
}

#[tokio::test]
async fn the_templates_account_lifts_the_mark_of_an_agent_that_uses_it() {
    let state = test_state();
    let tab = new_tab(&state).await;
    kid_of_a_template(&state);
    let block = pane(&state, &tab, "kid", "Kid", "", None, false).await;
    mark_launch_blocked(&state, &block, json!({}));

    clear_signed_out(&state.mstore, &state.identity_store, &state.event_bus, "gh");
    assert!(marked(&state, &block), "the template's GitHub account is not the pane's");
    clear_signed_out(&state.mstore, &state.identity_store, &state.event_bus, "a");
    assert!(!marked(&state, &block));
    cleanup(&[&block]);
}
