// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The sending half of the install envelope (`super::envelope`): every request this srv makes to a LAN peer's LAN routes
//! carries the envelope, so the peer knows which install it came from.
//!
//! The peer is addressed by the install id it advertises. A peer that advertises none (a build from before envelopes) is
//! sent none, and this srv's own install key is made when it is first needed, signed in or not.

use reqwest::RequestBuilder;

/// `builder`, with the install envelope for a request to the peer at `base_url` (`http://host:port`, as
/// `discovery::peer_base_url` makes it). The builder's method, path, query and body are what is signed; a body that cannot be
/// read here (a stream) is signed as empty, which the receiving routes for streamed bodies do not compare.
pub fn attach(builder: RequestBuilder, base_url: &str) -> RequestBuilder {
    let Some(request) = builder.try_clone().and_then(|b| b.build().ok()) else { return builder };
    let body = request.body().and_then(|b| b.as_bytes()).unwrap_or_default().to_vec();
    let path_and_query = match request.url().query() {
        Some(q) => format!("{}?{q}", request.url().path()),
        None => request.url().path().to_string(),
    };
    sign_for(builder, base_url, request.method().as_str(), &path_and_query, &body)
}

/// [`attach`] for a request whose body is streamed and so cannot be cloned: the caller says the path.
pub fn attach_streamed(builder: RequestBuilder, base_url: &str, method: &str, path_and_query: &str) -> RequestBuilder {
    sign_for(builder, base_url, method, path_and_query, b"")
}

/// The forward of a jekt (`reactive::forward_inject_to_peer`): to another machine on the LAN it carries the envelope, with its files after it or not.
pub fn attach_forward(builder: RequestBuilder, to_lan_peer: bool, base_url: &str, with_files: bool) -> RequestBuilder {
    match (to_lan_peer, with_files) {
        (false, _) => builder,
        (true, true) => attach_streamed(builder, base_url, "POST", "/agentmux/reactive/inject-files"),
        (true, false) => attach(builder, base_url),
    }
}

fn sign_for(builder: RequestBuilder, base_url: &str, method: &str, path_and_query: &str, body: &[u8]) -> RequestBuilder {
    let Some(to) = peer_install_id(base_url) else { return builder };
    let Some(wan) = crate::backend::storage::wan_identity::global() else { return builder };
    let Ok(instance) = wan.instance_ensure(&crate::backend::reactive::registry::local_host_label()) else { return builder };
    let headers = super::envelope::sign(&instance.private_key, method, path_and_query, body, &to, agentmux_common::time::now_secs());
    headers.into_iter().fold(builder, |b, (name, value)| b.header(name, value))
}

/// The install id the peer at `base_url` advertises, if it advertises one.
fn peer_install_id(base_url: &str) -> Option<String> {
    let lan = crate::backend::agent_admission::lan_discovery()?;
    lan.get_all_instances()
        .into_iter()
        .find(|p| !p.install_id.is_empty() && super::discovery::peer_base_url(&p.address, p.port).trim_end_matches('/') == base_url.trim_end_matches('/'))
        .map(|p| p.install_id)
}
