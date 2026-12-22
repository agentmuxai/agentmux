// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

pub mod agent_credentials;
pub mod assistant_wake;
pub mod away_install;
pub mod away_open;
pub mod body_seal;
pub mod cloud_installs;
pub mod cloud_limits;
pub mod cloud_subscriber;
pub mod delivery_status;
pub mod discovery;
pub mod gateway;
pub mod gateway_binding;
pub mod host_adopt;
pub mod github_broker;
pub mod install_presence;
pub mod wan_lease;
pub mod pkce;
pub mod push_notify;
pub mod push_seal;

/// Whether this server offers a person-driven AgentMux account sign-in.
/// Web workspaces receive the account from their host and must not offer a
/// second sign-in flow.
pub fn account_sign_in_offered() -> bool {
    account_sign_in_offered_for(agentmux_common::server_kind::server_kind())
}

fn account_sign_in_offered_for(kind: agentmux_common::server_kind::ServerKind) -> bool {
    matches!(
        agentmux_common::server_kind::caps_for(kind).account_sign_in,
        agentmux_common::server_kind::SignIn::Offered | agentmux_common::server_kind::SignIn::OptionalOffByDefault
    )
}

/// Whether the person's account may supply the relay credential for this
/// server. Workspace-scoped relay credentials are a separate path.
pub fn person_account_relay_allowed() -> bool {
    person_account_relay_allowed_for(agentmux_common::server_kind::server_kind())
}

/// `person_account_relay_allowed` for one kind of server: the sign-in is offered and the relay capability is on.
pub fn person_account_relay_allowed_for(kind: agentmux_common::server_kind::ServerKind) -> bool {
    account_sign_in_offered_for(kind) && agentmux_common::server_kind::caps_for(kind).relay_connect
}

/// What a sender on a cloud workspace is told beside "agent not found": no other computer was asked, and why.
const CLOUD_WORKSPACE_REACH: &str = "This is a cloud workspace: it can't reach agents on other computers, and they can't reach it. \
     Review and CI notices don't arrive here either: check your pull requests directly.";

/// The sentence for a server that is not on the relay (a cloud workspace); `None` for one that can be.
pub fn unreachable_note() -> Option<&'static str> {
    unreachable_note_for(agentmux_common::server_kind::server_kind())
}

fn unreachable_note_for(kind: agentmux_common::server_kind::ServerKind) -> Option<&'static str> {
    (!agentmux_common::server_kind::caps_for(kind).relay_connect).then_some(CLOUD_WORKSPACE_REACH)
}

#[cfg(test)]
mod capability_tests {
    use super::{account_sign_in_offered_for, person_account_relay_allowed, person_account_relay_allowed_for, unreachable_note_for};
    use agentmux_common::server_kind::{caps_for, ServerKind};

    #[test]
    fn web_does_not_offer_person_account_sign_in_or_person_account_relay() {
        assert!(!account_sign_in_offered_for(ServerKind::Web));
        assert!(!caps_for(ServerKind::Web).relay_connect);
    }

    #[test]
    fn only_a_cloud_workspace_says_that_no_other_computer_can_be_reached() {
        let note = unreachable_note_for(ServerKind::Web).expect("a cloud workspace says it");
        assert!(note.contains("cloud workspace") && note.contains("other computers") && note.contains("Review and CI notices"), "{note}");
        assert!(!note.contains("  "), "one sentence after another: {note}");
        assert_eq!(unreachable_note_for(ServerKind::Desktop), None);
        assert_eq!(unreachable_note_for(ServerKind::Headless), None);
    }

    #[test]
    fn desktop_and_headless_keep_their_existing_sign_in_capabilities() {
        assert!(account_sign_in_offered_for(ServerKind::Desktop));
        assert!(account_sign_in_offered_for(ServerKind::Headless));
        assert!(caps_for(ServerKind::Desktop).relay_connect);
        assert!(person_account_relay_allowed());
    }

    #[test]
    fn the_person_account_relay_is_allowed_on_desktop_and_headless_and_never_on_web() {
        assert!(person_account_relay_allowed_for(ServerKind::Desktop));
        assert!(person_account_relay_allowed_for(ServerKind::Headless));
        assert!(!person_account_relay_allowed_for(ServerKind::Web));
    }
}
pub mod relay;
pub mod relay_watch;
pub mod server_hooks;
pub mod sign_in_ends;
pub mod sign_out;
pub mod wan_presence;
pub mod wan_publish;
pub mod wan_key_revocation;
pub mod wan_verify;
pub mod ws_connect;

use crate::backend::storage::muxbus::MuxBusCredentials;
use crate::broker::CredentialState;

