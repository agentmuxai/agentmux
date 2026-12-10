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

/// What the host says for a pane no window draws (`resolver.rs`: no live browser for it, and no page holding its block).
const HOST_UNKNOWN_BLOCK: &str = "UNKNOWN_BLOCK_ID";

/// What an agent is told for a pane no window draws, in place of the host's `UNKNOWN_BLOCK_ID`. [`NOT_RENDERED`] starts
/// the answer for a browser pane that is in the store but has no page (docked in a tab no window shows, or its window
/// is closed); [`PANE_GONE`] one that is not in the store at all.
pub(crate) const NOT_RENDERED: &str = "PANE_NOT_RENDERED";
pub(crate) const PANE_GONE: &str = "PANE_GONE";

/// `refusal` as the agent should read it: the host's "no window's DOM contains" for a pane says whether the pane is
/// gone or just not drawn (#49722). Any other answer comes back as it was. A pane that is not a browser pane (an
/// agent's own pane an action was aimed at) keeps the host's words.
pub(crate) fn explain_unknown_block(mstore: &Store, pane: Option<&str>, refusal: String) -> String {
    if !refusal.starts_with(HOST_UNKNOWN_BLOCK) {
        return refusal;
    }
    let Some(pane) = pane else { return refusal };
    let id = super::ui_handlers::banner_for(pane).0;
    let Some(block) = mstore.get::<Block>(&id).ok().flatten() else {
        return format!("{PANE_GONE}: the pane {id} was closed or never existed, so there is nothing to drive. Browser open a new one");
    };
    if block.meta.get("view").and_then(|v| v.as_str()) != Some("browser") {
        return refusal;
    }
    let place = match tab_of(mstore, &id) {
        Some((tab_id, name)) => format!(" It is in {}.", tab_words(&tab_id, &name)),
        None => String::new(),
    };
    format!(
        "{NOT_RENDERED}: the pane {id} exists but no window is drawing it, so it has no page to drive.{place} Its tab is not shown by any window (it is behind another tab, or its window is closed). Show that tab, or Browser close this pane and open again with floating: true"
    )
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
    fn browser_pane_in_store(store: &Store) -> Block {
        crate::backend::wcore::ensure_initial_data(store).unwrap();
        let mut block = store.get_all::<Block>().unwrap().into_iter().next().expect("seeded block");
        block.meta.insert("view".to_string(), serde_json::json!("browser"));
        store.update(&mut block).unwrap();
        block
    }

    #[test]
    fn a_browser_pane_no_window_draws_is_told_apart_from_a_pane_that_is_gone() {
        let store = Store::open_in_memory().unwrap();
        let block = browser_pane_in_store(&store);
        let host = "UNKNOWN_BLOCK_ID: no window's DOM contains a [data-blockid=\"x\"] element (probed 4 windows)".to_string();
        let drawn_not = explain_unknown_block(&store, Some(&block.oid), host.clone());
        assert!(drawn_not.starts_with(NOT_RENDERED) && drawn_not.contains(&block.oid) && drawn_not.contains("floating: true"), "{drawn_not}");
        assert!(!drawn_not.contains("UNKNOWN_BLOCK_ID"), "{drawn_not}");
        let gone = explain_unknown_block(&store, Some("no-such-pane"), host);
        assert!(gone.starts_with(PANE_GONE) && gone.contains("no-such-pane"), "{gone}");
    }

    #[test]
    fn an_unknown_block_that_is_not_a_browser_pane_keeps_the_hosts_words() {
        let store = Store::open_in_memory().unwrap();
        crate::backend::wcore::ensure_initial_data(&store).unwrap();
        let mut block = store.get_all::<Block>().unwrap().into_iter().next().expect("seeded block");
        block.meta.insert("view".to_string(), serde_json::json!("term"));
        store.update(&mut block).unwrap();
        let host = "UNKNOWN_BLOCK_ID: no window's DOM contains a [data-blockid=\"x\"] element (probed 1 windows)".to_string();
        assert_eq!(explain_unknown_block(&store, Some(&block.oid), host.clone()), host);
        assert_eq!(explain_unknown_block(&store, None, host.clone()), host);
    }

    #[test]
    fn another_answer_is_not_explained_as_an_unknown_block() {
        let store = Store::open_in_memory().unwrap();
        let block = browser_pane_in_store(&store);
        for other in ["pane \"x\" is paused", "", "this page is not being shown"] {
            assert_eq!(explain_unknown_block(&store, Some(&block.oid), other.to_string()), other);
        }
    }
}
