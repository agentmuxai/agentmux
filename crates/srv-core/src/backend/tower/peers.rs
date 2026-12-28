// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Other AgentMux computers on the LAN in Tower
//! (SPEC_TOWER_TASK_MANAGER_PANE_2026_10_08.md §8.3): this computer pairs as
//! a viewer device of the other one, the way a phone does, and reads its
//! processes from the viewer listener.
//!
//! - **Pairing:** the other computer's pairing link (`agentmux://pair?…`,
//!   its "Pair a mobile device" panel) carries its address, viewer port, certificate
//!   fingerprint and a one-time code. [`pair`] redeems the code for a viewer
//!   token over TLS pinned to that fingerprint (`viewer::client`).
//! - **What is kept:** the peer's address, port and fingerprint in
//!   `tower-peers.json` in the data directory; the token in the secret store
//!   (the OS keychain), never in the file.
//! - **Reading:** `GET /agentmux/viewer/procs` with the token. The other
//!   computer answers only if its user turned sharing on, and its user can
//!   revoke this device from their paired-device list.
//! - **A moved peer:** the fingerprint, not the address, is what is trusted,
//!   so when the stored address doesn't answer, the address LAN discovery
//!   now has for that hostname is tried, and kept if it answers.

use std::path::PathBuf;
use std::sync::Mutex;
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::backend::rpc_types::{TowerPeerInfo, TowerSnapshot};
use crate::backend::viewer::client::pinned_client;

/// `TowerSampleReq::connection` for a paired computer: `peer:<id>`.
pub const PEER_PREFIX: &str = "peer:";

pub const FILE: &str = "tower-peers.json";
const TIMEOUT: Duration = Duration::from_secs(8);

/// One paired computer, as kept on disk (no secret here).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Peer {
    pub id: String,
    pub hostname: String,
    pub host: String,
    pub port: u16,
    pub fingerprint: String,
    /// This computer's device id on the peer (what its user revokes).
    pub device_id: String,
    pub paired_ms: i64,
    /// Paired as a computer that watches the peer's agents (`backend::remote_panes`): it signs with a key of its
    /// own, kept in the secret store beside its token. The peer lets such a pairing read only its agents, so Tower
    /// doesn't list it.
    #[serde(default)]
    pub computer: bool,
    /// The channel of the instance it paired with, as that instance said at pairing (its reply's `channel`); empty for a
    /// pairing made before it was kept. What tells one instance of a host that runs several from the others.
    #[serde(default)]
    pub channel: String,
    /// The host's install id, for a pairing made by that computer's list, with no code
    /// (`backend::remote_panes::by_list`); empty for one made with a link.
    #[serde(default)]
    pub install_id: String,
}

impl Peer {
    fn info(&self) -> TowerPeerInfo {
        TowerPeerInfo {
            connection: format!("{PEER_PREFIX}{}", self.id),
            hostname: self.hostname.clone(),
            address: format!("{}:{}", self.host, self.port),
            paired_ms: self.paired_ms,
        }
    }

    pub fn secret_key(&self) -> String {
        format!("tower-peer:{}", self.id)
    }

    /// Where a computer pairing's signing key is kept in the secret store.
    pub fn signing_key_secret(&self) -> String {
        format!("tower-peer-key:{}", self.id)
    }

    pub(crate) fn url(&self, host: &str, path: &str) -> String {
        url_at(host, self.port, path)
    }
}

fn url_at(host: &str, port: u16, path: &str) -> String {
    // An IPv6 address needs brackets in a URL.
    let host = if host.contains(':') && !host.starts_with('[') { format!("[{host}]") } else { host.to_string() };
    format!("https://{host}:{port}{path}")
}

