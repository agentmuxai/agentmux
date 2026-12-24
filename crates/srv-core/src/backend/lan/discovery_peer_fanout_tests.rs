// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The concurrent LAN peer fan-out (`query_peers_concurrently`) and how a
//! peer's pubkey answer is read.

use super::*;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

/// Spawn a minimal HTTP peer that waits `delay` before answering `status`.
/// Returns its `127.0.0.1:port`. Same raw-TCP shape as the mock servers in
/// `muxbus::pkce`'s tests — no extra dev-dependency needed.
async fn mock_peer(delay: std::time::Duration, status: &'static str, body: &'static str) -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        loop {
            let Ok((mut stream, _)) = listener.accept().await else { return };
            tokio::spawn(async move {
                let mut buf = [0u8; 2048];
                let _ = stream.read(&mut buf).await;
                tokio::time::sleep(delay).await;
                let resp = format!(
                    "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = stream.write_all(resp.as_bytes()).await;
            });
        }
    });
    format!("127.0.0.1:{}", addr.port())
}

fn peer_at(addr: &str) -> LanInstance {
    let (host, port) = addr.rsplit_once(':').unwrap();
    LanInstance {
        instance_id: format!("peer-{port}"),
        hostname: "test".into(),
        version: "0".into(),
        channel: String::new(),
        os: String::new(),
        install: String::new(),
        build: String::new(),
        address: host.to_string(),
        port: port.parse().unwrap(),
        auth_key: "k".into(),
        agents: vec![],
        agent_status: Default::default(),
        agent_lines: Default::default(),
        agent_providers: Default::default(),
        agent_kinds: Default::default(),
        agent_accounts: Default::default(),
        agent_resets: Default::default(),
        agent_seats: Default::default(),
        first_seen: 0,
        last_seen: 0,
        last_polled_ok: 0,
        install_id: String::new(),
        other_ttl_secs: 4500,
    }
}

/// The regression this fan-out exists to prevent: a slow peer listed BEFORE
/// the peer that actually has the agent must not delay the answer.
///
/// Sequentially this took `LAN_PEER_QUERY_TIMEOUT_SECS` (2s) to time the
/// slow peer out before even trying the second one. Concurrently the fast
/// peer answers immediately. The 1500ms bound sits well clear of both the
/// ~0ms concurrent path and the ≥2000ms sequential one, so it discriminates
/// without being timing-fragile.
#[tokio::test]
async fn a_slow_peer_does_not_delay_a_fast_one() {
    let slow = mock_peer(
        std::time::Duration::from_secs(LAN_PEER_QUERY_TIMEOUT_SECS + 5),
        "200 OK",
        "{}",
    )
    .await;
    let fast = mock_peer(std::time::Duration::from_millis(0), "200 OK", "{}").await;
    // Slow first — the ordering that defeated the sequential loop.
    let peers = vec![peer_at(&slow), peer_at(&fast)];
    let http = reqwest::Client::new();

    let started = std::time::Instant::now();
    let mut inflight = query_peers_concurrently(&peers, "agent-x", &http);
    let mut winner = None;
    {
        use futures_util::StreamExt as _;
        while let Some((peer_url, _key, result)) = inflight.next().await {
            if matches!(result, Ok(ref r) if r.status().is_success()) {
                winner = Some(peer_url);
                break;
            }
        }
    }
    let elapsed = started.elapsed();

    assert_eq!(
        winner.as_deref(),
        Some(format!("http://{fast}").as_str()),
        "the fast peer should win even though the slow peer was queried first"
    );
    assert!(
        elapsed < std::time::Duration::from_millis(1500),
        "fan-out should not wait on the slow peer; took {elapsed:?}"
    );
}

/// Peers with no address or no scoped lan_key are not queryable and must be
/// skipped — same eligibility rule the sequential loops applied.
#[tokio::test]
async fn ineligible_peers_are_skipped() {
    let mut no_addr = peer_at("127.0.0.1:1");
    no_addr.address = String::new();
    let mut no_key = peer_at("127.0.0.1:2");
    no_key.auth_key = String::new();
    let peers = vec![no_addr, no_key];
    let http = reqwest::Client::new();
    let inflight = query_peers_concurrently(&peers, "agent-x", &http);
    assert_eq!(inflight.len(), 0, "neither peer is eligible to be queried");
}

