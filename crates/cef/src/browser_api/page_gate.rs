// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! On which page a script may look (docs/specs/SPEC_BROWSER_PANE_SCRIPTS_TO_DEBUG_A_PAGE_2026_12_26.md §4): not one of
//! AgentMux's own, not one a Vault value was put into or that shows a secret once, and not one AgentMux couldn't check all of.
//! `Browser` `watch` and `eval` ask before they start and again before they answer, and an answer is given only when it is still
//! the same document. One look at a time per pane.

use std::collections::HashMap;
use std::sync::{Arc, LazyLock};

use parking_lot::Mutex;
use serde_json::{json, Value};

use super::cdp::CdpSession;
use crate::state::AppState;

/// What an agent is told when the page it looked at went away meanwhile.
pub(super) const PAGE_LEFT: &str = "the page was left or reloaded while it was being looked at, so there is no answer; it wasn't tried again";

/// The document a look was let into.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Admitted {
    document: String,
}

/// Whether `action` may look at the page pane `block_id` shows now.
pub(super) async fn admit(state: &Arc<AppState>, cdp: &mut CdpSession, block_id: &str, action: &str) -> Result<Admitted, String> {
    let tree = cdp.call("Page.getFrameTree", json!({})).await?;
    let frame = tree.pointer("/frameTree/frame").ok_or("couldn't read which page the pane is on")?;
    let text = |key: &str| frame.get(key).and_then(Value::as_str).unwrap_or("");
    if !is_page_scheme(text("url")) || at_port_of(&[text("url"), text("securityOrigin")], &own_ports(state)) {
        return Err(format!("{action} is refused on this page: it is one of AgentMux's own; the Debug tool is for AgentMux itself"));
    }
    let document = Some(text("loaderId")).filter(|l| !l.is_empty()).ok_or("couldn't read which page the pane is on")?.to_string();
    // Whatever the page did to the field's mark since: the value could be read from wherever the page put it.
    if super::typed_value::typed_into_now(state, cdp, block_id).await {
        return Err(format!(
            "{action} is refused on this tab: a Vault value was typed into this page, and a script could read it back from wherever the page shows it; use snapshot or find to read the page, or navigate the tab away ({action} is allowed again then)"
        ));
    }
    let scan = super::page_state::secret_boxes(cdp, None).await;
    if scan.vault_values > 0 {
        return Err(format!(
            "{action} is refused on this tab while it holds a Vault value or shows a secret once: use snapshot or find to read it, or Browser capture to save the secret; it is allowed again once the tab navigates away"
        ));
    }
    if !scan.complete || !scan.read_all {
        return Err(format!(
            "{action} is refused on this tab: AgentMux couldn't check all of the page for Vault values or secrets it shows once (too many elements, or a frame it can't read); use snapshot or find instead"
        ));
    }
    Ok(Admitted { document })
}

/// Whether the look may be answered: the page is still the one it was let into, and it may still be looked at.
pub(super) async fn still(state: &Arc<AppState>, cdp: &mut CdpSession, block_id: &str, action: &str, was: &Admitted) -> Result<(), String> {
    match admit(state, cdp, block_id, action).await {
        Ok(now) if now == *was => Ok(()),
        Ok(_) => Err(PAGE_LEFT.to_string()),
        Err(e) => Err(e),
    }
}

/// Whether the pane still shows the document `was`: the cheap half of [`still`].
pub(super) async fn same_document(cdp: &mut CdpSession, was: &Admitted) -> bool {
    super::typed_value::current_doc(cdp).await.is_some_and(|d| d == was.document)
}

/// Whether a call failed because the page went away under it.
pub(super) fn page_went(error: &str) -> bool {
    ["navigated or closed", "Cannot find context", "context was destroyed"].iter().any(|s| error.contains(s))
}

/// A page's own address, not one of the browser's or AgentMux's pages.
fn is_page_scheme(url: &str) -> bool {
    let scheme = url.split(':').next().unwrap_or("").to_ascii_lowercase();
    matches!(scheme.as_str(), "http" | "https" | "file" | "about" | "data" | "blob")
}

/// The port an `http` or `https` address (also inside a `blob:` one) is on.
fn port_of(address: &str) -> Option<u16> {
    let (scheme, rest) = address.strip_prefix("blob:").unwrap_or(address).split_once("://")?;
    let default = match scheme.to_ascii_lowercase().as_str() {
        "http" => 80,
        "https" => 443,
        _ => return None,
    };
    let host = rest.split(['/', '?', '#']).next()?.rsplit('@').next()?;
    let after = host.rsplit(']').next()?;
    match after.rsplit_once(':') {
        Some((_, port)) if !port.is_empty() => port.parse().ok(),
        _ => Some(default),
    }
}

/// Whether one of `addresses` is on a port of `own`. The host's name doesn't matter: any name can lead to this computer, and
/// the port in the address is the one connected to.
fn at_port_of(addresses: &[&str], own: &[u16]) -> bool {
    addresses.iter().filter_map(|a| port_of(a)).any(|p| own.contains(&p))
}