/// The viewer ports `host`'s AgentMux instances advertise now, from the LAN
/// discovery probe a phone sends (UDP 47891): the answering instance's, then
/// its siblings' (other channels on that host). Empty when nothing answers.
async fn probe_viewer_ports(host: &str) -> Vec<u16> {
    use crate::backend::lan::discovery::{UDP_DISCOVERY_PORT, UDP_PROBE_TYPE, UDP_PROTOCOL_VERSION};
    let Ok(ip) = host.parse::<std::net::IpAddr>() else { return Vec::new() };
    let bind = if ip.is_ipv6() { "[::]:0" } else { "0.0.0.0:0" };
    let Ok(sock) = tokio::net::UdpSocket::bind(bind).await else { return Vec::new() };
    let probe = serde_json::json!({ "type": UDP_PROBE_TYPE, "v": UDP_PROTOCOL_VERSION }).to_string();
    if sock.send_to(probe.as_bytes(), (ip, UDP_DISCOVERY_PORT)).await.is_err() {
        return Vec::new();
    }
    let mut buf = vec![0u8; 8192];
    match tokio::time::timeout(Duration::from_millis(1500), sock.recv_from(&mut buf)).await {
        Ok(Ok((n, _))) => viewer_ports_of(&buf[..n]),
        _ => Vec::new(),
    }
}

/// The viewer ports in a discovery reply: its own, then its siblings'.
fn viewer_ports_of(reply: &[u8]) -> Vec<u16> {
    let Ok(v) = serde_json::from_slice::<serde_json::Value>(reply) else { return Vec::new() };
    let port = |x: &serde_json::Value| x.get("viewer_port").and_then(|p| p.as_u64()).and_then(|p| u16::try_from(p).ok());
    let mut ports: Vec<u16> = port(&v).into_iter().collect();
    for s in v.get("siblings").and_then(|s| s.as_array()).into_iter().flatten() {
        if let Some(p) = port(s).filter(|p| !ports.contains(p)) {
            ports.push(p);
        }
    }
    ports
}

/// What a pairing link says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Link {
    pub host: String,
    pub port: u16,
    pub fingerprint: String,
    pub code: String,
    pub hostname: String,
}

/// Parse an `agentmux://pair?v=1&host=…&port=…&fp=…&code=…&hostname=…` link.
pub fn parse_link(link: &str) -> Result<Link, String> {
    let bad = |why: &str| format!("That isn't a pairing link ({why}). On the other computer, open the network panel, choose \u{201c}Pair a mobile device\u{201d}, then Copy link.");
    let url = url::Url::parse(link.trim()).map_err(|_| bad("not a link"))?;
    if url.scheme() != "agentmux" || url.host_str() != Some("pair") {
        return Err(bad("not an agentmux://pair link"));
    }
    let get = |k: &str| url.query_pairs().find(|(key, _)| key == k).map(|(_, v)| v.into_owned());
    if get("v").as_deref() != Some("1") {
        return Err(bad("an unknown version"));
    }
    let fingerprint = get("fp").filter(|f| f.len() == 64 && f.bytes().all(|b| b.is_ascii_hexdigit())).ok_or_else(|| bad("no fingerprint"))?;
    let host = get("host").filter(|h| h.parse::<std::net::IpAddr>().is_ok()).ok_or_else(|| bad("no address"))?;
    Ok(Link {
        host,
        port: get("port").and_then(|p| p.parse().ok()).filter(|&p| p > 0).ok_or_else(|| bad("no port"))?,
        fingerprint: fingerprint.to_ascii_lowercase(),
        code: get("code").filter(|c| !c.is_empty()).ok_or_else(|| bad("no code"))?,
        hostname: get("hostname").unwrap_or_default(),
    })
}

/// Where peers' tokens are kept: the secret store (the OS keychain) in the
/// app; in memory in tests, which must not touch the user's keychain.
pub trait Tokens: Send + Sync {
    fn put(&self, key: &str, token: &str) -> Result<(), String>;
    fn get(&self, key: &str) -> Result<String, String>;
    fn delete(&self, key: &str) -> Result<(), String>;
}

struct SecretStore;

