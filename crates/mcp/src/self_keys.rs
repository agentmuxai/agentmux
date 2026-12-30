// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Identity M4d-3: this agent's signing keys, fetched from srv
//! (`GET /agentmux/agents/self/keys`) rather than only read from `.mcp.json`
//! (`SPEC_AGENT_IDENTITY_CARRIED_NOT_DERIVED_2026_09_23.md` §6.5.10).
//!
//! The env copy goes stale: srv rotates the host jekt key after 24 h, and an
//! agent running longer keeps signing with the key it was launched with, so
//! every jekt it sends fails srv's check. Fetched at startup and again once
//! the fetched key reaches the expiry srv served with it: srv rotates a key
//! only after that, so until then nothing newer exists, and the fetch that
//! follows it is what rotates it. Checked before every tool call, so a UI
//! automation proof is signed with a live key too.
//!
//! The start file holds no signing value, so these fetched keys are the keys. The name-keyed ones
//! are used only when the slug srv served them for is exactly this process's `AGENTMUX_AGENT_ID`
//! (a spawn writes the definition's slug there, so the two agree; an agent that still signs under
//! a name its row doesn't have signs with the env keys of a file an older version wrote, if any).
//! The UID-keyed keys are held for M4d-6's v2 signatures. Nothing here is
//! logged.

use std::sync::Mutex;
use std::time::{Duration, Instant};

use agentmux_common::AUTH_KEY_HEADER;
use serde::Deserialize;

/// Re-fetch a copy this old even with no expiry to go by (an older srv).
const REFRESH_AFTER: Duration = Duration::from_secs(5 * 60);

#[derive(Deserialize, Default, Clone)]
struct Wire {
    slug: String,
    jekt_key: Option<String>,
    /// Unix seconds; absent from an srv that predates it.
    #[serde(default)]
    jekt_key_expires_at: Option<i64>,
    lan_key: Option<String>,
    #[serde(default)]
    uid: String,
    uid_lan_key: Option<String>,
}

struct Cached {
    keys: Wire,
    fetched_at: Instant,
}

static CACHE: Mutex<Option<Cached>> = Mutex::new(None);

/// `AGENTMUX_AGENT_ID` and the key env vars are process-wide: every test that sets them holds this.
#[cfg(test)]
pub(crate) static ENV_LOCK: Mutex<()> = Mutex::new(());

static FETCH: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// The answer srv gives a request whose identity signature does not verify: the key this process holds is not the
/// one srv has (it was replaced while this process ran).
const REJECTED_SIGNATURE: &str = "identity signature verification failed";

/// Whether a tool's error is srv rejecting this agent's signature.
pub(crate) fn is_rejected_signature(error: &str) -> bool {
    error.contains(REJECTED_SIGNATURE)
}

/// `run`, and once more after srv rejects its signature: the key held is not the one srv has (it was replaced while
/// this process ran), so the keys are asked for again first. A rejected call did nothing, so repeating it is safe.
pub(crate) async fn run_healing_a_rejected_signature<T, Fut>(
    client: &reqwest::Client,
    local_url: &str,
    auth_key: &str,
    run: impl Fn() -> Fut,
) -> anyhow::Result<T>
where
    Fut: std::future::Future<Output = anyhow::Result<T>>,
{
    match run().await {
        Err(e) if is_rejected_signature(&format!("{e:#}")) => {
            forget_fetched();
            refresh_if_stale(client, local_url, auth_key).await;
            run().await
        }
        other => other,
    }
}

/// Drop the held copy and the retry gate, so the next `refresh_if_stale` asks srv again at once.
pub(crate) fn forget_fetched() {
    *CACHE.lock().unwrap_or_else(|e| e.into_inner()) = None;
    *LAST_ATTEMPT.lock().unwrap_or_else(|e| e.into_inner()) = None;
}

