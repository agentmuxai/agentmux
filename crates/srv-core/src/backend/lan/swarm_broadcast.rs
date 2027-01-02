// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A Swarm broadcast to agents on a LAN peer
//! (`docs/specs/SPEC_SWARM_REFINEMENTS_2026_10_17.md` §4.2).
//!
//! On this machine a broadcast is the user's own turn. On another machine it
//! can't be: the LAN key that delivers it is readable by anything on the
//! network and names an instance, not a person
//! (`SPEC_SWARM_REMOTE_AGENTS_PLATFORM_TAG_AND_SELECTION_2026_10_03.md` §6). So
//! it goes as a jekt from this instance, signed with this instance's own LAN key
//! under a reserved sender name ([`instance_sender_id`]). The receiving instance
//! checks it as it checks any agent's LAN jekt
//! (`SPEC_JEKT_LAN_TIER_SIGNING_2026_08_15.md`): it asks the LAN peers for the
//! sender's public key, which this instance's `/agentmux/reactive/agent?id=`
//! answers, pins it once a trusted install vouches for it, and marks the message `TRUST=lan-verified`.
//! It claims no user authority: normal tier, from this instance, in its own
//! words.

use crate::backend::reactive::types::InjectionRequest;
use crate::backend::swarm_remote::{PeerRoute, RemoteHost};

/// The prefix of a Swarm selection key for an agent on another machine
/// (the frontend's `remoteAgentKey`).
pub const REMOTE_KEY_PREFIX: &str = "remote:";

/// How long a peer gets to take the message. Its own delivery can wait its turn, and the Swarm waits 90 s for the whole
/// broadcast.
const SEND_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(30);

/// A target's answer that starts with this is "kept, not sent yet", not a failure.
pub const HELD_PREFIX: &str = "held: ";

/// This instance's sender name on the LAN: `swarm-<host>-<hash>`, a valid agent
/// id (letters, digits, `-`, at most 39 characters). The hash of the hostname and
/// channel keeps two instances apart, including two machines with one name, and
/// stays the same across restarts, so a peer's first-use pin of its key holds.
pub fn instance_sender_id(hostname: &str, channel: &str) -> String {
    let host: String = hostname
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-')
        .take(24)
        .collect::<String>()
        .to_lowercase();
    let host = if host.is_empty() { "host".to_string() } else { host };
    let hash = crate::backend::swarm_remote::fnv1a32(&format!("{hostname}\n{channel}"));
    format!("swarm-{host}-{hash:08x}")
}

/// Whether `name` reads as an instance's sender name (`swarm-<host>-<8 hex digits>`), however its parts are separated and in any case.
pub fn is_sender_id(name: &str) -> bool {
    let name = name.to_lowercase();
    let parts: Vec<&str> = name.split(|c: char| !c.is_alphanumeric()).filter(|part| !part.is_empty()).collect();
    parts.len() >= 3 && parts[0] == "swarm" && parts.last().is_some_and(|hash| hash.len() == 8 && hash.bytes().all(|b| b.is_ascii_hexdigit()))
}

/// This instance's own sender name.
pub fn this_sender_id(hostname: &str) -> String {
    instance_sender_id(hostname, &crate::backend::reactive::registry::local_channel_id())
}

/// `/agentmux/reactive/agent?id=`'s answer when `id` is this instance's own
/// sender: its name and public key, so a peer can verify a Swarm broadcast from
/// here. `None` for any other id, and before the first LAN broadcast minted the
/// key, when there is nothing to verify.
pub fn sender_lookup(store: &crate::backend::storage::store::Store, hostname: &str, id: &str) -> Option<serde_json::Value> {
    let sender = this_sender_id(hostname);
    if !id.eq_ignore_ascii_case(&sender) {
        return None;
    }
    let pubkey = store.agent_lan_public_key_load(&sender).ok()??;
    Some(serde_json::json!({ "agent_id": sender, "lan_public_key": pubkey }))
}

/// `remote:<host id>/<channel>/<name>` as `(section key, agent name)`, the
/// section key being `<host id>/<channel>`. `None` for any other key.
pub fn parse_remote_key(key: &str) -> Option<(&str, &str)> {
    let (section, name) = key.strip_prefix(REMOTE_KEY_PREFIX)?.rsplit_once('/')?;
    (!section.is_empty() && !name.is_empty()).then_some((section, name))
}

/// The route to the LAN instance a section key names, from the hosts the Swarm
/// lists. `None` when it isn't a LAN instance, isn't listed, or has gone stale.
pub fn route_for(hosts: &[RemoteHost], section_key: &str) -> Option<PeerRoute> {
    hosts
        .iter()
        .filter(|h| h.tier == "lan")
        .flat_map(|h| h.channels.iter().map(move |c| (h, c)))
        .find(|(h, c)| !c.stale && format!("{}/{}", h.host_id, c.channel) == section_key)
        .and_then(|(_, c)| c.route.clone())
}