impl Tokens for SecretStore {
    fn put(&self, key: &str, token: &str) -> Result<(), String> {
        crate::identity::secret_store::put(key, token)
    }
    fn get(&self, key: &str) -> Result<String, String> {
        crate::identity::secret_store::get(key).map(|t| t.as_str().to_string())
    }
    fn delete(&self, key: &str) -> Result<(), String> {
        crate::identity::secret_store::delete(key)
    }
}

/// The kept peers, from `dir` (the data directory).
pub struct Peers {
    dir: Option<PathBuf>,
    lock: Mutex<()>,
    tokens: Box<dyn Tokens>,
}

impl Peers {
    pub fn new(dir: Option<PathBuf>) -> Self {
        Self::with_tokens(dir, Box::new(SecretStore))
    }

    pub fn with_tokens(dir: Option<PathBuf>, tokens: Box<dyn Tokens>) -> Self {
        Self { dir, lock: Mutex::new(()), tokens }
    }

    pub fn global() -> &'static Peers {
        static GLOBAL: std::sync::OnceLock<Peers> = std::sync::OnceLock::new();
        GLOBAL.get_or_init(|| Peers::new(Some(crate::backend::base::get_mux_data_dir())))
    }

    fn path(&self) -> Option<PathBuf> {
        self.dir.as_ref().map(|d| d.join(FILE))
    }

    /// The kept peers: none when the file is missing (nothing was ever paired), an error when it is there and can't be read or
    /// understood. An unreadable file is not an empty one: a save on top of it would write only the one new peer and lose the rest.
    fn load_checked(&self) -> Result<Vec<Peer>, String> {
        let Some(path) = self.path() else { return Ok(Vec::new()) };
        match std::fs::read(&path) {
            Ok(bytes) => serde_json::from_slice(&bytes).map_err(|e| format!("{} can't be understood ({e})", path.display())),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
            Err(e) => Err(format!("{} can't be read ({e})", path.display())),
        }
    }

    /// [`Peers::load_checked`] for a display: an unreadable file lists nothing (and says why in the log); nothing is written.
    fn load(&self) -> Vec<Peer> {
        self.load_checked().unwrap_or_else(|why| {
            tracing::warn!(error = %why, "tower: the paired computers could not be read; none are listed, and none is changed");
            Vec::new()
        })
    }

    /// The error for a change refused because the file could not be read, in words for the person.
    fn unreadable(why: &str) -> String {
        format!("The list of paired computers could not be read, so it was not changed: {why}")
    }

    fn save(&self, peers: &[Peer]) -> Result<(), String> {
        let path = self.path().ok_or("no data directory")?;
        let tmp = path.with_extension("json.tmp");
        std::fs::write(&tmp, serde_json::to_vec_pretty(peers).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
        std::fs::rename(&tmp, &path).map_err(|e| e.to_string())
    }

    /// The computers Tower reads (paired as a viewer device, not to watch agents).
    pub fn list(&self) -> Vec<TowerPeerInfo> {
        let _g = self.lock.lock().unwrap();
        self.load().iter().filter(|p| !p.computer).map(Peer::info).collect()
    }

    /// The computers this one paired with to watch their agents.
    pub fn computers(&self) -> Vec<Peer> {
        let _g = self.lock.lock().unwrap();
        self.load().into_iter().filter(|p| p.computer).collect()
    }

    /// Where its secrets are kept.
    pub(crate) fn tokens(&self) -> &dyn Tokens {
        self.tokens.as_ref()
    }

    pub fn get(&self, id: &str) -> Option<Peer> {
        let _g = self.lock.lock().unwrap();
        self.load().into_iter().find(|p| p.id == id)
    }

    fn put(&self, peer: Peer) -> Result<(), String> {
        let _g = self.lock.lock().unwrap();
        let mut all = self.load_checked().map_err(|why| Self::unreadable(&why))?;
        all.retain(|p| p.id != peer.id);
        all.push(peer);
        self.save(&all)
    }

    /// Forget a peer here (its token too). The other computer still lists
    /// this device until its user revokes it.
    pub fn forget(&self, id: &str) -> Result<(), String> {
        let found = {
            let _g = self.lock.lock().unwrap();
            self.load_checked().map_err(|why| Self::unreadable(&why))?.into_iter().find(|p| p.id == id)
        };
        let Some(peer) = found else { return Ok(()) };
        // The token first, with no lock held: a keychain delete may wait on
        // the OS asking the user, and must not stall every listing meanwhile.
        // If it fails the entry stays, so Forget can be tried again rather
        // than leaving a token nothing points to.
        let removed = |key: String| {
            self.tokens.delete(&key).map_err(|e| format!("Couldn't remove the pairing with {} from the keychain: {e}", peer.hostname))
        };
        removed(peer.secret_key())?;
        if peer.computer {
            removed(peer.signing_key_secret())?;
        }
        let _g = self.lock.lock().unwrap();
        let mut all = self.load_checked().map_err(|why| Self::unreadable(&why))?;
        all.retain(|p| p.id != id);
        self.save(&all)
    }

    /// Record that a peer now answers at `host:port`, if it is still kept (it
    /// may have been forgotten while the request that found it was in
    /// flight: then nothing is written).
    pub(crate) fn moved_to(&self, id: &str, host: &str, port: u16) {
        let _g = self.lock.lock().unwrap();
        let Ok(mut all) = self.load_checked() else { return };
        let Some(peer) = all.iter_mut().find(|p| p.id == id) else { return };
        (peer.host, peer.port) = (host.to_string(), port);
        let _ = self.save(&all);
    }
}

