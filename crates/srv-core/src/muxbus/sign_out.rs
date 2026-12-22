// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Ending an AgentMux account sign-in at the sign-in service: its refresh token is revoked, and the address of the page
//! that ends the browser's session is made, for the caller to open where the person is. Without both, signing in again
//! soon after gives the same account back without asking.

use std::time::Duration;

use crate::backend::storage::muxbus::MuxBusCredentials;
use crate::backend::storage::muxbus_clear::SignInToEnd;

/// How long a revoke is waited for.
const REVOKE_WITHIN: Duration = Duration::from_secs(10);

/// Where the sign-out page returns to when the cloud publishes no Console: the app's own address.
const APP_RETURN: &str = "agentmux://auth/logout";

/// What ending a sign-in came to.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Ended {
    /// The sign-in service's sign-out page, which ends the browser's session.
    pub page: Option<String>,
    /// Why the sign-in was not revoked, in plain words.
    pub not_revoked: Option<String>,
}

/// Revoke `creds` and make the sign-out page's address. `console` is the Console's address as the cloud publishes it,
/// empty when it publishes none.
pub async fn end_session(http: &reqwest::Client, creds: &MuxBusCredentials, console: &str) -> Ended {
    if creds.cognito_domain.is_empty() || creds.client_id.is_empty() {
        return Ended::default();
    }
    let not_revoked = if creds.refresh_token.is_empty() { None } else { revoke(http, creds).await.err() };
    Ended { page: page_url(&creds.cognito_domain, &creds.client_id, console), not_revoked }
}

/// End every sign-in a sign-out cleared. `console` is the Console of the gateway in use; a sign-in under another gateway
/// returns to the app's own address. The page is the first there is, the gateway in use's before the other's, and every
/// token left valid is said.
pub async fn end_all(http: &reqwest::Client, found: Vec<SignInToEnd>, console: &str) -> Ended {
    let mut page = None;
    let mut left = Vec::new();
    for one in found {
        let console = if one.other_gateway.is_some() { "" } else { console };
        let ended = match (one.creds, one.keep) {
            (Err(e), _) => {
                tracing::warn!(error = %e, "muxbus: sign-out couldn't read a stored sign-in");
                Ended { page: None, not_revoked: Some("the stored sign-in could not be read".to_string()) }
            }
            (Ok(creds), Some(why)) => Ended { page: page_url(&creds.cognito_domain, &creds.client_id, console), not_revoked: Some(why) },
            (Ok(creds), None) => end_session(http, &creds, console).await,
        };
        page = page.or(ended.page);
        if let Some(why) = ended.not_revoked {
            left.push(match one.other_gateway {
                Some(label) => format!("for {label}, {why}"),
                None => why,
            });
        }
    }
    Ended { page, not_revoked: (!left.is_empty()).then(|| left.join("; ")) }
}

async fn revoke(http: &reqwest::Client, creds: &MuxBusCredentials) -> Result<(), String> {
    let url = format!("{}/oauth2/revoke", creds.cognito_domain);
    let form = [("token", creds.refresh_token.as_str()), ("client_id", creds.client_id.as_str())];
    match http.post(url).form(&form).timeout(REVOKE_WITHIN).send().await {
        Ok(answer) if answer.status().is_success() => Ok(()),
        Ok(answer) => Err(format!("the sign-in service refused to revoke it (HTTP {})", answer.status().as_u16())),
        Err(e) if e.is_timeout() => Err("the sign-in service did not answer in time".to_string()),
        Err(_) => Err("the sign-in service could not be reached".to_string()),
    }
}

