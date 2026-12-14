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
use std::net::IpAddr;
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
/// as the agent's gateway tokens do, and is written again at every turn. A token is for one server: when the agent's server
/// changes, its token ends, so a turn still running against the old one can't have its next request, with the conversation
/// so far in it, sent to the new one. The message that follows is prepared with a token of its own.
pub fn set(def_id: &str, endpoint: Endpoint) {
    let moved = table().lock().unwrap().insert(def_id.to_string(), endpoint.clone()).is_some_and(|before| before != endpoint);
    if moved {
        super::token::revoke(def_id, ROUTE_ID);
    }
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
/// own request. A literal address is judged here ([`ip_problem`]); a name is judged when it is resolved
/// ([`domain_of`], and the resolver of the gateway's client, which never connects to a link-local address).
pub fn address_problem(base_url: &str, own: &[String]) -> Option<&'static str> {
    let Ok(url) = url::Url::parse(base_url.trim()) else { return Some("its address is not a web address") };
    if !matches!(url.scheme(), "http" | "https") {
        return Some("its address must be http or https");
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Some("its address has a user name or password in it");
    }
    let port = url.port_or_known_default();
    match url.host() {
        None => Some("its address names no host"),
        Some(url::Host::Ipv4(ip)) => ip_problem(IpAddr::V4(ip), port, own),
        Some(url::Host::Ipv6(ip)) => ip_problem(IpAddr::V6(ip), port, own),
        // `localhost` is this machine: srv's own port on it is srv. Any other name is judged once resolved.
        Some(url::Host::Domain(name)) => name.eq_ignore_ascii_case("localhost").then(|| ip_problem(IpAddr::from([127, 0, 0, 1]), port, own)).flatten(),
    }
}

/// The name and port in `base_url` when its host is a name (not a literal address): what has to be resolved and judged
/// ([`ip_problem`]) before a call.
pub fn domain_of(base_url: &str) -> Option<(String, u16)> {
    let url = url::Url::parse(base_url.trim()).ok()?;
    match url.host()? {
        url::Host::Domain(name) => Some((name.to_string(), url.port_or_known_default()?)),
        _ => None,
    }
}

/// Why a call to `ip` at `port` is refused: a link-local address (cloud metadata), the unspecified address, or srv itself.
/// An IPv4 address written as an IPv6 one (`::ffff:a.b.c.d`) is judged as the IPv4 address it is.
pub fn ip_problem(ip: IpAddr, port: Option<u16>, own: &[String]) -> Option<&'static str> {
    let ip = ip.to_canonical();
    if let Some(why) = connect_problem(ip) {
        return Some(why);
    }
    is_srv(ip, port, own).then_some("its address is AgentMux's own")
}

/// What no call is made to whatever the port: a link-local address, or the unspecified address (which reaches this machine).
pub fn connect_problem(ip: IpAddr) -> Option<&'static str> {
    let ip = ip.to_canonical();
    if is_link_local(ip) {
        return Some("its address is a link-local address");
    }
    ip.is_unspecified().then_some("its address is the unspecified address")
}

fn is_link_local(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => v4.is_link_local(),
        IpAddr::V6(v6) => (v6.segments()[0] & 0xffc0) == 0xfe80,
    }
}

/// An address on this machine or its own network, where srv's own port may be reached by another spelling of its address.
fn is_local_net(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => v4.is_loopback() || v4.is_private(),
        IpAddr::V6(v6) => v6.is_loopback() || (v6.segments()[0] & 0xfe00) == 0xfc00,
    }
}

/// Whether a call to `ip` at `port` is one to srv: the port is one srv serves on, and the address is srv's, another spelling
/// of this machine (srv listens on every loopback address and may on every address of the machine), or on its own network.
fn is_srv(ip: IpAddr, port: Option<u16>, own: &[String]) -> bool {
    own.iter().filter_map(|u| url::Url::parse(u).ok()).any(|u| (u.port_or_known_default() == port && is_local_net(ip)) || same_address(&u, ip, port))
}