/// When a fetch was last tried. With no usable copy (an srv without the
/// endpoint, an unreachable one), every tool call would otherwise retry and
/// wait out the request; this spaces the retries.
static LAST_ATTEMPT: Mutex<Option<Instant>> = Mutex::new(None);
const RETRY_AFTER: Duration = Duration::from_secs(60);
/// Short, so a slow srv delays a tool call by this at most.
const FETCH_TIMEOUT: Duration = Duration::from_secs(3);

/// Whether this process runs in a container agent's container, by the hint srv puts in its environment.
/// Only a hint for this client (srv never reads it): it makes the MCP skip signing material it holds none
/// of, and srv attributes the request by the container's token.
pub(crate) fn in_container() -> bool {
    is_container_hint(std::env::var("AGENTMUX_IN_CONTAINER").ok().as_deref())
}

fn is_container_hint(value: Option<&str>) -> bool {
    value == Some("1")
}

/// Whether this process lasts for one turn only: srv says so of a turn it runs as its own process (Codex exec, Gemini,
/// a container agent).
pub(crate) fn one_turn_process() -> bool {
    // Off under test: a test run started by such an agent would otherwise refuse its own loops.
    !cfg!(test) && std::env::var("AGENTMUX_PER_TURN").as_deref() == Ok("1")
}

/// Fetch the keys if there is no copy yet, or it is older than five minutes (a key replaced while this process ran is picked up then; srv serves the same one until it is replaced). Errors
/// leave the old copy (or none) in place: signing then falls back to the env
/// keys, exactly as before M4d-3.
pub(crate) async fn refresh_if_stale(client: &reqwest::Client, local_url: &str, auth_key: &str) {
    // One fetch at a time: a call made while the startup fetch is in flight waits for it (the start file holds
    // no key to sign with meanwhile), then finds the copy it left.
    let _one_fetch = FETCH.lock().await;
    let fresh = CACHE.lock().unwrap_or_else(|e| e.into_inner()).as_ref().is_some_and(|c| still_good(c, agentmux_common::time::now_secs()));
    // In a container srv signs for the agent and refuses this route: the hint skips the call.
    if fresh || in_container() || local_url.is_empty() || std::env::var("AGENTMUX_AGENT_TOKEN").map_or(true, |t| t.trim().is_empty()) {
        return;
    }
    {
        let mut last = LAST_ATTEMPT.lock().unwrap_or_else(|e| e.into_inner());
        if last.is_some_and(|t| t.elapsed() < RETRY_AFTER) {
            return;
        }
        *last = Some(Instant::now());
    }
    let url = format!("{}/agentmux/agents/self/keys", local_url.trim_end_matches('/'));
    let Ok(resp) = client.get(&url).header(AUTH_KEY_HEADER, auth_key).timeout(FETCH_TIMEOUT).send().await else { return };
    if !resp.status().is_success() {
        return;
    }
    if let Ok(keys) = resp.json::<Wire>().await {
        *CACHE.lock().unwrap_or_else(|e| e.into_inner()) = Some(Cached { keys, fetched_at: Instant::now() });
    }
}

/// Whether the keys are still on their way: a fetch was tried a moment ago and nothing is held yet. The first
/// signed call of a process made by hand lands in this window (the fetch runs beside startup), and its answer
/// should say to try again, not that the agent needs a respawn (#47532).
pub(crate) fn fetch_in_progress() -> bool {
    let held = CACHE.lock().unwrap_or_else(|e| e.into_inner()).is_some();
    let since = LAST_ATTEMPT.lock().unwrap_or_else(|e| e.into_inner()).map(|t| t.elapsed());
    fetch_pending(held, since)
}

/// `fetch_in_progress` on its inputs: whether a copy is held, and how long ago the last fetch was started.
fn fetch_pending(held: bool, since_last_attempt: Option<Duration>) -> bool {
    !held && since_last_attempt.is_some_and(|d| d < FETCH_TIMEOUT + Duration::from_secs(2))
}

/// Whether a cached copy needs no re-fetch at `now` (unix seconds).
fn still_good(c: &Cached, now: i64) -> bool {
    c.fetched_at.elapsed() < REFRESH_AFTER && c.keys.jekt_key_expires_at.is_none_or(|expires| now < expires)
}