/// The ports AgentMux listens on: this one's own, and the range every AgentMux takes its server's ports from.
fn own_ports(state: &AppState) -> Vec<u16> {
    let ipc = *state.ipc_port.lock();
    let mut own = vec![ipc, *state.debug_port.lock()];
    let servers = state.backend_endpoints.lock().clone();
    let window = crate::commands::window::resolve_frontend_base_url(ipc).unwrap_or_default();
    own.extend([servers.web_endpoint, servers.ws_endpoint, window].iter().filter_map(|e| endpoint_port(e)));
    own.extend(agentmux_common::lan_firewall_rules::port_set(agentmux_common::lan_firewall_rules::TCP_PORTS).into_iter().flatten());
    own.retain(|p| *p != 0);
    own
}

/// The port in `127.0.0.1:1234`, with or without a scheme.
fn endpoint_port(endpoint: &str) -> Option<u16> {
    let host = endpoint.split_once("://").map_or(endpoint, |(_, rest)| rest);
    host.split('/').next()?.rsplit_once(':')?.1.parse().ok()
}

// ── One at a time ───────────────────────────────────────────────────────────

/// Which look is on in which pane.
static LOOKING: LazyLock<Mutex<HashMap<String, &'static str>>> = LazyLock::new(Default::default);

/// A pane's one look, until dropped.
#[derive(Debug)]
pub(super) struct Turn(String);

/// Take pane `block_id`'s turn for `action`; refused while another look is on there, naming it.
pub(super) fn take_turn(block_id: &str, action: &'static str) -> Result<Turn, String> {
    let mut on = LOOKING.lock();
    if let Some(running) = on.get(block_id) {
        return Err(format!("{action} is refused: {running} is still running in this pane, and one runs at a time; try again when it has answered"));
    }
    on.insert(block_id.to_string(), action);
    Ok(Turn(block_id.to_string()))
}

impl Drop for Turn {
    fn drop(&mut self) {
        LOOKING.lock().remove(&self.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_address_on_one_of_agentmuxs_ports_is_its_own_whatever_the_host_is_called() {
        let own = [29700, 5173];
        for at in ["http://127.0.0.1:29700/", "http://localhost:29700/x?y", "http://[::1]:29700", "https://made-up.example:29700/a", "http://u:p@127.0.0.1:5173/", "blob:http://127.0.0.1:29700/5b1c", "HTTP://127.1:29700/"] {
            assert!(at_port_of(&[at], &own), "{at}");
        }
        // The address of a blank page says nothing, and what opened it does.
        assert!(at_port_of(&["about:blank", "http://127.0.0.1:29700"], &own));
        for at in ["http://127.0.0.1:3000/", "http://localhost/?at=127.0.0.1:29700", "https://shop.example/29700", "http://a.example/#:29700", "about:blank", "file:///29700", ""] {
            assert!(!at_port_of(&[at], &own), "{at}");
        }
        assert_eq!((port_of("http://a.example"), port_of("https://a.example/")), (Some(80), Some(443)));
    }

    #[test]
    fn every_port_of_this_agentmux_and_the_range_all_of_them_use_is_its_own() {
        let state = AppState::default();
        *state.ipc_port.lock() = 41001;
        *state.debug_port.lock() = 41002;
        *state.backend_endpoints.lock() = crate::state::BackendEndpoints { ws_endpoint: "ws://127.0.0.1:41003".into(), web_endpoint: "127.0.0.1:41004".into() };
        let own = own_ports(&state);
        for port in [41001, 41002, 41003, 41004, 29700, 29799] {
            assert!(own.contains(&port), "{port}");
        }
        assert!(!own.contains(&0) && !own.contains(&3000));
        *state.debug_port.lock() = 0;
        assert!(!own_ports(&state).contains(&0), "no debugging port is no port");
    }

    #[test]
    fn only_a_pages_own_address_is_looked_at() {
        for url in ["https://a.example/", "http://localhost:3000", "file:///tmp/a.html", "about:blank", "data:text/html,x"] {
            assert!(is_page_scheme(url), "{url}");
        }
        for url in ["chrome://settings", "devtools://devtools/bundled/x.html", "chrome-extension://a/b", "agentmux://settings", ""] {
            assert!(!is_page_scheme(url), "{url}");
        }
    }

    #[test]
    fn one_look_at_a_time_and_the_refusal_names_the_one_that_is_on() {
        let turn = take_turn("pane-a", "watch").unwrap();
        let err = take_turn("pane-a", "eval").unwrap_err();
        assert!(err.contains("watch is still running"), "{err}");
        assert!(take_turn("pane-b", "eval").is_ok(), "another pane has a turn of its own");
        drop(turn);
        assert!(take_turn("pane-a", "eval").is_ok());
    }
}
