// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Connecting to a computer of mine whose person ticked Watch for this one
//! (`docs/specs/SPEC_ONE_LAN_PAIRING_WITH_A_FEATURE_LIST_2026_12_26.md` section 5): no code and no link. The host
//! sends a signed offer over the LAN with its listener's port and certificate fingerprint; this computer connects to
//! that certificate only, and proves who it is with its install key.
//!
//! The pairing that results is an ordinary computer pairing (`tower::peers`), marked with the host's install id.

use std::time::Duration;

use serde::{Deserialize, Serialize};

use super::key::ComputerKey;
use crate::backend::lan::envelope;
use crate::backend::tower::peers::{self, Peer, Peers};
use crate::backend::viewer::client::{pinned_client_connecting, ADDRESS_TIMEOUT};

pub const CHALLENGE_PATH: &str = "/agentmux/viewer/computer/challenge";
pub const PAIR_PATH: &str = "/agentmux/viewer/computer/pair";
/// The `reason` of a host that does not tick the computer asking. Any other refusal may pass.
pub const NOT_TICKED: &str = "not_ticked";
const TIMEOUT: Duration = Duration::from_secs(15);

/// The body of the second request.
#[derive(Debug, Serialize, Deserialize)]
pub struct PairProof {
    pub challenge: String,
    /// The fingerprint of the certificate the sender is connected to.
    pub fingerprint: String,
    /// The public half of the key the sender signs its reads and sends with.
    pub device_key: String,
    pub device_name: String,
    /// The devices the sender paired here by link before, which its list takes over.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub also_held: Vec<HeldDevice>,
}

/// A device paired here by link, and the signature of its pairing's key that the sender holds it.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HeldDevice {
    pub device_id: String,
    pub signature: String,
}

/// The host that offered to be watched, as its offer and its address say.
#[derive(Debug, Clone)]
pub struct Offered {
    pub install_id: String,
    pub address: String,
    pub port: u16,
    pub fingerprint: String,
    pub hostname: String,
    pub channel: String,
}

#[derive(Deserialize)]
struct Challenge {
    challenge: String,
}

#[derive(Deserialize)]
struct Token {
    token: String,
    device_id: String,
    #[serde(default)]
    hostname: String,
    #[serde(default)]
    channel: String,
}

/// Why [`connect`] failed.
#[derive(Debug)]
pub struct ConnectError {
    /// The host said it does not tick this computer. Any other failure may pass.
    pub not_ticked: bool,
    pub why: String,
}

impl std::fmt::Display for ConnectError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.why)
    }
}

impl From<String> for ConnectError {
    fn from(why: String) -> Self {
        ConnectError { not_ticked: false, why }
    }
}

/// What a refusal by `host` comes to.
async fn refused(host: &str, resp: reqwest::Response) -> ConnectError {
    let status = resp.status();
    let not_ticked = status == reqwest::StatusCode::FORBIDDEN
        && resp.json::<serde_json::Value>().await.is_ok_and(|body| body["reason"] == NOT_TICKED);
    ConnectError { not_ticked, why: format!("{host} did not let this computer in ({status}).") }
}

/// A request to the host of `peer`, signed with this install's key `seed`.
fn signed(client: &reqwest::Client, peer: &Peer, seed: &[u8; 32], path: &str, body: Vec<u8>) -> reqwest::RequestBuilder {
    let mut req = client.post(peer.url(&peer.host, path)).header("Content-Type", "application/json");
    for (name, value) in envelope::sign(seed, "POST", path, &body, &peer.install_id, agentmux_common::time::now_secs()) {
        req = req.header(name, value);
    }
    req.body(body)
}

/// Whether the host `peer` was made with, by its list, now says this computer is not ticked. It asks the first half of
/// [`connect`], which changes nothing there. `false` when it lets this computer in, and when it can't be asked.
pub async fn says_not_ticked(peer: &Peer, seed: &[u8; 32]) -> bool {
    let Ok(client) = pinned_client_connecting(&peer.fingerprint, ADDRESS_TIMEOUT, TIMEOUT) else { return false };
    match signed(&client, peer, seed, CHALLENGE_PATH, b"{}".to_vec()).send().await {
        Ok(resp) if !resp.status().is_success() => refused(&peer.hostname, resp).await.not_ticked,
        _ => false,
    }
}