/// What the receiving agent reads: where it came from and that it went to every
/// agent selected, then the message.
pub fn broadcast_text(hostname: &str, recipients: usize, message: &str) -> String {
    let to = if recipients == 1 { "1 agent".to_string() } else { format!("{recipients} agents") };
    format!("Fleet broadcast from {hostname}, sent by its operator to {to}:\n\n{message}")
}

/// The signed request for one agent. `None` when the private key is unusable.
pub fn signed_request(sender_id: &str, private_key_b64: &str, target: &str, text: &str, msg_id: &str, ts_secs: i64) -> Option<InjectionRequest> {
    let key = agentmux_common::jekt_sign::decode_key(private_key_b64)?;
    let sig = agentmux_common::jekt_sign::sign_lan_jekt(&key, msg_id, sender_id, target, ts_secs, text)?;
    Some(InjectionRequest {
        target_agent: target.to_string(),
        message: text.to_string(),
        source_agent: Some(sender_id.to_string()),
        request_id: Some(msg_id.to_string()),
        ts_secs: Some(ts_secs),
        lan_sig: Some(sig),
        ..Default::default()
    })
}

/// Sends one signed request to the peer and says whether it delivered, with the
/// peer's reason when it didn't.
pub async fn send(http: &reqwest::Client, route: &PeerRoute, req: &InjectionRequest) -> Result<(), String> {
    super::envelope_send::may_send(&route.url, super::gate::Surface::Broadcast).await?;
    let request = http
        .post(format!("{}/agentmux/reactive/inject", route.url))
        .header(agentmux_common::AUTH_KEY_HEADER, &route.auth_key)
        .timeout(SEND_TIMEOUT)
        .json(req);
    let resp = super::envelope_send::attach(request, &route.url)
        .send()
        .await
        .map_err(|e| unanswered(&e))?;
    let status = resp.status();
    let body: serde_json::Value = resp.json().await.unwrap_or_default();
    if status.is_success() && body.get("success").and_then(|v| v.as_bool()) == Some(true) {
        return Ok(());
    }
    if body.get("held").and_then(|v| v.as_bool()) == Some(true) {
        return Err(held_words(body.get("held_reason").and_then(|v| v.as_str())));
    }
    Err(refusal_words(status.as_u16(), body.get("error").and_then(|v| v.as_str())))
}

/// What a send with no answer says: a peer that was too slow may still deliver it.
fn unanswered(e: &reqwest::Error) -> String {
    if e.is_timeout() && !e.is_connect() {
        format!("no answer from that machine within {} s: it may have arrived, so check before sending it again", SEND_TIMEOUT.as_secs())
    } else {
        format!("couldn't reach that machine: {e}")
    }
}

/// What the operator reads when the peer kept the message for its agent. The peer's own words say how an agent would
/// wake it, which the Swarm has no way to do.
fn held_words(reason: Option<&str>) -> String {
    let why = match reason {
        Some("idle") => "its session has been idle",
        Some("quota") => "quota mode is on there",
        Some("usage_limit") => "its account is out of quota",
        Some("needs_login") => "it needs to sign in again",
        _ => "it can't take it yet",
    };
    format!("{HELD_PREFIX}that machine is keeping it and delivers it when the agent can take it ({why}). Don't send it again.")
}