#[derive(Deserialize)]
struct PairReply {
    token: String,
    device_id: String,
    #[serde(default)]
    hostname: String,
    #[serde(default)]
    channel: String,
}

/// Pair with the computer the link names, as `device_name` (this computer), for Tower.
pub async fn pair(peers: &'static Peers, link: &str, device_name: &str) -> Result<TowerPeerInfo, String> {
    pair_with(peers, link, device_name, None).await.map(|p| p.info())
}

/// Pair with the computer the link names, as `device_name`. With `key` (the private half, PKCS#8 base64, and the
/// public half, base64), as a computer that watches its agents and signs with that key (`backend::remote_panes`).
pub(crate) async fn pair_with(peers: &'static Peers, link: &str, device_name: &str, key: Option<(String, String)>) -> Result<Peer, String> {
    let link = parse_link(link)?;
    let client = pinned_client(&link.fingerprint, TIMEOUT)?;
    let probe = Peer {
        id: uuid::Uuid::new_v4().to_string(),
        hostname: link.hostname.clone(),
        host: link.host.clone(),
        port: link.port,
        fingerprint: link.fingerprint.clone(),
        device_id: String::new(),
        paired_ms: agentmux_common::time::now_ms(),
        computer: key.is_some(),
        channel: String::new(),
        install_id: String::new(),
    };
    let mut body = serde_json::json!({ "code": link.code, "device_name": device_name });
    if let Some((_, public)) = &key {
        (body["device_kind"], body["device_key"]) = (serde_json::json!("computer"), serde_json::json!(public));
    }
    let resp = client
        .post(probe.url(&link.host, "/agentmux/viewer/pair"))
        .json(&body)
        .send()
        .await
        .map_err(|e| unreachable(&probe, &e))?;
    let status = resp.status();
    if status == reqwest::StatusCode::UNAUTHORIZED {
        return Err("The code was refused: it works once, for two minutes. Show a new one on the other computer.".into());
    }
    if status == reqwest::StatusCode::TOO_MANY_REQUESTS {
        return Err("Too many wrong codes: wait a minute and try again.".into());
    }
    if !status.is_success() {
        let reason = resp.json::<serde_json::Value>().await.ok().and_then(|j| j["reason"].as_str().map(str::to_string));
        if reason.as_deref() == Some("computers_off") {
            return Err(format!(
                "{} doesn't let a computer paired by link watch its agents now. Its person can change that there in Settings \u{203a} Paired devices: \u{201c}Allow computers paired by link to watch agents here\u{201d} on, \u{201c}Block every computer\u{201d} off.",
                if link.hostname.is_empty() { "The other computer" } else { &link.hostname }
            ));
        }
        return Err(format!("The other computer refused to pair ({status})."));
    }
    let reply: PairReply = resp.json().await.map_err(|e| format!("The other computer answered oddly: {e}"))?;
    let peer = Peer {
        hostname: if reply.hostname.is_empty() { link.hostname } else { reply.hostname },
        device_id: reply.device_id,
        channel: reply.channel,
        ..probe
    };
    keep(peers, peer, reply.token, key.map(|(private, _)| private)).await
}