fn same_address(own: &url::Url, ip: IpAddr, port: Option<u16>) -> bool {
    if own.port_or_known_default() != port {
        return false;
    }
    match own.host() {
        Some(url::Host::Ipv4(a)) => IpAddr::V4(a) == ip,
        Some(url::Host::Ipv6(a)) => IpAddr::V6(a).to_canonical() == ip,
        _ => false,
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
        // The same addresses written another way are the same addresses.
        for spelt in ["http://[::ffff:169.254.169.254]/", "http://[::ffff:a9fe:a9fe]/", "http://[::ffff:127.0.0.1]:4000/", "http://[::ffff:7f00:1]:4000/", "http://0.0.0.0:4000/", "http://[::]:4000/", "http://127.0.0.2:4000/", "http://localhost:4000/", "http://[::1]:4000/"] {
            assert!(address_problem(spelt, &own).is_some(), "{spelt}");
        }
        // srv's port on this machine's own network is srv's; another port there is a model server.
        // (Written in pieces: no private address sits in the source.)
        let lan = ["10", "1", "2", "3"].join(".");
        assert!(address_problem(&format!("http://{lan}:4000"), &own).is_some());
        assert_eq!(address_problem(&format!("http://{lan}:11434"), &own), None);
        assert!(address_problem("http://user:pw@host:1", &own).is_some());
        assert!(address_problem("ftp://host/", &own).is_some());
        assert!(address_problem("not a url", &own).is_some());
    }

    #[test]
    fn a_name_is_judged_when_it_is_resolved_and_an_address_when_it_is_read() {
        assert_eq!(domain_of("https://models.example.com:8443/x"), Some(("models.example.com".to_string(), 8443)));
        assert_eq!(domain_of("http://models.example.com"), Some(("models.example.com".to_string(), 80)));
        assert_eq!(domain_of("http://192.0.2.1:80"), None, "a literal address needs no resolving");
        let own = vec!["http://127.0.0.1:4000".to_string()];
        let mapped: IpAddr = "::ffff:127.0.0.1".parse().unwrap();
        assert!(ip_problem(mapped, Some(4000), &own).is_some(), "what a name may resolve to is judged as the address it is");
        assert!(ip_problem("::ffff:169.254.169.254".parse().unwrap(), Some(80), &own).is_some());
        assert_eq!(ip_problem("2001:db8::1".parse().unwrap(), Some(4000), &own), None);
        assert!(connect_problem("fe80::1".parse().unwrap()).is_some() && connect_problem("0.0.0.0".parse().unwrap()).is_some());
        assert_eq!(connect_problem("127.0.0.1".parse().unwrap()), None, "a local model server is the use");
    }

    #[test]
    fn the_address_and_the_harnesss_path_are_joined_once() {
        assert_eq!(upstream_url("http://h:1/", "v1/messages", None), "http://h:1/v1/messages");
        assert_eq!(upstream_url(" http://h:1/api ", "v1/messages", Some("beta=true")), "http://h:1/api/v1/messages?beta=true");
    }

    #[test]
    fn a_change_of_server_ends_the_token_of_a_turn_still_running_against_the_old_one() {
        let at = |url: &str| Endpoint { base_url: url.to_string(), auth_token: Some("vault:e1".to_string()), api_key: None };
        set("oe-move", at("http://a.example:1"));
        let running = super::super::token::renew_for_account("oe-move-slug", "oe-move", ROUTE_ID, "", None);
        set("oe-move", at("http://a.example:1"));
        assert!(super::super::token::grant_for(&running).is_some(), "the same server again: the token stays");
        set("oe-move", at("http://b.example:1"));
        assert_eq!(super::super::token::grant_for(&running), None, "another server: the running turn's token ends");
        assert_eq!(get("oe-move").map(|e| e.base_url).as_deref(), Some("http://b.example:1"));
        forget("oe-move");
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
