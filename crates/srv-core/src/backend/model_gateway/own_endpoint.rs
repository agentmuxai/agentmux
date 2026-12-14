// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A container agent on a model server of its own (`docs/specs/SPEC_CONTAINER_AGENT_MODEL_ENDPOINT_2026_12_13.md`).
//!
//! On the host a Claude Code agent whose environment names a server other than Anthropic's gets that address and its key
//! in its own environment (`spawn_env::endpoint::apply`). A container agent is given neither: it is pointed at the
//! gateway's route [`ROUTE_ID`] with a token of its own, which `container::key_route` ties to the container's address, and
//! srv keeps what the agent asked for here, in memory, and makes the call. The key is resolved from the Vault for each
//! request, so closing the Vault to the agent ends its use at the next request, and it is never in the container.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use super::catalog::Model;
use crate::backend::spawn_env::endpoint::Endpoint;

/// The gateway route of an agent's own server. Not in the catalog: it has no models, no prices and no fixed upstream.
pub const ROUTE_ID: &str = "own";

/// What a request to the agent's own server is counted at: nothing. AgentMux can't see a bill for a person's own server.
pub static MODEL: Model = Model { id: "own-server", label: "the agent's own server", context: 200_000, tools: true, thinking: true, images: true, price_in: 0.0, price_out: 0.0, price_cache_read: 0.0 };

/// Whether `route` is the route of an agent's own server.
pub fn is_own(route: &str) -> bool {
    route == ROUTE_ID
}

fn table() -> &'static Mutex<HashMap<String, Endpoint>> {
    static TABLE: OnceLock<Mutex<HashMap<String, Endpoint>>> = OnceLock::new();
    TABLE.get_or_init(Default::default)
}

/// Records what the agent `def_id` asked for, as written: the address and the key references. It lives for this srv launch,
/// as the agent's gateway tokens do, and is written again at every turn.
pub fn set(def_id: &str, endpoint: Endpoint) {
    table().lock().unwrap().insert(def_id.to_string(), endpoint);
}

/// What the agent `def_id` asked for, if it is on its own server.
pub fn get(def_id: &str) -> Option<Endpoint> {
    table().lock().unwrap().get(def_id).cloned()
}

/// The agent no longer asks for a server of its own, or its container is gone: the record and the token end.
pub fn forget(def_id: &str) {
    let had = table().lock().unwrap().remove(def_id).is_some();
    if had {
        super::token::revoke(def_id, ROUTE_ID);
    }
}

/// The variables that point Claude Code at the gateway's route for the agent's own server. No key is among them: the
/// address and the key stay in srv. The login variables are emptied so none of the person's is used.
pub fn env_for(token: &str, local_url: &str) -> Vec<(String, String)> {
    vec![
        ("ANTHROPIC_BASE_URL".to_string(), format!("{}{}{ROUTE_ID}", local_url.trim_end_matches('/'), super::PATH_PREFIX)),
        ("ANTHROPIC_AUTH_TOKEN".to_string(), token.to_string()),
        ("ANTHROPIC_API_KEY".to_string(), String::new()),
        ("CLAUDE_CODE_OAUTH_TOKEN".to_string(), String::new()),
    ]
}

/// Why srv will not make a call to `base_url` for an agent, or `None`. `own` are the addresses of srv itself (its local
/// address and the agents-network listener): a model server of the agent's own is never srv, which would make the call its
/// own request. A literal link-local address (cloud metadata) is refused too. A name is not resolved here.
pub fn address_problem(base_url: &str, own: &[String]) -> Option<&'static str> {
    let Ok(url) = url::Url::parse(base_url.trim()) else { return Some("its address is not a web address") };
    if !matches!(url.scheme(), "http" | "https") {
        return Some("its address must be http or https");
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Some("its address has a user name or password in it");
    }
    let Some(host) = url.host() else { return Some("its address names no host") };
    let ip = match &host {
        url::Host::Ipv4(ip) => Some(std::net::IpAddr::V4(*ip)),
        url::Host::Ipv6(ip) => Some(std::net::IpAddr::V6(*ip)),
        url::Host::Domain(_) => None,
    };
    if ip.is_some_and(is_link_local) {
        return Some("its address is a link-local address");
    }
    let (host, port) = (host.to_string().to_ascii_lowercase(), url.port_or_known_default());
    let is_srv = own.iter().filter_map(|u| url::Url::parse(u).ok()).any(|u| {
        u.host().is_some_and(|h| h.to_string().to_ascii_lowercase() == host) && u.port_or_known_default() == port
    });
    is_srv.then_some("its address is AgentMux's own")
}

