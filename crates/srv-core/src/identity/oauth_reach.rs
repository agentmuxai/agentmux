// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Whether a connect can finish from where this server is. In a cloud workspace the person's browser is on another
//! computer: a code flow returns to a loopback address that browser can't reach, and GitHub through AgentMux's own App
//! needs an AgentMux Cloud sign-in a workspace doesn't take. A device code with the person's own client needs neither.

use agentmux_common::server_kind::{caps, PageAccess};

use super::oauth_client::{OAuthFlow, ServiceOAuthConfig};

/// `Err` with the sentence the person is shown, when a connect of `cfg` can't be started on this server.
pub(super) fn check(cfg: &ServiceOAuthConfig, own_client: bool) -> Result<(), String> {
    refusal(cfg, own_client, caps().page_access).map_or(Ok(()), Err)
}

fn refusal(cfg: &ServiceOAuthConfig, own_client: bool, access: PageAccess) -> Option<String> {
    if access != PageAccess::CloudGateway || (matches!(cfg.flow, OAuthFlow::Device) && own_client) {
        return None;
    }
    let name = match cfg.provider {
        "github" => "GitHub",
        "google" => "Google",
        "microsoft" => "Microsoft",
        "slack" => "Slack",
        other => other,
    };
    Some(format!("{name} can't be connected from a cloud workspace yet. Connect it from the AgentMux desktop app for now."))
}

#[cfg(test)]
mod tests {
    use super::super::oauth_client::config_for;
    use super::*;

    fn said(provider: &str, own_client: bool, access: PageAccess) -> Option<String> {
        refusal(&config_for(provider).expect("a known provider"), own_client, access)
    }

    #[test]
    fn a_cloud_workspace_refuses_a_connect_that_cannot_come_back_to_it() {
        for provider in ["google", "microsoft", "slack"] {
            for own_client in [false, true] {
                let why = said(provider, own_client, PageAccess::CloudGateway).expect(provider);
                assert!(why.contains("cloud workspace") && why.contains("desktop app"), "{why}");
            }
        }
        let github = said("github", false, PageAccess::CloudGateway).expect("AgentMux's own App");
        assert!(github.starts_with("GitHub can't be connected"), "{github}");
    }

    #[test]
    fn a_device_code_with_the_persons_own_app_needs_nothing_back() {
        assert_eq!(said("github", true, PageAccess::CloudGateway), None);
    }

    #[test]
    fn a_server_on_the_persons_computer_is_not_refused() {
        for access in [PageAccess::HostProves, PageAccess::ConfirmedBrowserSession] {
            for provider in ["github", "google", "microsoft", "slack"] {
                assert_eq!(said(provider, false, access), None, "{provider}");
            }
        }
    }
}