/// A fetched name-keyed key, decoded, when srv served it for exactly the name
/// this process signs as.
fn name_key(pick: impl Fn(&Wire) -> Option<&String>) -> Option<Vec<u8>> {
    let own = std::env::var("AGENTMUX_AGENT_ID").ok()?;
    let cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    let cached = cache.as_ref()?;
    if cached.keys.slug != own {
        return None;
    }
    agentmux_common::jekt_sign::decode_key(pick(&cached.keys)?)
}

/// The host jekt HMAC key: the fetched one when it is ours, else the env's (set only by a file an older version wrote).
pub(crate) fn jekt_key() -> Option<Vec<u8>> {
    name_key(|k| k.jekt_key.as_ref()).or_else(|| env_key("AGENTMUX_JEKT_KEY"))
}

/// The LAN (and cross-channel) private key: fetched when ours, else the env's (set only by a file an older version wrote).
pub(crate) fn lan_key() -> Option<Vec<u8>> {
    name_key(|k| k.lan_key.as_ref()).or_else(|| env_key("AGENTMUX_LAN_KEY"))
}

/// This agent's UID and its UID-keyed LAN private key, for the v2 signature
/// (identity M4d-6). Only ever the fetched key, never an env one: the v2
/// signature claims the UID, so it must come from srv's own record of it.
pub(crate) fn uid_signer() -> Option<(String, Vec<u8>)> {
    let cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    let keys = &cache.as_ref()?.keys;
    let uid = keys.uid.trim();
    if uid.is_empty() {
        return None;
    }
    Some((uid.to_string(), agentmux_common::jekt_sign::decode_key(keys.uid_lan_key.as_ref()?)?))
}

fn env_key(var: &str) -> Option<Vec<u8>> {
    std::env::var(var).ok().filter(|s| !s.is_empty()).and_then(|b64| agentmux_common::jekt_sign::decode_key(&b64))
}

#[cfg(test)]
pub(crate) fn set_for_test(slug: &str, jekt_key: Option<&str>) {
    *CACHE.lock().unwrap_or_else(|e| e.into_inner()) = Some(Cached {
        keys: Wire { slug: slug.to_string(), jekt_key: jekt_key.map(str::to_string), ..Default::default() },
        fetched_at: Instant::now(),
    });
}

#[cfg(test)]
pub(crate) fn clear_for_test() {
    *CACHE.lock().unwrap_or_else(|e| e.into_inner()) = None;
}

#[cfg(test)]
mod tests {
    #[test]
    fn only_srvs_own_rejection_is_a_rejected_signature() {
        assert!(super::is_rejected_signature("srv returned 403: identity signature verification failed"));
        assert!(!super::is_rejected_signature("agent_id=\"x\" is not currently registered with a pane"));
    }

    #[test]
    fn forgetting_the_fetched_copy_lets_the_next_call_fetch_at_once() {
        let _guard = super::ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        super::set_for_test("aria", Some("AQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQE="));
        *super::LAST_ATTEMPT.lock().unwrap() = Some(std::time::Instant::now());
        super::forget_fetched();
        assert!(super::CACHE.lock().unwrap().is_none());
        assert!(super::LAST_ATTEMPT.lock().unwrap().is_none(), "the 60 s retry gate is open again");
    }

