// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The Vault request for a key a moved agent's route needs and this computer does not have (SPEC_MOVE_AN_AGENT_TO_ANOTHER_COMPUTER
//! section 7.3, "route and key"). A move never copies a key's value; the agent arrives on its harness's own sign-in and the person is
//! asked, in the Vault, to add the key. The request names the agent (by its uid, the id the agent's own requests carry, which is how
//! its My Agents row and the Vault pane find it) and the key's label and nothing else, and it is the same
//! request an agent's own `Vault request` would file: the person fills the entry in or dismisses it, and nothing waits on the answer.

use agentmux_common::server_kind::VaultRequests;

use crate::backend::vault::requests::{requests, Asked, VaultRequest};

/// The kind of entry a route's key is.
const KEY_KIND: &str = "api-key";

/// The request, built from the agent (its uid) and the key's label.
pub(super) fn request_for(uid: &str, name: &str, key_label: &str) -> VaultRequest {
    VaultRequest {
        id: uuid::Uuid::new_v4().to_string(),
        agent: uid.to_string(),
        agent_uid: uid.to_string(),
        kind: KEY_KIND.to_string(),
        label: key_label.to_string(),
        why: format!(
            "{name} moved here from another computer and its model route needs this key. Once it is added the agent takes the route by itself, billed to this key and not to a plan; that costs money for every turn until it is stopped."
        ),
        requested_ms: agentmux_common::time::now_ms_u64(),
        // No pane: the agent has not started here, so the person answers it in the Vault.
        block_id: String::new(),
        pane: String::new(),
        vault: String::new(),
        fields: None,
    }
}

/// Files the request and leaves it for the person; the agent does not wait on it. A new request is published, so a Vault pane or an
/// agent row that is already open lists it at once (they learn of requests only from the Vault event). Nothing is filed where
/// nobody could answer it (`vault.requests`).
pub(super) fn ask(broker: &crate::backend::mps::Broker, uid: &str, name: &str, key_label: &str) {
    ask_where(agentmux_common::server_kind::caps().vault_requests, broker, uid, name, key_label);
}

fn ask_where(answerable: VaultRequests, broker: &crate::backend::mps::Broker, uid: &str, name: &str, key_label: &str) {
    if !crate::server::vault_handlers::someone_can_give(answerable, KEY_KIND, key_label) {
        tracing::info!(uid, "agent move: its route's key can't be asked for here, so no Vault request was filed");
        return;
    }
    if let Asked::Waiting { new: true, .. } = requests().ask(request_for(uid, name, key_label), false) {
        crate::server::vault_handlers::publish_change(broker);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_request_names_the_agent_by_its_uid_and_the_key_and_is_of_a_kind_the_vault_knows() {
        let r = request_for("uid-alpha-1", "Alpha", "OpenRouter API key");
        assert_eq!((r.agent.as_str(), r.label.as_str()), ("uid-alpha-1", "OpenRouter API key"), "the uid, as an agent's own request carries it, not its slug or name");
        assert!(crate::backend::vault::kinds::kind(&r.kind).is_some(), "{} is not a Vault kind", r.kind);
        assert!(r.why.contains("Alpha moved here"), "{}", r.why);
        assert!(r.why.contains("takes the route by itself") && r.why.contains("costs money for every turn until it is stopped"), "{}", r.why);
        assert!(r.block_id.is_empty(), "the agent has no pane here yet");
    }

    #[tokio::test]
    async fn asking_leaves_one_request_open_for_the_person() {
        let state = crate::server::tests::test_state();
        let label = format!("Move key test {}", uuid::Uuid::new_v4());
        ask(&state.broker, "beta", "Beta", &label);
        let open = requests().list().into_iter().filter(|r| r.label == label).count();
        assert_eq!(open, 1);
    }

    #[tokio::test]
    async fn where_only_the_one_key_can_be_given_no_request_is_filed_for_another() {
        let state = crate::server::tests::test_state();
        let other = format!("Move key test {}", uuid::Uuid::new_v4());
        ask_where(VaultRequests::KeyOnly, &state.broker, "gamma", "Gamma", &other);
        assert!(requests().list().iter().all(|r| r.label != other), "nobody could answer it");
        // The one key a page can give is still asked for.
        let key = crate::backend::dsh_balance::KEY_LABEL;
        ask_where(VaultRequests::KeyOnly, &state.broker, "uid-move-gamma", "Gamma", key);
        assert!(requests().list().iter().any(|r| r.agent == "uid-move-gamma" && r.label == key));
    }
}