/// Identifier MuxBus's single global credential set is registered under
/// with both the broker scheduler (`crate::broker`) and the OS keychain
/// (`backend::storage::muxbus`'s `secret_store` key) — deliberately the same
/// string in both places so the two are trivially correlated in logs.
pub const CREDENTIAL_ID: &str = "muxbus:global";

/// Why the stored AgentMux Cloud sign-in can't work anymore, or `None` if it
/// still can (docs/specs/SPEC_CLOUD_SETTINGS_DISCOVERY_2026_09_27.md §3.3).
/// Stale means only a new sign-in helps:
/// - the cloud publishes a different desktop client id than the one the
///   credential was issued to (it belongs to a user pool the cloud has left);
/// - or the broker's refresh was refused outright (`NeedsReauth` with
///   `rejected`), and the stored token isn't fresh. A fresh one means someone
///   signed in since, possibly from another channel sharing the store; the
///   broker catches up on its next check.
///
/// Transient failures that merely piled up into `NeedsReauth` are not stale:
/// the network coming back can still cure them.
pub(crate) fn stale_sign_in_reason(
    broker: Option<&CredentialState>,
    creds: &MuxBusCredentials,
    discovered: Option<&discovery::CloudSettings>,
) -> Option<String> {
    if discovery::client_id_superseded(discovered, &creds.client_id) {
        return Some("the sign-in belongs to a user pool AgentMux Cloud no longer uses".to_string());
    }
    match broker {
        Some(CredentialState::NeedsReauth { rejected: true, reason, .. })
            if !(creds.is_valid() && !creds.nearly_expired()) =>
        {
            Some(format!("the sign-in was refused: {reason}"))
        }
        _ => None,
    }
}

/// [`stale_sign_in_reason`] against the global broker and the cloud's
/// published settings (cached, see `discovery::cloud_settings`).
pub async fn stale_sign_in(creds: &MuxBusCredentials, http: &reqwest::Client) -> Option<String> {
    let broker = crate::broker::get_global().and_then(|s| s.state(CREDENTIAL_ID));
    let discovered = discovery::cloud_settings(http).await;
    stale_sign_in_reason(broker.as_ref(), creds, discovered.as_ref())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn creds(client_id: &str, expires_in: i64) -> MuxBusCredentials {
        MuxBusCredentials {
            client_id: client_id.to_string(),
            access_token: "at".to_string(),
            refresh_token: "rt".to_string(),
            expires_at: agentmux_common::time::now_secs() + expires_in,
            ..Default::default()
        }
    }

    fn needs_reauth(rejected: bool) -> CredentialState {
        CredentialState::NeedsReauth { since_unix: 0, reason: "invalid_grant".to_string(), rejected }
    }

    fn published(client_id: &str) -> discovery::CloudSettings {
        let doc = format!(
            r#"{{"version":1,"api":"https://a.test","ws":"wss://b.test","cognito":{{"domain":"https://c.test","clientId":"{client_id}"}}}}"#
        );
        // A local relay's document may name any host.
        discovery::parse(&doc, "http://localhost:3100").unwrap()
    }

    #[test]
    fn a_refused_refresh_is_stale_until_a_fresh_token_is_stored() {
        let expired = creds("client", -10);
        assert!(stale_sign_in_reason(Some(&needs_reauth(true)), &expired, None).is_some());
        // Nearly expired counts too: that is when the refresh was attempted.
        assert!(stale_sign_in_reason(Some(&needs_reauth(true)), &creds("client", 60), None).is_some());
        // Signed in again (here or from another channel): not stale.
        assert!(stale_sign_in_reason(Some(&needs_reauth(true)), &creds("client", 3600), None).is_none());
    }

    #[test]
    fn piled_up_transient_failures_and_healthy_states_are_not_stale() {
        let expired = creds("client", -10);
        assert!(stale_sign_in_reason(Some(&needs_reauth(false)), &expired, None).is_none());
        assert!(stale_sign_in_reason(Some(&CredentialState::Fresh), &expired, None).is_none());
        let failed = CredentialState::Failed { consecutive_failures: 2, last_error: "net".to_string(), offline: false };
        assert!(stale_sign_in_reason(Some(&failed), &expired, None).is_none());
        assert!(stale_sign_in_reason(None, &expired, None).is_none());
    }

    #[test]
    fn a_sign_in_from_a_client_the_cloud_no_longer_publishes_is_stale_even_while_its_token_lasts() {
        let valid = creds("old-client", 3600);
        let reason = stale_sign_in_reason(Some(&CredentialState::Fresh), &valid, Some(&published("new-client")));
        assert!(reason.unwrap().contains("user pool"));
        assert!(stale_sign_in_reason(Some(&CredentialState::Fresh), &valid, Some(&published("old-client"))).is_none());
    }
}