    /// A call made while the first fetch is in flight waits for it and uses its answer, with one request made.
    #[tokio::test]
    async fn a_call_during_the_first_fetch_waits_for_it() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let _guard = super::ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        super::forget_fetched();
        std::env::set_var("AGENTMUX_AGENT_TOKEN", "t");
        std::env::remove_var("AGENTMUX_IN_CONTAINER");
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let served = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let counter = served.clone();
        tokio::spawn(async move {
            loop {
                let Ok((mut sock, _)) = listener.accept().await else { return };
                counter.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                let mut buf = [0u8; 2048];
                let _ = sock.read(&mut buf).await;
                tokio::time::sleep(std::time::Duration::from_millis(300)).await;
                let body = r#"{"slug":"aria","jekt_key":"BwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwc=","lan_key":null,"uid":""}"#;
                let _ = sock
                    .write_all(format!("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).as_bytes())
                    .await;
            }
        });
        let client = reqwest::Client::new();
        let (first, second) = tokio::join!(super::refresh_if_stale(&client, &url, "k"), async {
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
            super::refresh_if_stale(&client, &url, "k").await;
            super::CACHE.lock().unwrap().is_some()
        });
        let _ = first;
        assert!(second, "the second call returned with the first call's keys held");
        assert_eq!(served.load(std::sync::atomic::Ordering::SeqCst), 1, "one request, not two");
        super::forget_fetched();
        std::env::remove_var("AGENTMUX_AGENT_TOKEN");
    }

    /// Answers the key request with each of `bodies` in turn (the last one again after that); returns srv's url.
    async fn serve_keys(bodies: Vec<&'static str>) -> String {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move {
            for n in 0.. {
                let Ok((mut sock, _)) = listener.accept().await else { return };
                let body = bodies[n.min(bodies.len() - 1)];
                let mut buf = [0u8; 2048];
                let _ = sock.read(&mut buf).await;
                let reply = format!("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
                let _ = sock.write_all(reply.as_bytes()).await;
            }
        });
        url
    }

    /// An MCP that outlives the re-issue: it holds the old key, srv rejects its signature once, it asks srv again, and
    /// the same call goes through with the current key. A different error is not repeated.
    #[tokio::test]
    async fn an_old_key_held_is_replaced_after_one_rejected_signature_and_the_call_goes_through() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let _guard = super::ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        super::forget_fetched();
        std::env::set_var("AGENTMUX_AGENT_TOKEN", "t");
        std::env::set_var("AGENTMUX_AGENT_ID", "aria");
        std::env::remove_var("AGENTMUX_IN_CONTAINER");
        std::env::remove_var("AGENTMUX_JEKT_KEY");
        // srv served [7; 32] to this process at its start, and has served [1; 32] since the re-issue.
        let url = serve_keys(vec![
            r#"{"slug":"aria","jekt_key":"BwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwc=","lan_key":null,"uid":""}"#,
            r#"{"slug":"aria","jekt_key":"AQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQE=","lan_key":null,"uid":""}"#,
        ])
        .await;
        let client = reqwest::Client::new();
        super::refresh_if_stale(&client, &url, "k").await;
        assert_eq!(jekt_key().as_deref(), Some(&[7u8; 32][..]), "the old key is held");

        let calls = AtomicUsize::new(0);
        let signs_as_srv_expects = || async {
            calls.fetch_add(1, Ordering::SeqCst);
            match jekt_key().as_deref() {
                Some(k) if k == [1u8; 32] => Ok("verified"),
                _ => Err(anyhow::anyhow!("srv returned 403: identity signature verification failed")),
            }
        };
        let out = super::run_healing_a_rejected_signature(&client, &url, "k", signs_as_srv_expects).await;
        assert_eq!(out.unwrap(), "verified", "the next message verifies");
        assert_eq!(calls.load(Ordering::SeqCst), 2, "one rejection, one repeat");