fn is_link_local(ip: std::net::IpAddr) -> bool {
    match ip {
        std::net::IpAddr::V4(v4) => v4.is_link_local(),
        std::net::IpAddr::V6(v6) => (v6.segments()[0] & 0xffc0) == 0xfe80,
    }
}

/// The addresses of srv itself, for [`address_problem`].
pub fn srv_addresses() -> Vec<String> {
    let mut own: Vec<String> = std::env::var("AGENTMUX_LOCAL_URL").ok().into_iter().collect();
    own.extend(crate::backend::container::listener::url());
    // The same port on the other spelling of this machine's loopback.
    let more: Vec<String> = own
        .iter()
        .filter_map(|u| url::Url::parse(u).ok())
        .filter(|u| matches!(u.host_str(), Some("127.0.0.1" | "localhost" | "[::1]")))
        .flat_map(|u| ["127.0.0.1", "localhost", "[::1]"].map(|h| format!("{}://{h}:{}", u.scheme(), u.port_or_known_default().unwrap_or(0))))
        .collect();
    own.extend(more);
    own
}

/// The upstream address of a Messages call: the agent's address with the harness's own path, as the CLI joins them.
pub fn upstream_url(base_url: &str, tail: &str, query: Option<&str>) -> String {
    let base = base_url.trim().trim_end_matches('/');
    match query {
        Some(q) if !q.is_empty() => format!("{base}/{tail}?{q}"),
        _ => format!("{base}/{tail}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_container_is_given_the_gateway_and_a_token_and_no_address_or_key() {
        let env = env_for("amxg_t", "http://192.0.2.1:4000/");
        let get = |k: &str| env.iter().find(|(n, _)| n == k).map(|(_, v)| v.as_str());
        assert_eq!(get("ANTHROPIC_BASE_URL"), Some(format!("http://192.0.2.1:4000{}own", super::super::PATH_PREFIX).as_str()));
        assert_eq!(get("ANTHROPIC_AUTH_TOKEN"), Some("amxg_t"));
        assert_eq!((get("ANTHROPIC_API_KEY"), get("CLAUDE_CODE_OAUTH_TOKEN")), (Some(""), Some("")));
    }

    #[test]
    fn an_address_that_is_srv_a_link_local_one_or_not_a_web_address_is_refused() {
        let own = vec!["http://127.0.0.1:4000".to_string(), "http://192.0.2.1:4001".to_string()];
        assert_eq!(address_problem("http://198.51.100.20:11434", &own), None);
        assert_eq!(address_problem("https://models.example.com/anthropic", &own), None);
        assert_eq!(address_problem("http://localhost:11434", &own), None, "this machine's own other servers are the use");
        assert!(address_problem("http://127.0.0.1:4000/api", &own).is_some());
        assert!(address_problem("http://192.0.2.1:4001", &own).is_some());
        assert!(address_problem("http://169.254.169.254/latest", &own).is_some());
        assert!(address_problem("http://[fe80::1]:80", &own).is_some());
        assert!(address_problem("http://user:pw@host:1", &own).is_some());
        assert!(address_problem("ftp://host/", &own).is_some());
        assert!(address_problem("not a url", &own).is_some());
    }

    #[test]
    fn the_address_and_the_harnesss_path_are_joined_once() {
        assert_eq!(upstream_url("http://h:1/", "v1/messages", None), "http://h:1/v1/messages");
        assert_eq!(upstream_url(" http://h:1/api ", "v1/messages", Some("beta=true")), "http://h:1/api/v1/messages?beta=true");
    }

    #[test]
    fn what_was_asked_for_is_kept_per_agent_and_forgetting_it_ends_the_token() {
        let ep = Endpoint { base_url: "http://h:1".to_string(), auth_token: Some("vault:e1".to_string()), api_key: None };
        set("oe-def", ep.clone());
        assert_eq!(get("oe-def"), Some(ep));
        assert_eq!(get("oe-other"), None);
        let token = super::super::token::renew_for_account("oe-slug", "oe-def", ROUTE_ID, "", None);
        forget("oe-def");
        assert_eq!(get("oe-def"), None);
        assert_eq!(super::super::token::grant_for(&token), None);
    }
}