/// What a peer's refusal of a send says: its own reason when it gave one. A machine too old to have the route says
/// nothing (a bare 404 or 405): then which version to update it to.
fn refusal_words(status: u16, reason: Option<&str>) -> String {
    match reason {
        Some(reason) => reason.to_string(),
        None if matches!(status, 404 | 405) => {
            format!("that machine's AgentMux is too old to take this: update it to AgentMux {} or newer", crate::backend::remote_panes::host::own_version())
        }
        None => format!("that machine answered {status}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::swarm_remote::RemoteChannel;

    #[test]
    fn a_machine_too_old_for_the_route_is_told_which_version_to_update_to() {
        let own = crate::backend::remote_panes::host::own_version();
        for status in [404, 405] {
            assert_eq!(refusal_words(status, None), format!("that machine's AgentMux is too old to take this: update it to AgentMux {own} or newer"));
        }
        assert_eq!(refusal_words(404, Some("no such agent")), "no such agent", "a reason the machine gave is kept");
        assert_eq!(refusal_words(502, None), "that machine answered 502");
    }

    #[test]
    fn a_name_that_reads_as_a_sender_id_is_known_as_one() {
        let sender = instance_sender_id("Old-Desk", "stable");
        for name in [sender.clone(), sender.to_uppercase(), sender.replace('-', " "), "swarm_desk_0a1b2c3d".to_string()] {
            assert!(is_sender_id(&name), "{name}");
        }
        for name in ["swarm", "swarm-desk", "swarm-0a1b2c3d", "swarm-desk-0a1b2c3", "swarmy-desk-0a1b2c3d", "swarm-desk-zzzzzzzz", ""] {
            assert!(!is_sender_id(name), "{name}");
        }
    }

    #[test]
    fn the_sender_id_is_a_valid_agent_id_and_stable() {
        let id = instance_sender_id("Host42 (office)!", "local-main-b28b7a-1713be7f");
        assert!(crate::backend::reactive::sanitize::validate_agent_id(&id), "{id}");
        assert!(id.starts_with("swarm-host42office-"), "{id}");
        assert_eq!(id, instance_sender_id("Host42 (office)!", "local-main-b28b7a-1713be7f"));
        // Another channel, or another machine of the same name, is another sender.
        assert_ne!(id, instance_sender_id("Host42 (office)!", "stable"));
        let long = instance_sender_id(&"x".repeat(200), "stable");
        assert!(long.len() <= 64 && crate::backend::reactive::sanitize::validate_agent_id(&long), "{long}");
        assert!(instance_sender_id("", "stable").starts_with("swarm-host-"));
    }

    #[test]
    fn a_remote_key_splits_into_its_section_and_name() {
        assert_eq!(parse_remote_key("remote:lan:atrium#1a2b3c4d/stable/Manoz"), Some(("lan:atrium#1a2b3c4d/stable", "Manoz")));
        assert_eq!(parse_remote_key("blk-123"), None);
        assert_eq!(parse_remote_key("remote:nosep"), None);
        assert_eq!(parse_remote_key("remote:lan:x/stable/"), None);
    }

    fn host(tier: &'static str, channel: &str, stale: bool) -> RemoteHost {
        RemoteHost {
            host_id: "lan:atrium#1".into(),
            display_name: "Atrium".into(),
            needs_newer: None,
            tier,
            channels: vec![RemoteChannel {
                channel: channel.into(),
                seen_at_ms: 1,
                stale,
                os: String::new(),
                agents: vec![],
                route: Some(PeerRoute { url: "http://192.0.2.7:29700".into(), auth_key: "k".into() }),
                paired_computer: None,
                my_computer: None,
            }],
        }
    }

    #[test]
    fn a_route_is_found_only_for_a_listed_fresh_lan_instance() {
        let hosts = [host("lan", "stable", false)];
        assert_eq!(route_for(&hosts, "lan:atrium#1/stable").map(|r| r.url), Some("http://192.0.2.7:29700".to_string()));
        assert!(route_for(&hosts, "lan:atrium#1/dev").is_none());
        assert!(route_for(&[host("lan", "stable", true)], "lan:atrium#1/stable").is_none(), "stale");
        assert!(route_for(&[host("host", "stable", false)], "lan:atrium#1/stable").is_none(), "not LAN");
    }

    #[test]
    fn the_lookup_answers_for_this_sender_only_once_its_key_exists() {
        let store = crate::backend::storage::store::Store::open_in_memory().unwrap();
        let sender = this_sender_id("Atrium");
        assert!(sender_lookup(&store, "Atrium", &sender).is_none(), "no key minted yet");
        let key = store.agent_lan_key_ensure(&sender).unwrap();
        let answer = sender_lookup(&store, "Atrium", &sender.to_uppercase()).expect("answers, case-insensitively");
        assert_eq!(answer["agent_id"], sender);
        assert_eq!(answer["lan_public_key"], key.public_key);
        assert!(answer.get("private_key").is_none() && !answer.to_string().contains(&key.private_key));
        assert!(sender_lookup(&store, "Atrium", "Manoz").is_none());
    }

    #[test]
    fn the_route_never_prints_its_key() {
        let route = PeerRoute { url: "http://192.0.2.7:29700".into(), auth_key: "lan-secret".into() };
        assert!(!format!("{route:?}").contains("lan-secret"));
    }

    #[test]
    fn the_request_is_signed_so_the_receiver_can_verify_it() {
        let (public, seed) = agentmux_common::jekt_sign::generate_lan_keypair([7u8; 32]);
        use base64::{engine::general_purpose::STANDARD as BASE64, Engine as _};
        let text = broadcast_text("Atrium", 2, "merge on approval");
        let req = signed_request("swarm-atrium-0000abcd", &BASE64.encode(seed), "Manoz", &text, "msg-1", 1_000).unwrap();
        assert_eq!(req.source_agent.as_deref(), Some("swarm-atrium-0000abcd"));
        assert!(req.delivery_tier.is_none(), "the receiver sets the tier from how the request authenticated");
        assert!(agentmux_common::jekt_sign::verify_lan_jekt(
            &public,
            "msg-1",
            "swarm-atrium-0000abcd",
            "Manoz",
            1_000,
            &text,
            req.lan_sig.as_deref().unwrap(),
        ));
        assert!(signed_request("s", "not base64!", "Manoz", &text, "m", 1).is_none());
    }

    type Seen = std::sync::Arc<std::sync::Mutex<Vec<(Option<String>, serde_json::Value)>>>;

    /// A fake LAN peer's inject route: records each request's `X-AuthKey` and
    /// body, and answers with `reply`.
    async fn peer(reply: serde_json::Value) -> (PeerRoute, Seen) {
        let seen: Seen = Default::default();
        let s = seen.clone();
        let app = axum::Router::new().route(
            "/agentmux/reactive/inject",
            axum::routing::post(move |headers: axum::http::HeaderMap, axum::Json(body): axum::Json<serde_json::Value>| {
                let (s, reply) = (s.clone(), reply.clone());
                async move {
                    let key = headers.get("X-AuthKey").and_then(|v| v.to_str().ok()).map(str::to_string);
                    s.lock().unwrap().push((key, body));
                    axum::Json(reply)
                }
            }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://127.0.0.1:{}", listener.local_addr().unwrap().port());
        tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });
        (PeerRoute { url, auth_key: "peer-lan-key".into() }, seen)
    }

    fn request() -> (InjectionRequest, [u8; 32]) {
        use base64::{engine::general_purpose::STANDARD as BASE64, Engine as _};
        let (public, seed) = agentmux_common::jekt_sign::generate_lan_keypair([9u8; 32]);
        let text = broadcast_text("Atrium", 1, "hi");
        (signed_request("swarm-atrium-0000abcd", &BASE64.encode(seed), "Manoz", &text, "m-1", 1_000).unwrap(), public)
    }

    #[tokio::test]
    async fn a_delivery_goes_with_the_peers_key_and_a_signature_it_can_check() {
        let (route, seen) = peer(serde_json::json!({ "success": true })).await;
        let (req, public) = request();
        assert_eq!(send(&reqwest::Client::new(), &route, &req).await, Ok(()));
        let seen = seen.lock().unwrap();
        assert_eq!(seen[0].0.as_deref(), Some("peer-lan-key"));
        let body = &seen[0].1;
        assert_eq!(body["source_agent"], "swarm-atrium-0000abcd");
        assert_eq!(body["target_agent"], "Manoz");
        assert!(agentmux_common::jekt_sign::verify_lan_jekt(
            &public,
            body["request_id"].as_str().unwrap(),
            body["source_agent"].as_str().unwrap(),
            body["target_agent"].as_str().unwrap(),
            body["ts_secs"].as_i64().unwrap(),
            body["message"].as_str().unwrap(),
            body["lan_sig"].as_str().unwrap(),
        ));
    }

    #[tokio::test]
    async fn a_refusal_carries_the_peers_reason() {
        let (route, _) = peer(serde_json::json!({ "success": false, "error": "agent not found" })).await;
        assert_eq!(send(&reqwest::Client::new(), &route, &request().0).await, Err("agent not found".to_string()));
    }

    /// A peer that keeps the message for its agent: held, so the operator does not send it again.
    #[tokio::test]
    async fn a_message_the_peer_keeps_is_told_as_held_and_not_to_be_sent_again() {
        for (reason, why) in [("idle", "idle"), ("usage_limit", "quota"), ("needs_login", "sign in"), ("something_new", "can't take it yet")] {
            let body = serde_json::json!({ "success": false, "held": true, "held_reason": reason, "error": "send it again with urgent: true" });
            let (route, _) = peer(body).await;
            let e = send(&reqwest::Client::new(), &route, &request().0).await.unwrap_err();
            let said = e.strip_prefix(HELD_PREFIX).unwrap_or_else(|| panic!("{reason}: {e}"));
            assert!(said.contains(why) && said.contains("Don't send it again") && !said.contains("urgent"), "{reason}: {said}");
        }
    }

    #[tokio::test]
    async fn an_unreachable_peer_says_so() {
        let route = PeerRoute { url: "http://127.0.0.1:9".into(), auth_key: "k".into() };
        let Err(e) = send(&reqwest::Client::new(), &route, &request().0).await else { panic!("must fail") };
        assert!(e.starts_with("couldn't reach that machine"), "{e}");
    }

    #[test]
    fn the_text_says_where_it_came_from_and_how_many_got_it() {
        assert_eq!(
            broadcast_text("Atrium", 3, "stop and commit"),
            "Fleet broadcast from Atrium, sent by its operator to 3 agents:\n\nstop and commit"
        );
        assert!(broadcast_text("Atrium", 1, "x").contains("to 1 agent:"));
    }
}
