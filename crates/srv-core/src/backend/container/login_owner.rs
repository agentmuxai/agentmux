// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Who a Claude login belongs to, asked of the provider.
//!
//! A container's copy of its account's login is either a plain refresh of that login (the refresh token rotated) or a
//! sign-in the container made as someone else. The account id in the container's own `.claude.json` cannot tell the
//! two apart: it can keep the id of an earlier account of the same container, and a new sign-in as that same earlier
//! account leaves it unchanged. The provider can: its profile call names the account an access token belongs to.
//!
//! The token goes only to the provider's own host, is never logged, and the answer is used only for its account id.
//! When the provider cannot be asked, or says nothing usable, the owner is unknown and the login is left where it is.

use std::time::Duration;

use zeroize::Zeroizing;

const PROFILE_URL: &str = "https://api.anthropic.com/api/oauth/profile";

static CLIENT: std::sync::LazyLock<reqwest::Client> = std::sync::LazyLock::new(|| crate::http_client::client_with(|b| b.timeout(Duration::from_secs(5))));

/// The access token in a `.credentials.json` text.
fn access_token(raw: &str) -> Option<Zeroizing<String>> {
    let value: serde_json::Value = serde_json::from_str(raw).ok()?;
    let token = value.pointer("/claudeAiOauth/accessToken")?.as_str()?;
    (!token.is_empty()).then(|| Zeroizing::new(token.to_string()))
}

/// The account id in the provider's profile answer.
fn account_in_profile(body: &str) -> Option<String> {
    let value: serde_json::Value = serde_json::from_str(body).ok()?;
    let id = value.pointer("/account/uuid")?.as_str()?;
    (!id.is_empty()).then(|| id.to_string())
}

/// The account id the provider says owns the login `raw`, or `None` when it cannot be asked (no token, offline, a
/// refusal) or answers with no account.
pub(super) async fn owner_of(raw: &str) -> Option<String> {
    let token = access_token(raw)?;
    let response = CLIENT.get(PROFILE_URL).bearer_auth(token.as_str()).header("anthropic-beta", "oauth-2025-04-20").send().await.ok()?;
    if !response.status().is_success() {
        return None;
    }
    account_in_profile(&response.text().await.ok()?)
}

/// What the container's login is taken to be signed in as, when it is time to write a refresh back: the id its
/// `.claude.json` names when that is the host's (the CLI keeps it, and nothing is asked of the provider); otherwise
/// the owner the provider named (`owner`, asked only then), and with neither, `None`: it cannot be said, so the login
/// stays where it is and is never replaced.
pub(super) fn settled_account(file_id: Option<&str>, host: &str, owner: Option<&str>) -> Option<String> {
    if !host.is_empty() && file_id == Some(host) {
        return Some(host.to_string());
    }
    owner.map(str::to_string)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_token_and_the_owner_are_read_from_their_json() {
        assert_eq!(access_token(r#"{"claudeAiOauth":{"accessToken":"a-1","refreshToken":"r-1"}}"#).as_deref().map(String::as_str), Some("a-1"));
        assert!(access_token(r#"{"claudeAiOauth":{"accessToken":""}}"#).is_none());
        assert!(access_token("not json").is_none());
        assert_eq!(account_in_profile(r#"{"account":{"uuid":"u-1","email":"x@example.com"},"organization":{}}"#).as_deref(), Some("u-1"));
        assert!(account_in_profile(r#"{"account":{}}"#).is_none());
        assert!(account_in_profile("<html>").is_none());
    }

    #[test]
    fn a_container_that_names_the_host_account_is_taken_at_its_word_without_asking() {
        assert_eq!(settled_account(Some("host"), "host", None).as_deref(), Some("host"));
    }

    #[test]
    fn a_leftover_id_is_overruled_by_the_provider_and_never_trusted_alone() {
        // The file names an earlier account, the provider says the login is the host's: it is the host's refresh.
        assert_eq!(settled_account(Some("earlier"), "host", Some("host")).as_deref(), Some("host"));
        // The provider says it is someone else's: that is a sign-in as another account.
        assert_eq!(settled_account(Some("earlier"), "host", Some("someone")).as_deref(), Some("someone"));
        // The provider can't be asked: the leftover id alone proves nothing, so nothing is said.
        assert_eq!(settled_account(Some("earlier"), "host", None), None);
        assert_eq!(settled_account(None, "host", None), None);
        // No file at all, but the provider answers.
        assert_eq!(settled_account(None, "host", Some("host")).as_deref(), Some("host"));
        // The host's own id unknown: nothing the file says matches it.
        assert_eq!(settled_account(Some(""), "", None), None);
    }
}