        let other = AtomicUsize::new(0);
        let fails_otherwise = || async {
            other.fetch_add(1, Ordering::SeqCst);
            Err::<&str, _>(anyhow::anyhow!("the pane is gone"))
        };
        assert!(super::run_healing_a_rejected_signature(&client, &url, "k", fails_otherwise).await.is_err());
        assert_eq!(other.load(Ordering::SeqCst), 1, "any other error is returned as it is");
        super::forget_fetched();
        std::env::remove_var("AGENTMUX_AGENT_TOKEN");
        std::env::remove_var("AGENTMUX_AGENT_ID");
    }

    #[test]
    fn only_a_one_is_the_container_hint() {
        assert!(super::is_container_hint(Some("1")));
        assert!(!super::is_container_hint(None));
        assert!(!super::is_container_hint(Some("0")));
        assert!(!super::is_container_hint(Some("")));
    }

    #[test]
    fn keys_are_on_their_way_only_for_a_moment_after_a_fetch_started_with_nothing_held() {
        use std::time::Duration;
        assert!(super::fetch_pending(false, Some(Duration::from_millis(500))));
        assert!(!super::fetch_pending(true, Some(Duration::from_millis(500))), "a held copy is not on its way");
        assert!(!super::fetch_pending(false, None), "no fetch was tried: this srv serves none");
        assert!(!super::fetch_pending(false, Some(Duration::from_secs(30))), "an old attempt that left nothing failed");
    }

    use super::*;

    /// [7; 32] and [1; 32], base64.
    const FETCHED_B64: &str = "BwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwc=";
    const ENV_B64: &str = "AQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQE=";

    use super::ENV_LOCK as LOCK;

    fn with_env<T>(agent_id: &str, env_key: Option<&str>, f: impl FnOnce() -> T) -> T {
        let _guard = LOCK.lock().unwrap_or_else(|e| e.into_inner());
        std::env::set_var("AGENTMUX_AGENT_ID", agent_id);
        match env_key {
            Some(k) => std::env::set_var("AGENTMUX_JEKT_KEY", k),
            None => std::env::remove_var("AGENTMUX_JEKT_KEY"),
        }
        let out = f();
        clear_for_test();
        std::env::remove_var("AGENTMUX_JEKT_KEY");
        out
    }

    #[test]
    fn a_fetched_key_for_exactly_this_name_wins_over_the_env_copy() {
        let fetched = [7u8; 32];
        let key = with_env("aria", Some(ENV_B64), || {
            set_for_test("aria", Some(FETCHED_B64));
            jekt_key()
        });
        assert_eq!(key.as_deref(), Some(&fetched[..]));
    }

    #[test]
    fn a_key_served_for_another_name_is_not_used() {
        // This agent signs as "aria" but its row's slug is "aria-2": the
        // served key is aria-2's, and srv checks "aria" against aria's.
        let env = [1u8; 32];
        let key = with_env("aria", Some(ENV_B64), || {
            set_for_test("aria-2", Some(FETCHED_B64));
            jekt_key()
        });
        assert_eq!(key.as_deref(), Some(&env[..]));
    }

    #[test]
    fn nothing_fetched_means_the_env_key_as_before() {
        let env = [1u8; 32];
        assert_eq!(with_env("aria", Some(ENV_B64), jekt_key).as_deref(), Some(&env[..]));
        assert_eq!(with_env("aria", None, jekt_key), None);
    }

    #[test]
    fn a_copy_is_good_until_its_key_expires_then_refetched() {
        let cached = |expires: Option<i64>| Cached {
            keys: Wire { slug: "aria".into(), jekt_key_expires_at: expires, ..Default::default() },
            fetched_at: Instant::now(),
        };
        assert!(still_good(&cached(Some(1_000)), 999));
        assert!(!still_good(&cached(Some(1_000)), 1_000), "expired: srv may rotate it now");
        assert!(still_good(&cached(None), 1_000_000), "no expiry served: the five minute clock");
    }

    #[test]
    fn the_v2_signer_is_only_ever_the_fetched_uid_key() {
        let _guard = LOCK.lock().unwrap_or_else(|e| e.into_inner());
        clear_for_test();
        assert!(
            uid_signer().is_none(),
            "no fetch: no v2, whatever the env holds"
        );
        let set = |uid: &str, key: Option<&str>| {
            *CACHE.lock().unwrap_or_else(|e| e.into_inner()) = Some(Cached {
                keys: Wire {
                    slug: "aria".into(),
                    uid: uid.into(),
                    uid_lan_key: key.map(str::to_string),
                    ..Default::default()
                },
                fetched_at: Instant::now(),
            });
        };
        set("uid-1", Some(FETCHED_B64));
        assert_eq!(uid_signer(), Some(("uid-1".to_string(), vec![7u8; 32])));
        set("", Some(FETCHED_B64));
        assert!(uid_signer().is_none(), "a key with no UID to claim");
        set("uid-1", None);
        assert!(uid_signer().is_none());
        clear_for_test();
    }
}
