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
use crate::backend::viewer::client::pinned_client;

pub const CHALLENGE_PATH: &str = "/agentmux/viewer/computer/challenge";
pub const PAIR_PATH: &str = "/agentmux/viewer/computer/pair";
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

/// Connect to `offered` as `my_name`, signing with this install's key `seed`, and keep the pairing.
pub async fn connect(peers: &'static Peers, offered: &Offered, seed: &[u8; 32], my_name: &str) -> Result<Peer, String> {
    let client = pinned_client(&offered.fingerprint, TIMEOUT)?;
    let mut peer = Peer {
        id: uuid::Uuid::new_v4().to_string(),
        hostname: offered.hostname.clone(),
        host: offered.address.clone(),
        port: offered.port,
        fingerprint: offered.fingerprint.to_ascii_lowercase(),
        device_id: String::new(),
        paired_ms: agentmux_common::time::now_ms(),
        computer: true,
        channel: offered.channel.clone(),
        install_id: offered.install_id.clone(),
    };
    let key = ComputerKey::generate()?;
    let post = |path: &'static str, body: Vec<u8>| {
        let mut req = client.post(peer.url(&peer.host, path)).header("Content-Type", "application/json");
        for (name, value) in envelope::sign(seed, "POST", path, &body, &offered.install_id, agentmux_common::time::now_secs()) {
            req = req.header(name, value);
        }
        req.body(body).send()
    };
    let unreachable = |e: reqwest::Error| format!("Can't reach {} at {}:{}: {e}", offered.hostname, offered.address, offered.port);
    let refused = |status: reqwest::StatusCode| format!("{} did not let this computer in ({status}).", offered.hostname);

    let resp = post(CHALLENGE_PATH, b"{}".to_vec()).await.map_err(unreachable)?;
    if !resp.status().is_success() {
        return Err(refused(resp.status()));
    }
    let challenge = resp.json::<Challenge>().await.map_err(|e| format!("{} answered oddly: {e}", offered.hostname))?.challenge;

    let proof = PairProof { challenge, fingerprint: peer.fingerprint.clone(), device_key: key.public(), device_name: my_name.to_string() };
    let body = serde_json::to_vec(&proof).map_err(|e| e.to_string())?;
    let resp = post(PAIR_PATH, body).await.map_err(unreachable)?;
    if !resp.status().is_success() {
        return Err(refused(resp.status()));
    }
    let token = resp.json::<Token>().await.map_err(|e| format!("{} answered oddly: {e}", offered.hostname))?;

    if !token.hostname.is_empty() {
        peer.hostname = token.hostname;
    }
    if !token.channel.is_empty() {
        peer.channel = token.channel;
    }
    peer.device_id = token.device_id;
    peers::keep(peers, peer, token.token, Some(key.pkcs8().to_string())).await
}