/// Keep a new pairing: its token and, for a computer, its signing key in the secret store, then the record. When any of
/// them can't be written, nothing is left behind for a new entry, and an entry that was already listed under this id
/// keeps the secrets it held.
pub(crate) async fn keep(peers: &'static Peers, peer: Peer, token: String, private_key: Option<String>) -> Result<Peer, String> {
    // The keychain writes may wait on the OS asking the user's consent, which
    // can't be cancelled: never on an async worker.
    let kept = peer.clone();
    tokio::task::spawn_blocking(move || {
        // The key before the token: an entry that is connected anew is read token first, so whoever sees the new
        // token finds the new key.
        let mut secrets = Vec::new();
        if let Some(private) = private_key {
            secrets.push((peer.signing_key_secret(), private));
        }
        secrets.push((peer.secret_key(), token));
        // A connect over a listed entry writes under the same names: what they hold now, to put back should it fail.
        let listed = peers.get(&peer.id).is_some();
        let before: Vec<Option<String>> = secrets.iter().map(|(name, _)| peers.tokens.get(name).ok()).collect();
        let mut written = 0;
        let mut result = Ok(());
        for (name, value) in &secrets {
            result = peers.tokens.put(name, value);
            if result.is_err() {
                break;
            }
            written += 1;
        }
        if result.is_ok() {
            result = peers.put(peer.clone());
        }
        if result.is_err() {
            for (at, ((name, _), before)) in secrets.iter().zip(before).enumerate() {
                let undone = match before {
                    Some(value) => peers.tokens.put(name, &value),
                    None if !listed && at < written => peers.tokens.delete(name),
                    None => Ok(()),
                };
                if let Err(e) = undone {
                    tracing::warn!(error = %e, "tower: could not undo a secret after a failed pairing");
                }
            }
        }
        result
    })
    .await
    .map_err(|e| e.to_string())??;
    Ok(kept)
}

fn unreachable(peer: &Peer, e: &reqwest::Error) -> String {
    let why = if e.is_timeout() {
        "it didn't answer".to_string()
    } else if format!("{e:?}").contains("fingerprint") {
        "its certificate isn't the one it was paired with".to_string()
    } else {
        "the connection failed".to_string()
    };
    format!("Can't reach {} at {}:{} ({why}).", if peer.hostname.is_empty() { "the other computer" } else { &peer.hostname }, peer.host, peer.port)
}

