// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A sign-in to an account links the agents of its provider that have no account (#50889).
//!
//! Signing a pane in to a working account clears the signed-out state of every pane on that account ([`super::after_sign_in`]), but an
//! agent that has no account of its provider at all is on no account, so the sign-in never reached it: it stayed signed out until a
//! person linked it by hand, one agent at a time. On the harnesses that keep their login in a folder of the account (Codex, Grok,
//! Muse, Antigravity) the sign-in is for the machine's login, so the agents with no account of that provider are linked to the
//! account that just signed in, and the clearing that follows reaches them. Claude is left out: an unlinked Claude agent runs on the
//! machine's own login, which a link would replace.
//!
//! Only an agent with no link of that provider is touched: an agent bound to another account of it (a person's choice, or a move
//! onto an account with quota) keeps it. A template is not an agent, and a key account (an API key) is never linked this way.

use std::collections::HashSet;

use crate::backend::storage::identities::SecretRef;
use crate::server::AppState;

use super::canonical;

/// The agents among `defs` (id, provider, is a seeded template) that have no link of `provider` in `linked` (agent id, provider).
fn unlinked(defs: &[(String, String, bool)], linked: &HashSet<(String, String)>, provider: &str) -> Vec<String> {
    defs.iter()
        .filter(|(_, p, template)| !*template && canonical(p) == provider)
        .filter(|(id, _, _)| !linked.iter().any(|(a, lp)| a == id && canonical(lp) == provider))
        .map(|(id, _, _)| id.clone())
        .collect()
}

/// Links the agents of `account_id`'s provider that have no account of it to that account, when it is a login folder's account.
/// Returns the agents linked. BLOCKING.
pub(super) fn link(state: &AppState, account_id: &str) -> Vec<String> {
    let Some(account) = state.id_store.identity_get(account_id).ok().flatten() else { return Vec::new() };
    if !matches!(account.secret_ref, SecretRef::OAuthConfigDir { .. }) {
        return Vec::new();
    }
    let provider = canonical(&account.provider);
    if !super::login_recheck::FILE_PROVIDERS.contains(&provider.as_str()) {
        return Vec::new();
    }
    let defs: Vec<(String, String, bool)> =
        state.mstore.agent_def_list().unwrap_or_default().into_iter().map(|d| (d.id, d.provider, d.is_seeded != 0)).collect();
    let linked: HashSet<(String, String)> =
        state.identity_store.agent_identity_list_all().unwrap_or_default().into_iter().map(|l| (l.agent_id, l.provider)).collect();
    let mut done = Vec::new();
    for agent in unlinked(&defs, &linked, &provider) {
        match state.identity_store.agent_identity_link(&agent, account_id, &account.provider) {
            Ok(_) => done.push(agent),
            Err(e) => tracing::warn!(agent = %agent, error = %e, "sign-in: could not link an agent with no account"),
        }
    }
    if !done.is_empty() {
        tracing::info!(linked = done.len(), provider = %provider, "sign-in: linked the agents with no account of the provider to the account that signed in");
        state.broker.publish_event::<crate::backend::mps_events::IdentityAccountsChanged>(&(), vec![], 0);
        // As every other link says so: each agent's own listeners, and the subagent watcher, whose one-shot config-dir resolution
        // can have run ahead of this binding.
        for agent in &done {
            state.broker.publish_event_for::<crate::backend::mps_events::AgentIdentitiesChanged>(agent, &(), vec![], 0);
        }
        if let Some(watcher) = crate::backend::subagent_watcher::global() {
            watcher.recheck_all_watched_agents();
        }
    }
    done
}

#[cfg(test)]
mod tests {
    use super::*;

    fn def(id: &str, provider: &str, template: bool) -> (String, String, bool) {
        (id.to_string(), provider.to_string(), template)
    }

    fn links(pairs: &[(&str, &str)]) -> HashSet<(String, String)> {
        pairs.iter().map(|(a, p)| (a.to_string(), p.to_string())).collect()
    }

    #[test]
    fn only_agents_of_the_provider_with_no_link_of_it_are_picked() {
        let defs = vec![def("a", "muse", false), def("b", "muse", false), def("c", "muse", false), def("d", "claude", false)];
        let linked = links(&[("b", "muse"), ("d", "claude")]);
        assert_eq!(unlinked(&defs, &linked, "muse"), vec!["a".to_string(), "c".to_string()]);
    }

    #[test]
    fn a_link_of_another_provider_does_not_count_and_a_template_is_not_an_agent() {
        let defs = vec![def("a", "muse", false), def("t", "muse", true)];
        let linked = links(&[("a", "github")]);
        assert_eq!(unlinked(&defs, &linked, "muse"), vec!["a".to_string()]);
    }

    #[test]
    fn everyone_linked_leaves_nothing_to_do() {
        let defs = vec![def("a", "muse", false)];
        assert!(unlinked(&defs, &links(&[("a", "muse")]), "muse").is_empty());
    }
}
