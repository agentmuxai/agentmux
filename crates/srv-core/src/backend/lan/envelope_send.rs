// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The sending half of the install envelope (`super::envelope`): every request this srv makes to a LAN peer's LAN routes
//! carries the envelope, so the peer knows which install it came from.
//!
//! The peer is addressed by the install id it advertises. A peer that advertises none (a build from before envelopes) is
//! sent none, and this srv's own install key is made when it is first needed, signed in or not.

use reqwest::RequestBuilder;

use super::discovery::LanInstance;
use super::gate::Surface;

/// `builder`, with the install envelope for a request to the peer at `base_url` (`http://host:port`, as
/// `discovery::peer_base_url` makes it). The builder's method, path, query and body are what is signed; a body that cannot be
/// read here (a stream) is signed as empty: use [`attach_streamed`] for one.
pub fn attach(builder: RequestBuilder, base_url: &str) -> RequestBuilder {
    let Some(request) = builder.try_clone().and_then(|b| b.build().ok()) else { return builder };
    let body = request.body().and_then(|b| b.as_bytes()).unwrap_or_default().to_vec();
    let path_and_query = match request.url().query() {
        Some(q) => format!("{}?{q}", request.url().path()),
        None => request.url().path().to_string(),
    };
    sign_for(builder, base_url, request.method().as_str(), &path_and_query, &body)
}

/// [`attach`] for a request whose body is streamed and so cannot be cloned: the caller says the path and the first part of the body (what a
/// receiver reads before it acts), which is what the envelope binds to. Anything after it is checked by the receiver's own hashes.
pub fn attach_streamed(builder: RequestBuilder, base_url: &str, method: &str, path_and_query: &str, head: &[u8]) -> RequestBuilder {
    sign_for(builder, base_url, method, path_and_query, head)
}

/// Whether a forward of a jekt goes to another machine on the LAN (`forward::ForwardPeer::kind`): a first try, or a held message's retry.
pub fn is_lan_forward_kind(kind: &str) -> bool {
    matches!(kind, "lan-peer" | "lan-peer-held" | "lan-person")
}

/// The forward of a jekt (`reactive::forward_inject_to_peer`): to another machine on the LAN it carries the envelope. `files_head` is the first part
/// of the body of a forward with files (the request in front of them), which the envelope binds to.
pub fn attach_forward(builder: RequestBuilder, to_lan_peer: bool, base_url: &str, files_head: Option<&[u8]>) -> RequestBuilder {
    match (to_lan_peer, files_head) {
        (false, _) => builder,
        (true, Some(head)) => attach_streamed(builder, base_url, "POST", "/agentmux/reactive/inject-files", head),
        (true, None) => attach(builder, base_url),
    }
}

fn sign_for(builder: RequestBuilder, base_url: &str, method: &str, path_and_query: &str, body: &[u8]) -> RequestBuilder {
    let Some(to) = peer_install_id(base_url) else { return builder };
    let Some(wan) = crate::backend::storage::wan_identity::global() else { return builder };
    let Ok(instance) = wan.instance_ensure(&crate::backend::reactive::registry::local_host_label()) else { return builder };
    sign_with(builder, &instance.private_key, &to, method, path_and_query, body)
}

fn sign_with(builder: RequestBuilder, seed: &[u8; 32], to: &str, method: &str, path_and_query: &str, body: &[u8]) -> RequestBuilder {
    let headers = super::envelope::sign(seed, method, path_and_query, body, to, agentmux_common::time::now_secs());
    headers.into_iter().fold(builder, |b, (name, value)| b.header(name, value))
}

/// The install id the peer at `base_url` advertises, if it advertises one.
pub fn peer_install_id(base_url: &str) -> Option<String> {
    install_id_among(&crate::backend::agent_admission::lan_discovery()?.get_all_instances(), base_url)
}