/// A peer's answer for a slug its agent was renamed from names the current
/// one; an answer for the name itself, or with no `current_name`, doesn't.
#[test]
fn a_renamed_answer_names_the_current_slug() {
    let body = |v: serde_json::Value| v;
    assert_eq!(
        renamed_to("loap-loap-2", &body(serde_json::json!({ "current_name": "loap-2", "lan_public_key": "k" }))),
        Some("loap-2".to_string())
    );
    assert_eq!(renamed_to("loap-2", &body(serde_json::json!({ "current_name": "Loap-2" }))), None);
    assert_eq!(renamed_to("loap-2", &body(serde_json::json!({ "lan_public_key": "k" }))), None);
    assert_eq!(renamed_to("loap-2", &body(serde_json::json!({ "current_name": "  " }))), None);
}

/// A peer that answers `/agentmux/reactive/agent?id=<id>` from `routes`
/// (404 for any other id) and counts every request it gets.
async fn routed_peer(routes: Vec<(&'static str, &'static str)>) -> (String, Arc<std::sync::atomic::AtomicUsize>) {
    let hits = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let counter = hits.clone();
    tokio::spawn(async move {
        loop {
            let Ok((mut stream, _)) = listener.accept().await else { return };
            counter.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            let routes = routes.clone();
            tokio::spawn(async move {
                let mut buf = [0u8; 2048];
                let n = stream.read(&mut buf).await.unwrap_or(0);
                let request = String::from_utf8_lossy(&buf[..n]).to_string();
                let line = request.lines().next().unwrap_or("");
                let found = routes.iter().find(|(id, _)| line.contains(&format!("id={id} ")));
                let (status, body) = match found {
                    Some((_, body)) => ("200 OK", *body),
                    None => ("404 Not Found", "{}"),
                };
                let resp = format!(
                    "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = stream.write_all(resp.as_bytes()).await;
            });
        }
    });
    (format!("127.0.0.1:{}", addr.port()), hits)
}

fn controller() -> LanDiscoveryController {
    LanDiscoveryController::new(
        "self".into(),
        "test".into(),
        "0".into(),
        0,
        Arc::new(crate::backend::eventbus::EventBus::new()),
        "k".into(),
    )
}

fn cached(c: &LanDiscoveryController, name: &str) -> bool {
    c.pubkey_cache.read().unwrap().contains_key(name)
}

/// SECURITY: a peer answering a lookup for `x` with `current_name: victim`
/// and its own key plants nothing, under either name. The asked-for name is
/// reported renamed (it never verifies); a later lookup for `victim` still
/// goes to the network.
#[tokio::test]
async fn a_peer_supplied_current_name_plants_no_key() {
    let (addr, hits) = routed_peer(vec![
        ("anyone", r#"{"current_name":"victim","lan_public_key":"YXR0YWNrZXI=","uid":"u-evil","uid_public_key":"YXR0YWNrZXI="}"#),
    ])
    .await;
    let c = controller();
    let http = reqwest::Client::new();
    let peers = vec![peer_at(&addr)];
    assert!(matches!(c.pubkey_from_peers(&peers, "anyone", &http).await, LanPubkeyLookup::Renamed(n) if n == "victim"));
    assert!(!cached(&c, "victim") && !cached(&c, "anyone"), "nothing cached from a renamed answer");
    assert!(c.cached_lan_uid_key("victim").is_none());

    let before = hits.load(std::sync::atomic::Ordering::SeqCst);
    assert!(matches!(c.pubkey_from_peers(&peers, "victim", &http).await, LanPubkeyLookup::NotFound));
    assert!(hits.load(std::sync::atomic::Ordering::SeqCst) > before, "the lookup for victim asked the network");
}

/// A `current_name` that isn't a valid agent id is ignored: the answer is
/// read as the asked-for name's own.
#[tokio::test]
async fn an_invalid_current_name_is_ignored() {
    let (addr, _) = routed_peer(vec![("agentx", r#"{"current_name":"not an id!","lan_public_key":"a2V5"}"#)]).await;
    let c = controller();
    let found = c.pubkey_from_peers(&[peer_at(&addr)], "agentx", &reqwest::Client::new()).await;
    assert!(matches!(found, LanPubkeyLookup::Found(k) if k == b"key"));
    assert!(cached(&c, "agentx") && !cached(&c, "not an id!"));
}

/// A real rename: the former slug is reported renamed, and the current name
/// resolves through a lookup of its own, cached under that name.
#[tokio::test]
async fn a_renamed_agent_resolves_by_a_lookup_of_its_current_name() {
    let (addr, _) = routed_peer(vec![
        ("loap-loap-2", r#"{"current_name":"loap-2","lan_public_key":"a2V5"}"#),
        ("loap-2", r#"{"lan_public_key":"a2V5"}"#),
    ])
    .await;
    let c = controller();
    let http = reqwest::Client::new();
    let peers = vec![peer_at(&addr)];
    assert!(matches!(c.pubkey_from_peers(&peers, "loap-loap-2", &http).await, LanPubkeyLookup::Renamed(n) if n == "loap-2"));
    assert!(!cached(&c, "loap-2"));
    assert!(matches!(c.pubkey_from_peers(&peers, "loap-2", &http).await, LanPubkeyLookup::Found(k) if k == b"key"));
    assert!(cached(&c, "loap-2") && !cached(&c, "loap-loap-2"));
}

/// A UID key the cache no longer holds is asked for afresh, and only an
/// answer with the same name key counts.
#[tokio::test]
async fn a_refetch_returns_the_uid_key_beside_the_same_name_key() {
    let (addr, _) = routed_peer(vec![("agentx", r#"{"lan_public_key":"a2V5","uid":"u-1","uid_public_key":"dWtleQ=="}"#)]).await;
    let c = controller();
    let http = reqwest::Client::new();
    let peers = vec![peer_at(&addr)];
    assert!(c.cached_lan_uid_key("agentx").is_none(), "nothing cached to start with");
    let got = c.refetch_lan_uid_key_from(&peers, "agentx", b"key", &http).await;
    assert_eq!(got, Some(("u-1".to_string(), b"ukey".to_vec())));
    // Another name key than the one that verified: not the same agent's answer.
    assert!(c.refetch_lan_uid_key_from(&peers, "agentx", b"other", &http).await.is_none());
}

#[tokio::test]
async fn a_refetch_with_no_uid_key_in_the_answer_or_no_peer_gives_none() {
    let (addr, _) = routed_peer(vec![("agentx", r#"{"lan_public_key":"a2V5"}"#)]).await;
    let c = controller();
    let http = reqwest::Client::new();
    assert!(c.refetch_lan_uid_key_from(&[peer_at(&addr)], "agentx", b"key", &http).await.is_none());
    assert!(c.refetch_lan_uid_key_from(&[], "agentx", b"key", &http).await.is_none());
}

/// A refetch that shows nothing must not replace the cached answer that
/// verified the message: not with a miss, not with another peer's key.
#[tokio::test]
async fn a_refetch_that_shows_nothing_leaves_the_cached_answer_as_it_was() {
    let c = controller();
    let http = reqwest::Client::new();
    c.seed_lan_pubkey_for_test("agentx", b"key".to_vec(), None);
    assert!(c.refetch_lan_uid_key_from(&[], "agentx", b"key", &http).await.is_none());
    assert!(matches!(c.find_agent_lan_pubkey("agentx", &http).await, LanPubkeyLookup::Found(k) if k == b"key"), "no miss cached over the key");

    let (addr, _) = routed_peer(vec![("agentx", r#"{"lan_public_key":"b3RoZXI=","uid":"u-1","uid_public_key":"dWtleQ=="}"#)]).await;
    assert!(c.refetch_lan_uid_key_from(&[peer_at(&addr)], "agentx", b"key", &http).await.is_none());
    assert!(matches!(c.find_agent_lan_pubkey("agentx", &http).await, LanPubkeyLookup::Found(k) if k == b"key"), "another peer's key not cached over it");

    // Nothing cached before: nothing cached after.
    assert!(c.refetch_lan_uid_key_from(&[], "agenty", b"key", &http).await.is_none());
    assert!(!cached(&c, "agenty"));
}

/// Peers that could not be reached say nothing about the key: no miss is
/// cached for them, so the next lookup asks again. A peer that answered "not
/// here" is an answer, and is cached.
#[tokio::test]
async fn a_miss_is_cached_only_when_a_peer_answered() {
    let http = reqwest::Client::new();
    let c = controller();
    assert!(matches!(c.pubkey_from_peers(&[], "agentx", &http).await, LanPubkeyLookup::NotFound));
    assert!(!cached(&c, "agentx"), "no peers: nothing learned");
    let dead = peer_at("127.0.0.1:1");
    assert!(matches!(c.pubkey_from_peers(&[dead], "agentx", &http).await, LanPubkeyLookup::NotFound));
    assert!(!cached(&c, "agentx"), "a peer that could not be reached: nothing learned");
    for refusal in ["401 Unauthorized", "429 Too Many Requests", "503 Service Unavailable"] {
        let addr = mock_peer(std::time::Duration::ZERO, refusal, "{}").await;
        assert!(matches!(c.pubkey_from_peers(&[peer_at(&addr)], "agentx", &http).await, LanPubkeyLookup::NotFound));
        assert!(!cached(&c, "agentx"), "{refusal}: the peer said nothing about the key");
    }
    let addr = mock_peer(std::time::Duration::ZERO, "200 OK", "not json").await;
    assert!(matches!(c.pubkey_from_peers(&[peer_at(&addr)], "agentx", &http).await, LanPubkeyLookup::NotFound));
    assert!(!cached(&c, "agentx"), "an answer that is not JSON");
    let (addr, _) = routed_peer(vec![]).await;
    assert!(matches!(c.pubkey_from_peers(&[peer_at(&addr)], "agentx", &http).await, LanPubkeyLookup::NotFound));
    assert!(cached(&c, "agentx"), "a peer said it has no such agent");
}

/// A miss served from the cache is asked again once; a miss the lookup just
/// made is not repeated, and a limiter refusal reads as a miss.
#[tokio::test]
async fn an_old_cached_miss_is_asked_again_and_a_fresh_one_is_not() {
    let (addr, hits) = routed_peer(vec![("agentx", r#"{"lan_public_key":"a2V5"}"#)]).await;
    let http = reqwest::Client::new();
    let peers = vec![peer_at(&addr)];
    let c = controller();
    let asked = || hits.load(std::sync::atomic::Ordering::SeqCst);

    assert!(matches!(c.find_agent_lan_pubkey_again_from(&peers, "agentx", &http).await, LanPubkeyLookup::NotFound), "no cached miss");
    c.seed_lan_pubkey_miss_for_test("agentx", 1);
    assert!(matches!(c.find_agent_lan_pubkey_again_from(&peers, "agentx", &http).await, LanPubkeyLookup::NotFound), "a miss made a second ago");
    assert_eq!(asked(), 0, "neither asked the network");

    c.seed_lan_pubkey_miss_for_test("agentx", 10_000);
    assert!(matches!(c.find_agent_lan_pubkey_again_from(&peers, "agentx", &http).await, LanPubkeyLookup::NotFound), "an expired miss");
    assert_eq!(asked(), 0, "was not served from the cache, so not asked again");

    c.seed_lan_pubkey_miss_for_test("agentx", 30);
    assert!(matches!(c.find_agent_lan_pubkey_again_from(&peers, "agentx", &http).await, LanPubkeyLookup::Found(k) if k == b"key"));
    assert_eq!(asked(), 1);
    assert!(matches!(c.find_agent_lan_pubkey("agentx", &http).await, LanPubkeyLookup::Found(_)), "and the key is cached");
}

/// An old miss that the peers still confirm stays a miss.
#[tokio::test]
async fn an_old_miss_that_is_still_a_miss_stays_one() {
    let (addr, hits) = routed_peer(vec![]).await;
    let http = reqwest::Client::new();
    let c = controller();
    c.seed_lan_pubkey_miss_for_test("agentx", 30);
    assert!(matches!(c.find_agent_lan_pubkey_again_from(&[peer_at(&addr)], "agentx", &http).await, LanPubkeyLookup::NotFound));
    assert_eq!(hits.load(std::sync::atomic::Ordering::SeqCst), 1, "asked once");
}

/// A test's controller never opens a real mDNS daemon: that registers a service
/// on the real multicast group and shows up as a fake peer in an AgentMux
/// installed on the same machine. Asking for LAN still records the want.
#[tokio::test]
async fn a_test_controller_never_opens_a_daemon() {
    let c = controller();
    c.apply(true);
    assert!(c.is_wanted(), "the want is recorded");
    assert!(c.health().is_none(), "but no daemon is running, so nothing was announced");
    assert!(!c.restart_if_wanted() && !c.rebuild(), "a restart or rebuild cannot start one either");
    assert!(c.health().is_none());
}

/// The cache's time left for `name`, if it has an entry.
fn agent_cache_left(c: &LanDiscoveryController, name: &str) -> Option<std::time::Duration> {
    c.agent_cache.read().unwrap().get(name).map(|e| e.expires.saturating_duration_since(std::time::Instant::now()))
}

/// A peer that gave no answer says nothing about where the agent is: the miss is remembered for seconds, not a minute, so the
/// next message asks again instead of going to the relay for the whole minute. A peer that said "no such agent" is an answer.
#[tokio::test]
async fn a_peer_that_gave_no_answer_is_not_remembered_as_the_agent_being_elsewhere() {
    let http = reqwest::Client::new();
    let c = controller();
    *c.peers_for_test.lock().unwrap() = vec![peer_at("127.0.0.1:1")];
    assert!(c.find_agent("charlie-agent", &http).await.is_none());
    let left = agent_cache_left(&c, "charlie-agent").expect("the miss is remembered");
    assert!(left <= std::time::Duration::from_secs(agent_lookup::UNHEARD_MISS_SECS), "an unheard peer: a short memory, not {left:?}");

    let (said_no, _) = routed_peer(vec![]).await;
    let c = controller();
    *c.peers_for_test.lock().unwrap() = vec![peer_at(&said_no)];
    assert!(c.find_agent("charlie-agent", &http).await.is_none());
    let left = agent_cache_left(&c, "charlie-agent").unwrap();
    assert!(left > std::time::Duration::from_secs(LAN_AGENT_CACHE_TTL_SECS / 2), "every peer said no: the full memory, not {left:?}");
}

/// One fan-out that left a peer unheard is repeated at once, so a peer that failed once and answers the second time still
/// gets the message over the LAN.
#[tokio::test]
async fn a_peer_that_failed_once_is_asked_again_before_the_message_goes_to_the_relay() {
    let hits = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let counter = hits.clone();
    tokio::spawn(async move {
        loop {
            let Ok((mut stream, _)) = listener.accept().await else { return };
            let nth = counter.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            tokio::spawn(async move {
                let mut buf = [0u8; 2048];
                let _ = stream.read(&mut buf).await;
                let (status, body) = if nth == 0 { ("503 Service Unavailable", "{}") } else { ("200 OK", "{}") };
                let resp = format!("HTTP/1.1 {status}
Content-Type: application/json
Content-Length: {}
Connection: close

{body}", body.len());
                let _ = stream.write_all(resp.as_bytes()).await;
            });
        }
    });
    let http = reqwest::Client::new();
    let c = controller();
    *c.peers_for_test.lock().unwrap() = vec![peer_at(&format!("127.0.0.1:{}", addr.port()))];
    let found = c.find_agent("charlie-agent", &http).await;
    assert!(found.is_some(), "the second ask finds it");
    assert_eq!(hits.load(std::sync::atomic::Ordering::SeqCst), 2);
}

/// A peer that stays unheard is asked less and less often: each miss in a row remembers the next for longer.
#[tokio::test]
async fn a_peer_that_stays_unheard_is_asked_less_and_less_often() {
    let http = reqwest::Client::new();
    let c = controller();
    *c.peers_for_test.lock().unwrap() = vec![peer_at("127.0.0.1:1")];
    let mut remembered = Vec::new();
    for _ in 0..4 {
        assert!(c.find_agent("charlie-agent", &http).await.is_none());
        remembered.push(agent_cache_left(&c, "charlie-agent").unwrap().as_secs_f64().ceil() as u64);
        // The memory has run out, as it would after its time; the streak stays.
        c.agent_cache.write().unwrap().get_mut("charlie-agent").unwrap().expires = std::time::Instant::now();
    }
    assert!(remembered.windows(2).all(|w| w[1] >= w[0]), "{remembered:?}");
    assert!(remembered[3] > remembered[0], "{remembered:?}");
}

/// A machine that runs two copies of AgentMux can have both answer for one agent: every peer that has it is returned, the first to
/// answer first, so the sender can try the next when the first refuses it. A peer that says no is not one of them.
#[tokio::test]
async fn every_peer_that_has_the_agent_is_found_not_only_the_first() {
    let first = mock_peer(std::time::Duration::from_millis(0), "200 OK", "{}").await;
    let second = mock_peer(std::time::Duration::from_millis(50), "200 OK", "{}").await;
    let no = mock_peer(std::time::Duration::from_millis(0), "404 Not Found", "{}").await;
    let http = reqwest::Client::new();
    let c = controller();
    *c.peers_for_test.lock().unwrap() = vec![peer_at(&no), peer_at(&second), peer_at(&first)];
    let found = c.find_agent_all("vmer", &http).await;
    let urls: Vec<String> = found.iter().map(|(url, _)| url.clone()).collect();
    assert_eq!(urls, [format!("http://{first}"), format!("http://{second}")]);
    // Remembered together, and `find_agent` is the first of them.
    assert_eq!(c.find_agent_all("vmer", &http).await, found);
    assert_eq!(c.find_agent("vmer", &http).await.map(|(url, _)| url), Some(format!("http://{first}")));
}

/// The second copy is waited for only a moment: a peer that is slow, or down, never holds the message up.
#[tokio::test]
async fn a_second_copy_that_is_slow_does_not_hold_the_message_up() {
    let fast = mock_peer(std::time::Duration::from_millis(0), "200 OK", "{}").await;
    let slow = mock_peer(std::time::Duration::from_millis(1500), "200 OK", "{}").await;
    let http = reqwest::Client::new();
    let c = controller();
    *c.peers_for_test.lock().unwrap() = vec![peer_at(&slow), peer_at(&fast)];
    let started = std::time::Instant::now();
    let found = c.find_agent_all("vmer", &http).await;
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(started.elapsed() < std::time::Duration::from_millis(1200), "took {:?}", started.elapsed());
}

/// A peer that has the agent defined but not running answers first: the peer that runs it is still tried before it.
#[tokio::test]
async fn a_peer_that_runs_the_agent_is_tried_before_one_that_only_has_it_defined() {
    let stopped = mock_peer(std::time::Duration::from_millis(0), "200 OK", r#"{"stopped":true}"#).await;
    let running = mock_peer(std::time::Duration::from_millis(60), "200 OK", "{}").await;
    let http = reqwest::Client::new();
    let c = controller();
    *c.peers_for_test.lock().unwrap() = vec![peer_at(&stopped), peer_at(&running)];
    let urls: Vec<String> = c.find_agent_all("vmer", &http).await.into_iter().map(|(url, _)| url).collect();
    assert_eq!(urls, [format!("http://{running}"), format!("http://{stopped}")]);
}

/// A sender that announces itself rarely drops out of the peer list while it runs. A signed message from it must still find its key:
/// the peers that went quiet lately are asked when no listed one has it.
#[tokio::test]
async fn a_key_is_found_on_a_peer_that_went_quiet_lately_when_no_listed_peer_has_it() {
    let http = reqwest::Client::new();
    let now = agentmux_common::time::now_secs_u64();
    let (listed, _) = routed_peer(vec![]).await;
    let (sender_host, _) = routed_peer(vec![("posa-quiet", r#"{"lan_public_key":"YXR0YWNrZXI="}"#)]).await;

    let c = controller();
    *c.peers_for_test.lock().unwrap() = vec![peer_at(&listed)];
    assert!(matches!(c.find_agent_lan_pubkey("posa-quiet", &http).await, LanPubkeyLookup::NotFound), "the sender's host was never heard from");

    let mut quiet = peer_at(&sender_host);
    quiet.last_seen = now - 4501;
    recent_peers::remember(vec![quiet], now);
    let c = controller();
    *c.peers_for_test.lock().unwrap() = vec![peer_at(&listed)];
    assert!(matches!(c.find_agent_lan_pubkey("posa-quiet", &http).await, LanPubkeyLookup::Found(k) if k == b"attacker"), "the quiet host is asked and answers");
    assert!(cached(&c, "posa-quiet"), "and the key is remembered as any found key is");
}

/// The quiet peers are asked only when the listed ones have nothing: a key a listed peer gives is taken as before.
#[tokio::test]
async fn a_listed_peer_that_has_the_key_is_asked_alone() {
    let http = reqwest::Client::new();
    let now = agentmux_common::time::now_secs_u64();
    let (listed, _) = routed_peer(vec![("posa-listed", r#"{"lan_public_key":"YXR0YWNrZXI="}"#)]).await;
    let (quiet_host, quiet_hits) = routed_peer(vec![("posa-listed", r#"{"lan_public_key":"b3RoZXI="}"#)]).await;
    let mut quiet = peer_at(&quiet_host);
    quiet.last_seen = now - 4501;
    recent_peers::remember(vec![quiet], now);
    let c = controller();
    *c.peers_for_test.lock().unwrap() = vec![peer_at(&listed)];
    assert!(matches!(c.find_agent_lan_pubkey("posa-listed", &http).await, LanPubkeyLookup::Found(k) if k == b"attacker"));
    assert_eq!(quiet_hits.load(std::sync::atomic::Ordering::SeqCst), 0, "the quiet peer was not asked");
}

/// Two of my machines each have an agent of one name, and the wrong one answers first.
#[tokio::test]
async fn a_key_two_machines_answer_for_is_the_pinned_one_or_the_proven_installs() {
    // "b3RoZXI=" is "other", "bWluZQ==" is "mine".
    let quick = std::time::Duration::from_millis(0);
    let other = mock_peer(quick, "200 OK", r#"{"lan_public_key":"b3RoZXI="}"#).await;
    let mine = mock_peer(std::time::Duration::from_millis(80), "200 OK", r#"{"lan_public_key":"bWluZQ=="}"#).await;
    let (mut a, mut b) = (peer_at(&other), peer_at(&mine));
    a.install_id = "install-other".into();
    b.install_id = "install-mine".into();
    let http = reqwest::Client::new();
    let ask = |install: Option<&'static str>, pinned: Option<&'static [u8]>| {
        let c = controller();
        c.seed_peers_for_test(vec![a.clone(), b.clone()]);
        let http = http.clone();
        async move { c.find_agent_lan_pubkey_for("korp", install, pinned, &http).await }
    };
    assert!(matches!(ask(None, Some(b"mine")).await, LanPubkeyLookup::Found(k) if k == b"mine"), "the pinned key, though slower");
    assert!(matches!(ask(Some("install-mine"), None).await, LanPubkeyLookup::Found(k) if k == b"mine"), "the install the request proved");
    assert!(matches!(ask(Some("install-other"), Some(b"mine")).await, LanPubkeyLookup::Found(k) if k == b"other"), "the proven install's own key, for the pin to judge");

    // A key cached for one machine's message is not handed to the other's.
    let c = controller();
    c.seed_peers_for_test(vec![a.clone(), b.clone()]);
    assert!(matches!(c.find_agent_lan_pubkey("korp", &http).await, LanPubkeyLookup::Found(k) if k == b"other"), "by name alone, the first");
    assert!(matches!(c.find_agent_lan_pubkey_for("korp", Some("install-mine"), None, &http).await, LanPubkeyLookup::Found(k) if k == b"mine"));
}

/// An agent that is running answers for its name ahead of one that is only defined.
#[tokio::test]
async fn a_running_agents_key_is_taken_before_a_stopped_ones() {
    let stopped = mock_peer(std::time::Duration::from_millis(0), "200 OK", r#"{"stopped":true,"lan_public_key":"b3RoZXI="}"#).await;
    let running = mock_peer(std::time::Duration::from_millis(60), "200 OK", r#"{"lan_public_key":"bWluZQ=="}"#).await;
    let c = controller();
    c.seed_peers_for_test(vec![peer_at(&stopped), peer_at(&running)]);
    let found = c.find_agent_lan_pubkey_for("korp", None, None, &reqwest::Client::new()).await;
    assert!(matches!(found, LanPubkeyLookup::Found(k) if k == b"mine"));
}