/// A paired computer's snapshot. `moved`: the addresses LAN discovery has for
/// its hostname, tried in turn when the kept one doesn't answer.
pub async fn sample(peers: &'static Peers, id: &str, filter: &str, moved: Vec<String>) -> Result<TowerSnapshot, String> {
    let mut peer = peers.get(id).filter(|p| !p.computer).ok_or("That computer is no longer paired.")?;
    // A keychain read (bounded, but blocking): off the async workers.
    let key = peer.secret_key();
    let token = tokio::task::spawn_blocking(move || peers.tokens.get(&key))
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| format!("Couldn't read the pairing with {}: {e}", peer.hostname))?;
    let client = pinned_client(&peer.fingerprint, TIMEOUT)?;
    let mut hosts = vec![peer.host.clone()];
    hosts.extend(moved.into_iter().filter(|h| *h != peer.host));
    // The kept port at each address first; only if none answers, the ports the
    // addresses advertise now (a restarted peer may have another). The pinned
    // fingerprint decides which of them is really this peer.
    let mut candidates: Vec<(String, u16)> = hosts.iter().map(|h| (h.clone(), peer.port)).collect();
    let mut probed = false;
    let mut next = 0;
    let mut last_err = String::new();
    loop {
        if next == candidates.len() {
            if probed {
                break;
            }
            probed = true;
            for h in &hosts {
                for p in probe_viewer_ports(h).await {
                    if !candidates.contains(&(h.clone(), p)) {
                        candidates.push((h.clone(), p));
                    }
                }
            }
            if next == candidates.len() {
                break;
            }
        }
        let (host, port) = candidates[next].clone();
        next += 1;
        let resp = match client
            .get(url_at(&host, port, "/agentmux/viewer/procs"))
            .query(&[("filter", filter)])
            .bearer_auth(&token)
            .send()
            .await
        {
            Ok(r) => r,
            Err(e) => {
                last_err = unreachable(&Peer { host: host.clone(), port, ..peer.clone() }, &e);
                continue;
            }
        };
        match resp.status() {
            s if s.is_success() => {
                if host != peer.host || port != peer.port {
                    (peer.host, peer.port) = (host.clone(), port);
                    let id = peer.id.clone();
                    let _ = tokio::task::spawn_blocking(move || peers.moved_to(&id, &host, port)).await;
                }
                let mut snap: TowerSnapshot = resp.json().await.map_err(|e| format!("{} answered oddly: {e}", peer.hostname))?;
                snap.remote = true;
                return Ok(snap);
            }
            reqwest::StatusCode::UNAUTHORIZED => {
                return Err(format!("{} no longer accepts this computer (it was unpaired there). Forget it and pair again.", peer.hostname))
            }
            reqwest::StatusCode::FORBIDDEN => {
                return Err(format!("{} doesn't share its processes. Turn on \u{201c}Share this computer's processes with paired devices\u{201d} in its Tower.", peer.hostname))
            }
            s => return Err(format!("{} refused ({s}).", peer.hostname)),
        }
    }
    Err(last_err)
}

#[cfg(any(test, feature = "test-support"))]
pub mod test_support {
    use super::*;

    pub const FP: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

    /// Tokens in memory: tests never touch the user's keychain.
    #[derive(Default)]
    pub struct MemTokens(pub std::sync::Mutex<std::collections::HashMap<String, String>>);

    impl Tokens for std::sync::Arc<MemTokens> {
        fn put(&self, key: &str, token: &str) -> Result<(), String> {
            self.0.lock().unwrap().insert(key.into(), token.into());
            Ok(())
        }
        fn get(&self, key: &str) -> Result<String, String> {
            self.0.lock().unwrap().get(key).cloned().ok_or_else(|| "no token".into())
        }
        fn delete(&self, key: &str) -> Result<(), String> {
            self.0.lock().unwrap().remove(key);
            Ok(())
        }
    }

    /// Keeps `peer` as pairing would, without its secrets.
    pub fn keep(peers: &Peers, peer: Peer) {
        peers.put(peer).unwrap();
    }

    /// Peers for one test, kept for the test binary's life (`pair` and
    /// `sample` take `'static`, as the app's `Peers::global()` is).
    pub fn peers_in(dir: &std::path::Path) -> (&'static Peers, std::sync::Arc<MemTokens>) {
        let tokens = std::sync::Arc::new(MemTokens::default());
        (Box::leak(Box::new(Peers::with_tokens(Some(dir.to_path_buf()), Box::new(tokens.clone())))), tokens)
    }
}

#[cfg(test)]
mod tests {
    use super::test_support::*;
    use super::*;