/// The install id of the peer at `base_url` among `peers`, if it advertises one (a build from before install ids does not).
pub fn install_id_among(peers: &[LanInstance], base_url: &str) -> Option<String> {
    announced_among(peers, base_url).filter(|id| !id.is_empty())
}

/// What the peer at `base_url` announces among `peers`: its install id, empty for a host from before install ids; `None` when no announcement
/// is found at that address.
pub fn announced_among(peers: &[LanInstance], base_url: &str) -> Option<String> {
    let at: Vec<&LanInstance> = peers.iter().filter(|p| super::discovery::peer_base_url(&p.address, p.port).trim_end_matches('/') == base_url.trim_end_matches('/')).collect();
    at.iter().find(|p| !p.install_id.is_empty()).or(at.first()).map(|p| p.install_id.clone())
}

/// The answer of this machine's own gate to "may a request of kind `surface` go to the install `install_id`" (empty for a host that announces none): `Err` carries the sentence the
/// person can read. srv sets it once at start (`lan_gate::install_outbound`); where nothing sets it (a test, a tool) every send is allowed.
pub type OutboundCheck = std::sync::Arc<dyn Fn(String, Surface) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<(), String>> + Send>> + Send + Sync>;

static OUTBOUND: std::sync::OnceLock<OutboundCheck> = std::sync::OnceLock::new();

pub fn set_outbound_check(check: OutboundCheck) {
    let _ = OUTBOUND.set(check);
}

/// Before a request of kind `surface` leaves for the LAN peer at `base_url`: this machine's own records decide (SPEC_LAN_PEOPLE_AND_PAIRING_CODE_GATE
/// section 5.3), the receiving machine checks again. A peer that announces no install id is a host from before install ids: the check treats it as the gate treats one that sends this machine no envelope.
pub async fn may_send(base_url: &str, surface: Surface) -> Result<(), String> {
    let Some(check) = OUTBOUND.get() else { return Ok(()) };
    let Some(lan) = crate::backend::agent_admission::lan_discovery() else { return Ok(()) };
    let Some(id) = announced_among(&lan.get_all_instances(), base_url) else { return Ok(()) };
    check(id, surface).await
}

/// The peers among `peers` this machine may send a request of kind `surface` to: a lookup asks only these.
pub async fn permitted(peers: &[LanInstance], surface: Surface) -> Vec<LanInstance> {
    let Some(check) = OUTBOUND.get() else { return peers.to_vec() };
    let answers = futures_util::future::join_all(peers.iter().map(|p| async move { check(p.install_id.clone(), surface).await.is_ok() })).await;
    peers.iter().zip(answers).filter(|(_, ok)| *ok).map(|(p, _)| p.clone()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_forward_with_files_signs_the_request_in_front_of_them_and_nothing_else() {
        use sha2::{Digest, Sha256};
        let head = [&5u32.to_be_bytes()[..], b"{\"a\"}"].concat();
        let built = attach_streamed_for_test(&head);
        let sent = built.headers().get(super::super::envelope::BODY_HEADER).unwrap().to_str().unwrap().to_string();
        assert_eq!(sent, hex::encode(Sha256::digest(&head)), "the first part of the body, not an empty one");
        assert_ne!(sent, hex::encode(Sha256::digest(b"")));
    }

    fn attach_streamed_for_test(head: &[u8]) -> reqwest::Request {
        let builder = reqwest::Client::new().post("https://192.0.2.1:29700/agentmux/reactive/inject-files");
        sign_with(builder, &[9u8; 32], "install-b", "POST", "/agentmux/reactive/inject-files", head).build().unwrap()
    }

    #[test]
    fn a_held_messages_retry_carries_the_envelope_like_the_first_try() {
        assert!(is_lan_forward_kind("lan-peer") && is_lan_forward_kind("lan-peer-held") && is_lan_forward_kind("lan-person"));
        for other in ["host", "channel", "sibling", "cloud", ""] {
            assert!(!is_lan_forward_kind(other), "{other}");
        }
    }
}