/// Connect to `offered` as `my_name`, signing with this install's key `seed`, and keep the pairing. A computer already
/// paired by its list keeps its entry, so what is open on it goes on with the new address and token. So does one paired
/// by link before: the list's pairing takes that entry over, and no second one is left to answer for the same computer.
pub async fn connect(peers: &'static Peers, offered: &Offered, seed: &[u8; 32], my_name: &str) -> Result<Peer, ConnectError> {
    let client = pinned_client_connecting(&offered.fingerprint, ADDRESS_TIMEOUT, TIMEOUT)?;
    let fingerprint = offered.fingerprint.to_ascii_lowercase();
    let kept = peers.computers();
    // A pairing by link pinned to this same certificate is one with this same computer.
    let by_link = |p: &Peer| p.install_id.is_empty() && p.fingerprint.eq_ignore_ascii_case(&fingerprint);
    let earlier = kept
        .iter()
        .find(|p| !p.install_id.is_empty() && p.install_id == offered.install_id)
        .or_else(|| kept.iter().find(|p| by_link(p)));
    let mut peer = Peer {
        id: earlier.map_or_else(|| uuid::Uuid::new_v4().to_string(), |p| p.id.clone()),
        hostname: offered.hostname.clone(),
        host: offered.address.clone(),
        port: offered.port,
        fingerprint: fingerprint.clone(),
        device_id: String::new(),
        paired_ms: agentmux_common::time::now_ms(),
        computer: true,
        channel: offered.channel.clone(),
        install_id: offered.install_id.clone(),
    };
    // The keys of the pairings by link with this same computer: it is shown they are held here, so that what it unticks
    // closes them too.
    let links: Vec<(String, String)> =
        kept.iter().filter(|p| by_link(p) && !p.device_id.is_empty()).map(|p| (p.device_id.clone(), p.signing_key_secret())).collect();
    // Keychain reads may wait on the OS: off the async workers.
    let link_keys: Vec<(String, String)> = tokio::task::spawn_blocking(move || {
        links.into_iter().filter_map(|(device, name)| Some((device, peers.tokens().get(&name).ok()?))).collect::<Vec<(String, String)>>()
    })
    .await
    .unwrap_or_default();
    let key = ComputerKey::generate()?;
    let post = |path: &'static str, body: Vec<u8>| signed(&client, &peer, seed, path, body).send();
    let unreachable =
        |e: reqwest::Error| ConnectError::from(format!("Can't reach {} at {}:{}: {e}", offered.hostname, offered.address, offered.port));

    let resp = post(CHALLENGE_PATH, b"{}".to_vec()).await.map_err(unreachable)?;
    if !resp.status().is_success() {
        return Err(refused(&offered.hostname, resp).await);
    }
    let challenge = resp.json::<Challenge>().await.map_err(|e| format!("{} answered oddly: {e}", offered.hostname))?.challenge;

    let also_held = link_keys
        .into_iter()
        .filter_map(|(device_id, pkcs8)| {
            let signature = ComputerKey::from_pkcs8(&pkcs8).ok()?.takeover_signature(&challenge, &peer.fingerprint, &device_id).ok()?;
            Some(HeldDevice { device_id, signature })
        })
        .collect();
    let proof =
        PairProof { challenge, fingerprint: peer.fingerprint.clone(), device_key: key.public(), device_name: my_name.to_string(), also_held };
    let body = serde_json::to_vec(&proof).map_err(|e| e.to_string())?;
    let resp = post(PAIR_PATH, body).await.map_err(unreachable)?;
    if !resp.status().is_success() {
        return Err(refused(&offered.hostname, resp).await);
    }
    let token = resp.json::<Token>().await.map_err(|e| format!("{} answered oddly: {e}", offered.hostname))?;

    if !token.hostname.is_empty() {
        peer.hostname = token.hostname;
    }
    if !token.channel.is_empty() {
        peer.channel = token.channel;
    }
    peer.device_id = token.device_id;
    let peer = peers::keep(peers, peer, token.token, Some(key.pkcs8().to_string())).await?;
    for old in kept.iter().filter(|old| old.id != peer.id && by_link(old)) {
        let id = old.id.clone();
        // The keychain deletes may wait on the OS: off the async workers.
        if let Ok(Err(e)) = tokio::task::spawn_blocking(move || peers.forget(&id)).await {
            tracing::warn!(error = %e, "viewer offer: could not forget the pairing by link this one replaces");
        }
    }
    Ok(peer)
}