    #[test]
    fn a_pairing_link_is_read_and_anything_else_refused() {
        let link = format!("agentmux://pair?v=1&host=198.51.100.20&port=47900&fp={FP}&code=ABCDEFGHJK&hostname=studio&channel=stable");
        assert_eq!(
            parse_link(&link).unwrap(),
            Link { host: "198.51.100.20".into(), port: 47900, fingerprint: FP.into(), code: "ABCDEFGHJK".into(), hostname: "studio".into() }
        );
        assert!(parse_link("https://example.com/pair?v=1").is_err());
        assert!(parse_link(&link.replace("v=1", "v=9")).is_err(), "unknown version");
        assert!(parse_link(&link.replace(FP, "abc")).is_err(), "short fingerprint");
        assert!(parse_link(&link.replace("198.51.100.20", "evil.example")).is_err(), "an address, not a name");
        assert!(parse_link(&link.replace("&code=ABCDEFGHJK", "")).is_err());
    }

    #[test]
    fn a_discovery_reply_gives_its_viewer_port_then_its_siblings() {
        let reply = br#"{"type":"agentmux_discover_response","v":1,"viewer_port":29702,
            "siblings":[{"channel":"dev","viewer_port":29703},{"channel":"x"},{"viewer_port":29702}]}"#;
        assert_eq!(viewer_ports_of(reply), vec![29702, 29703]);
        assert!(viewer_ports_of(b"not json").is_empty());
        assert!(viewer_ports_of(br#"{"type":"agentmux_discover_response"}"#).is_empty(), "no viewer listener up");
    }

    #[test]
    fn peers_are_kept_without_their_token_and_forgotten() {
        let dir = tempfile::tempdir().unwrap();
        let (peers, _) = peers_in(dir.path());
        let peer = Peer {
            id: "p1".into(),
            hostname: "studio".into(),
            host: "2001:db8::1".into(),
            port: 47900,
            fingerprint: FP.into(),
            device_id: "d1".into(),
            paired_ms: 5,
            computer: false,
            channel: String::new(),
            install_id: String::new(),
        };
        peers.put(peer.clone()).unwrap();
        // A pairing to watch a peer's agents is kept beside it, and is not Tower's.
        peers.put(Peer { id: "c1".into(), computer: true, ..peer.clone() }).unwrap();
        assert_eq!(peers.computers().iter().map(|p| p.id.as_str()).collect::<Vec<_>>(), ["c1"]);
        let list = peers.list();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].connection, "peer:p1");
        assert_eq!(peer.url("2001:db8::1", "/x"), "https://[2001:db8::1]:47900/x");
        let on_disk = std::fs::read_to_string(dir.path().join(FILE)).unwrap();
        assert!(!on_disk.contains("amxv_"), "no token on disk");
        peers.forget("p1").unwrap();
        assert!(peers.list().is_empty());
        // A request that found it at a new address after it was forgotten
        // doesn't bring it back.
        peers.moved_to("p1", "198.51.100.30", 47901);
        assert!(peers.list().is_empty());
    }

    #[test]
    fn a_file_that_cannot_be_read_is_never_saved_over_but_a_missing_one_is_empty() {
        let dir = tempfile::tempdir().unwrap();
        let (peers, _) = peers_in(dir.path());
        let peer = |id: &str| Peer {
            id: id.into(),
            hostname: "studio".into(),
            host: "2001:db8::1".into(),
            port: 47900,
            fingerprint: FP.into(),
            device_id: "d1".into(),
            paired_ms: 5,
            computer: false,
            channel: String::new(),
            install_id: String::new(),
        };
        // Missing means nothing paired yet, and the first pairing is saved.
        assert!(peers.list().is_empty());
        peers.put(peer("p1")).unwrap();
        // The file is damaged: every change is refused, the bytes stay, and the list shows none rather than guessing.
        let path = dir.path().join(FILE);
        std::fs::write(&path, b"[ {\"id\": \"p1\", not json").unwrap();
        let before = std::fs::read(&path).unwrap();
        assert!(peers.put(peer("p2")).unwrap_err().contains("could not be read"));
        assert!(peers.forget("p1").unwrap_err().contains("could not be read"));
        peers.moved_to("p1", "198.51.100.30", 47901);
        assert_eq!(std::fs::read(&path).unwrap(), before, "the original bytes survive every call");
        assert!(peers.list().is_empty() && peers.get("p1").is_none());
        // A file that cannot be opened as a file (a folder in its place) is not an empty list either.
        std::fs::remove_file(&path).unwrap();
        std::fs::create_dir(&path).unwrap();
        assert!(peers.put(peer("p3")).is_err());
        assert!(path.is_dir(), "nothing was written over it");
    }

    /// The secret store, refusing to write the one name set.
    struct Refusing(std::sync::Arc<MemTokens>, std::sync::Arc<Mutex<Option<String>>>);

    impl Tokens for Refusing {
        fn put(&self, key: &str, token: &str) -> Result<(), String> {
            if self.1.lock().unwrap().as_deref() == Some(key) {
                return Err("refused".into());
            }
            self.0.put(key, token)
        }
        fn get(&self, key: &str) -> Result<String, String> {
            self.0.get(key)
        }
        fn delete(&self, key: &str) -> Result<(), String> {
            self.0.delete(key)
        }
    }

    /// A connect over a listed entry keeps its id, so its secrets' names: a write that fails, of a secret or of the list,
    /// leaves what the entry held. A new entry whose write fails leaves nothing.
    #[tokio::test]
    async fn a_failed_write_over_a_listed_pairing_leaves_its_key_and_token() {
        for fails in ["the token", "the list"] {
            let dir = tempfile::tempdir().unwrap();
            let tokens = std::sync::Arc::new(MemTokens::default());
            let refused = std::sync::Arc::new(Mutex::new(None));
            let store = Box::new(Refusing(tokens.clone(), refused.clone()));
            let peers: &'static Peers = Box::leak(Box::new(Peers::with_tokens(Some(dir.path().to_path_buf()), store)));
            let peer = Peer {
                id: "c1".into(),
                hostname: "studio".into(),
                host: "198.51.100.20".into(),
                port: 47900,
                fingerprint: FP.into(),
                device_id: "d1".into(),
                paired_ms: 5,
                computer: true,
                channel: String::new(),
                install_id: "i1".into(),
            };
            super::keep(peers, peer.clone(), "old token".into(), Some("old key".into())).await.unwrap();
            let held = tokens.0.lock().unwrap().clone();

            match fails {
                "the token" => *refused.lock().unwrap() = Some(peer.secret_key()),
                _ => std::fs::write(dir.path().join(FILE), b"not json").unwrap(),
            }
            let again = super::keep(peers, peer.clone(), "new token".into(), Some("new key".into())).await;
            assert!(again.is_err(), "{fails}");
            assert_eq!(*tokens.0.lock().unwrap(), held, "{fails}");

            let new = Peer { id: "c2".into(), ..peer.clone() };
            if fails == "the token" {
                *refused.lock().unwrap() = Some(new.secret_key());
            }
            assert!(super::keep(peers, new, "token".into(), Some("key".into())).await.is_err(), "{fails}");
            assert_eq!(*tokens.0.lock().unwrap(), held, "{fails}: nothing of the new one is left");
        }
    }

    /// Nothing listening: an error that says so, and nothing kept.
    #[tokio::test]
    async fn pairing_with_nothing_listening_fails_closed() {
        let dir = tempfile::tempdir().unwrap();
        let (peers, _) = peers_in(dir.path());
        // Nothing listens on this port; the error is about reaching it.
        let link = format!("agentmux://pair?v=1&host=127.0.0.1&port=9&fp={FP}&code=ABCDEFGHJK&hostname=studio");
        let err = pair(peers, &link, "me").await.unwrap_err();
        assert!(err.contains("Can't reach studio"), "{err}");
        assert!(peers.list().is_empty(), "nothing kept");
    }
}
