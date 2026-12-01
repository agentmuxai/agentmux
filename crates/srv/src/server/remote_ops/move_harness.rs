// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Whether the agent's harness (its CLI) can run on this computer (SPEC_MOVE_AN_AGENT_TO_ANOTHER_COMPUTER section 7, rows c and
//! 7.3 "missing CLI"), judged once when the offer arrives from the harness the signed offer names. A harness this computer has
//! needs no word. One it does not have but installs itself is said in what the person decides on and installs at the agent's first
//! start (npm ones; the others are installed from the Toolchain pane first, and the words say so). One this computer cannot have
//! at all (a harness it does not know, or a custom one that is not here) refuses the offer before anything is sent, naming it.

use crate::backend::providers::{get_provider, ProviderConfig};

/// What the harness the offer names comes to on this computer.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum HarnessCall {
    /// The offer names none (an older source), or the CLI is here.
    Fine,
    /// The CLI is not here and is installed at the agent's first start, or first by hand; said to the person deciding.
    Installs(String),
    /// This computer cannot have the CLI: the offer is refused.
    Unavailable(String),
}

/// The judgement, from what is known: the provider (when this computer knows the id), whether its CLI is here, and whether
/// AgentMux installs it. Pure, so the three answers are tested without a CLI on disk.
pub(crate) fn judge(harness: &str, provider: Option<&ProviderConfig>, located: bool, installable: bool) -> HarnessCall {
    let Some(provider) = provider else {
        return HarnessCall::Unavailable(format!("it runs on {harness}, a harness this computer does not know"));
    };
    if located {
        return HarnessCall::Fine;
    }
    if !installable {
        return HarnessCall::Unavailable(format!(
            "it runs on {harness}, whose CLI ({}) is not on this computer and is not one AgentMux installs: install it here first",
            provider.cli_command
        ));
    }
    if provider.npm_package.is_empty() {
        HarnessCall::Installs(format!("{harness} ({}) is not installed here: install it from the Toolchain pane before the agent can start", provider.cli_command))
    } else {
        HarnessCall::Installs(format!("{harness} ({}) is not installed here: it is installed when the agent first starts", provider.cli_command))
    }
}

/// Judges the harness the signed offer names against this computer.
pub(crate) async fn harness_call(harness: &str) -> HarnessCall {
    let harness = harness.trim();
    if harness.is_empty() {
        return HarnessCall::Fine;
    }
    let provider = get_provider(harness);
    let located = match provider {
        Some(p) => crate::server::cli_handlers::locate_provider_cli(p.id).await.is_some(),
        None => false,
    };
    let installable = crate::server::install_handlers::installable_provider(harness).is_ok();
    judge(harness, provider, located, installable)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn claude() -> &'static ProviderConfig {
        get_provider("claude").expect("claude is a provider")
    }

    #[test]
    fn a_cli_that_is_here_needs_no_word() {
        assert_eq!(judge("claude", Some(claude()), true, true), HarnessCall::Fine);
    }

    #[test]
    fn a_harness_that_is_not_here_but_is_installed_by_agentmux_is_said_not_refused() {
        match judge("claude", Some(claude()), false, true) {
            HarnessCall::Installs(note) => {
                assert!(note.contains("not installed here"), "{note}");
                assert!(note.contains("claude"), "{note}");
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn an_unknown_harness_or_one_agentmux_does_not_install_refuses_naming_it() {
        match judge("no-such-harness", None, false, false) {
            HarnessCall::Unavailable(why) => assert!(why.contains("no-such-harness"), "{why}"),
            other => panic!("{other:?}"),
        }
        match judge("claude", Some(claude()), false, false) {
            HarnessCall::Unavailable(why) => assert!(why.contains("install it here first"), "{why}"),
            other => panic!("{other:?}"),
        }
    }

    #[tokio::test]
    async fn an_offer_that_names_no_harness_is_not_judged() {
        assert_eq!(harness_call("").await, HarnessCall::Fine);
        assert_eq!(harness_call("   ").await, HarnessCall::Fine);
        assert!(matches!(harness_call("no-such-harness").await, HarnessCall::Unavailable(_)));
    }
}