/// The hosted sign-out page for this client, returning to the Console's own sign-out address.
fn page_url(cognito_domain: &str, client_id: &str, console: &str) -> Option<String> {
    let back = reqwest::Url::parse(console)
        .ok()
        .filter(|u| matches!(u.scheme(), "https" | "http"))
        .map(|u| format!("{}/auth/logout", u.origin().ascii_serialization()))
        .unwrap_or_else(|| APP_RETURN.to_string());
    let query = [("client_id", client_id), ("logout_uri", back.as_str())];
    reqwest::Url::parse_with_params(&format!("{cognito_domain}/logout"), query).ok().map(|u| u.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};

    /// A sign-in service on loopback that answers everything with `status`, recording each request and its body.
    async fn sign_in_service(status: u16) -> (String, Arc<Mutex<Vec<String>>>) {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let seen: Arc<Mutex<Vec<String>>> = Arc::default();
        let app = axum::Router::new().fallback({
            let seen = Arc::clone(&seen);
            move |method: axum::http::Method, uri: axum::http::Uri, body: String| {
                let seen = Arc::clone(&seen);
                async move {
                    seen.lock().unwrap().push(format!("{method} {} {body}", uri.path()));
                    axum::http::StatusCode::from_u16(status).unwrap()
                }
            }
        });
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        (base, seen)
    }

    fn signed_in_at(domain: &str) -> MuxBusCredentials {
        MuxBusCredentials {
            cognito_domain: domain.to_string(),
            client_id: "client-1".to_string(),
            access_token: "access".to_string(),
            refresh_token: "refresh-1".to_string(),
            id_token: String::new(),
            expires_at: 0,
            user_email: "pat@example.test".to_string(),
            user_sub: "sub-1".to_string(),
        }
    }

    #[tokio::test]
    async fn ending_a_sign_in_sends_one_revoke_and_names_the_sign_out_page() {
        let (base, seen) = sign_in_service(200).await;
        let ended = end_session(&reqwest::Client::new(), &signed_in_at(&base), "https://console.example.test/").await;
        assert_eq!(*seen.lock().unwrap(), ["POST /oauth2/revoke token=refresh-1&client_id=client-1"]);
        assert_eq!(ended.not_revoked, None);
        assert_eq!(ended.page, Some(format!("{base}/logout?client_id=client-1&logout_uri=https%3A%2F%2Fconsole.example.test%2Fauth%2Flogout")));
    }

    #[tokio::test]
    async fn a_revoke_that_fails_is_said_and_the_page_is_still_named() {
        let (base, _) = sign_in_service(400).await;
        let ended = end_session(&reqwest::Client::new(), &signed_in_at(&base), "").await;
        assert!(ended.not_revoked.is_some_and(|why| why.contains("HTTP 400")));
        assert_eq!(ended.page, Some(format!("{base}/logout?client_id=client-1&logout_uri=agentmux%3A%2F%2Fauth%2Flogout")));
    }

    fn to_end(domain: &str, other_gateway: Option<&str>, keep: Option<&str>) -> SignInToEnd {
        SignInToEnd { other_gateway: other_gateway.map(str::to_string), creds: Ok(signed_in_at(domain)), keep: keep.map(str::to_string) }
    }

    #[tokio::test]
    async fn each_gateways_sign_in_is_revoked_at_its_own_service_and_the_one_in_uses_page_is_named() {
        let (in_use, seen_in_use) = sign_in_service(200).await;
        let (other, seen_other) = sign_in_service(400).await;
        let found = vec![to_end(&in_use, None, None), to_end(&other, Some("staging"), None)];
        let ended = end_all(&reqwest::Client::new(), found, "https://console.example.test").await;
        assert_eq!((seen_in_use.lock().unwrap().len(), seen_other.lock().unwrap().len()), (1, 1));
        assert!(ended.page.is_some_and(|p| p.starts_with(&format!("{in_use}/logout?")) && p.contains("console.example.test")));
        assert!(ended.not_revoked.is_some_and(|why| why.starts_with("for staging, ") && why.contains("HTTP 400")));
    }

    #[tokio::test]
    async fn a_token_to_keep_is_not_sent_for_revoking_and_the_reason_is_said() {
        let (base, seen) = sign_in_service(200).await;
        let ended = end_all(&reqwest::Client::new(), vec![to_end(&base, None, Some("someone else uses it"))], "").await;
        assert!(seen.lock().unwrap().is_empty());
        assert_eq!(ended.not_revoked.as_deref(), Some("someone else uses it"));
        assert!(ended.page.is_some_and(|p| p.contains("agentmux%3A%2F%2Fauth%2Flogout")));
        assert_eq!(end_all(&reqwest::Client::new(), Vec::new(), "").await, Ended::default());
    }

    #[tokio::test]
    async fn a_sign_in_with_no_refresh_token_sends_nothing_and_one_with_no_sign_in_service_ends_nothing() {
        let (base, seen) = sign_in_service(200).await;
        let http = reqwest::Client::new();
        let no_refresh = MuxBusCredentials { refresh_token: String::new(), ..signed_in_at(&base) };
        assert!(end_session(&http, &no_refresh, "").await.page.is_some());
        assert_eq!(end_session(&http, &signed_in_at(""), "").await, Ended::default());
        assert!(seen.lock().unwrap().is_empty());
    }
}
