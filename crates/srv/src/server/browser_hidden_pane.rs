// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Where a browser pane is, when a click on it is refused because its page is not being shown. The host words the
//! refusal (`click_delivery::PAGE_HIDDEN`) and cannot say which tab the pane is in; srv can, so an agent that is told
//! "not shown" is also told which tab to bring forward (#49373).

use agentmux_common::browser_control_types::PAGE_NOT_SHOWN;

use crate::backend::obj::{Block, Tab};
use crate::backend::storage::store::Store;

/// The pane a host request is about (its `block_id`), noted as an agent's call on it (see `browser_agent_calls`).
pub(crate) fn noted_pane(body: &serde_json::Value) -> Option<String> {
    let pane = body.get("block_id").and_then(|v| v.as_str())?.to_string();
    crate::server::browser_agent_calls::note(&super::ui_handlers::banner_for(&pane).0);
    Some(pane)
}

/// `refusal` with the pane's tab added, when it is the answer for a page that is not being shown and the pane's tab is
/// known. Any other answer, and a pane whose tab is gone, comes back as it was.
pub(crate) fn with_tab(mstore: &Store, pane: Option<&str>, refusal: String) -> String {
    if !refusal.starts_with(PAGE_NOT_SHOWN) {
        return refusal;
    }
    let Some(pane) = pane else { return refusal };
    match tab_of(mstore, &super::ui_handlers::banner_for(pane).0) {
        Some((tab_id, name)) => format!("{refusal}. The pane is in {}", tab_words(&tab_id, &name)),
        None => refusal,
    }
}

/// The pane's tab: its id and its name (empty when it has none).
fn tab_of(mstore: &Store, pane: &str) -> Option<(String, String)> {
    let block = mstore.get::<Block>(pane).ok().flatten()?;
    let tab_id = block.parentoref.strip_prefix("tab:")?.to_string();
    let tab = mstore.get::<Tab>(&tab_id).ok().flatten()?;
    Some((tab_id, tab.name))
}

fn tab_words(tab_id: &str, name: &str) -> String {
    match name.trim() {
        "" => format!("tab_id {tab_id}"),
        name => format!("the tab {name:?} (tab_id {tab_id})"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tab_is_named_by_its_name_and_id_or_by_its_id_alone() {
        assert_eq!(tab_words("t1", "Docs"), "the tab \"Docs\" (tab_id t1)");
        assert_eq!(tab_words("t1", "  "), "tab_id t1");
    }

    #[test]
    fn the_refusal_for_a_page_not_shown_names_the_tab_the_pane_is_in() {
        let store = Store::open_in_memory().unwrap();
        crate::backend::wcore::ensure_initial_data(&store).unwrap();
        let block = store.get_all::<Block>().unwrap().into_iter().next().expect("seeded block");
        let tab_id = block.parentoref.strip_prefix("tab:").expect("a block in a tab").to_string();
        let mut tab = store.get::<Tab>(&tab_id).unwrap().expect("its tab");
        tab.name = "Research".to_string();
        store.update(&mut tab).unwrap();
        let answer = with_tab(&store, Some(&block.oid), format!("{PAGE_NOT_SHOWN} (its tab is in the background), so it takes no clicks"));
        assert!(answer.ends_with(&format!(". The pane is in the tab \"Research\" (tab_id {tab_id})")), "{answer}");
    }

    #[test]
    fn another_answer_is_left_alone() {
        let store = Store::open_in_memory().unwrap();
        for other in ["the click was sent but the page never received it", "pane \"x\" is paused", ""] {
            assert_eq!(with_tab(&store, Some("b1"), other.to_string()), other);
        }
    }

    #[test]
    fn a_pane_whose_tab_is_unknown_gets_the_answer_as_it_was() {
        let store = Store::open_in_memory().unwrap();
        let answer = format!("{PAGE_NOT_SHOWN} (its tab is in the background)");
        assert_eq!(with_tab(&store, Some("gone"), answer.clone()), answer);
    }
}
