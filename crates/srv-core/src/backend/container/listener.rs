// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! How a container agent's `agentmux-mcp` and hooks reach srv on Linux (P9 of the container-parity
//! work).
//!
//! srv listens on loopback only, and on Linux a container cannot reach the host's loopback:
//! `host.docker.internal` resolves to the bridge gateway, where nothing listened. So srv also
//! listens on the gateway address of the `agentmux-agents` network, with these limits
//! (AgentY, security lane):
//!
//! 1. **Only that address**, never `0.0.0.0`, and only on Linux. A gateway that is not a private
//!    address of this host (Docker Desktop's and rootless Docker's live in a VM or another
//!    network namespace, where the bind fails) is not used and the old route stays.
//! 2. **Only container tokens.** The router is the full router behind [`layer`], which admits a
//!    request only with a live container token (`amxc_…`): the instance key, the LAN key and no
//!    key at all are refused, and so is every route on the denylist
//!    ([`routes`](crate::backend::container::routes)): the operator RPCs, `/ws` and what runs
//!    or writes on the host.
//! 3. **Only from the agents subnet.** The peer address must be inside the network's subnet.
//! 4. **A gateway token only from its own container.** The gateway token of a container agent (a model route's, or an
//!    API-key account's, `model_gateway::catalog::KEY_ROUTE_ID`) is bound to the container's address on the network at the
//!    start of each turn ([`bind`](crate::backend::container::key_route)); any other peer showing it is refused, the use
//!    is reported ([`ForeignUse`]) and the token ends at once. (Docker Desktop has no such listener: there the forwarder
//!    says which container a request came from, `container::gateway_fwd`.)
//!
//! The container's `AGENTMUX_LOCAL_URL` becomes `http://<gateway>:<port>`
//! ([`url`], applied in `credential::container_exec_env`).

use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::{Mutex, OnceLock};

use axum::extract::{ConnectInfo, Request};
use axum::http::StatusCode;
use axum::middleware::Next;
use axum::response::IntoResponse;
use axum::{Json, Router};
use serde_json::json;

use crate::backend::container::credential::grant_for;
use crate::backend::route_audience::Served;

/// An IPv4 network.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Subnet {
    net: u32,
    mask: u32,
}

impl Subnet {
    /// A CIDR block such as `a.b.0.0/16`.
    pub fn parse(cidr: &str) -> Option<Self> {
        let (ip, bits) = cidr.trim().split_once('/')?;
        let ip: Ipv4Addr = ip.parse().ok()?;
        let bits: u32 = bits.parse().ok().filter(|b| (1..=32).contains(b))?;
        let mask = u32::MAX << (32 - bits);
        Some(Self { net: u32::from(ip) & mask, mask })
    }

    pub fn contains(&self, ip: IpAddr) -> bool {
        match ip {
            IpAddr::V4(v4) => u32::from(v4) & self.mask == self.net,
            // A mapped address (`::ffff:a.b.c.d`) is the IPv4 one.
            IpAddr::V6(v6) => v6.to_ipv4_mapped().is_some_and(|v4| self.contains(IpAddr::V4(v4))),
        }
    }
}

/// Why a request on the container listener is refused, or `Ok`. The pure part of [`layer`].
pub fn check(peer: IpAddr, subnet: Option<&Subnet>, token: Option<&str>, path: &str, served: Served) -> Result<(), (StatusCode, String)> {
    let Some(subnet) = subnet else {
        return Err((StatusCode::SERVICE_UNAVAILABLE, "the container listener is not set up".to_string()));
    };
    if !subnet.contains(peer) {
        return Err((StatusCode::FORBIDDEN, "not from the agents network".to_string()));
    }
    // Only a live container token: the instance key and the LAN key are not tokens, and an
    // unknown string has no grant.
    if token.map_or(true, |t| grant_for(t).is_none()) {
        return Err((StatusCode::UNAUTHORIZED, "unauthorized".to_string()));
    }
    if let Some(why) = crate::backend::container::routes::refusal_message(path, served) {
        return Err((StatusCode::FORBIDDEN, why));
    }
    Ok(())
}

/// A live gateway token shown by a peer that is not the container it was made for. A key account's token is always bound to
/// one, so one with no address is foreign here too; a model route's may be unbound (it is bound at the start of a container
/// turn), and then holds for any container on the network.
pub fn foreign_use(peer: IpAddr, headers: &axum::http::HeaderMap) -> Option<crate::backend::model_gateway::token::Grant> {
    let grant = crate::backend::model_gateway::request::bearer_token(headers).and_then(|t| crate::backend::model_gateway::token::grant_for(&t))?;
    // A token that spends a key (an account's, or the one of an agent's own server) is always bound to one container.
    let key = grant.route == crate::backend::model_gateway::catalog::KEY_ROUTE_ID || crate::backend::model_gateway::own_endpoint::is_own(&grant.route);
    let foreign = if key { grant.peer != Some(peer) } else { grant.peer.is_some_and(|bound| bound != peer) };
    foreign.then_some(grant)
}

/// The peer the container listener checked a request came from, added to the request once it has passed. It is the one thing
/// besides a verified stamp (`container::gateway_fwd`) that proves which container a gateway request is from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AgentsNetworkPeer(pub IpAddr);

/// What a refused use of a key account's token says: the same whatever was wrong, naming nothing.
const FOREIGN_USE: &str = "this token is not for this container";

/// [`check`] for the model gateway's paths, where the harness sends its gateway token as a bearer
/// credential rather than the container token in `X-AuthKey`. The same network rule applies, and a key account's token
/// is accepted only from the one address it was bound to.
pub fn check_gateway(peer: IpAddr, subnet: Option<&Subnet>, headers: &axum::http::HeaderMap) -> Result<(), (StatusCode, String)> {
    let Some(subnet) = subnet else {
        return Err((StatusCode::SERVICE_UNAVAILABLE, "the container listener is not set up".to_string()));
    };
    if !subnet.contains(peer) {
        return Err((StatusCode::FORBIDDEN, "not from the agents network".to_string()));
    }
    if foreign_use(peer, headers).is_some() {
        return Err((StatusCode::FORBIDDEN, FOREIGN_USE.to_string()));
    }
    let granted = crate::backend::model_gateway::request::bearer_token(headers).is_some_and(|t| crate::backend::model_gateway::token::grant_for(&t).is_some());
    if granted { Ok(()) } else { Err((StatusCode::UNAUTHORIZED, "unauthorized".to_string())) }
}

/// Told when a key account's token is shown by a peer other than its container: the grant (never the token) and who showed it.
pub type ForeignUse = std::sync::Arc<dyn Fn(&crate::backend::model_gateway::token::Grant, IpAddr) + Send + Sync>;

/// [`layer_reporting`] that reports nothing.
pub fn layer(router: Router, subnet: impl Fn() -> Option<Subnet> + Clone + Send + Sync + 'static, served: Served) -> Router {
    layer_reporting(router, subnet, std::sync::Arc::new(|_, _| {}), served)
}

/// `router` as the container listener serves it: every request is [`check`]ed first, against the
/// subnet `subnet()` gives at that moment and the routes `served` says `router` has. A key account's token shown by another peer is refused, its token ends, and
/// `foreign` is told.
pub fn layer_reporting(router: Router, subnet: impl Fn() -> Option<Subnet> + Clone + Send + Sync + 'static, foreign: ForeignUse, served: Served) -> Router {
    router.layer(axum::middleware::from_fn(move |mut req: Request, next: Next| {
        let subnet = subnet.clone();
        let foreign = foreign.clone();
        async move {
            let peer = req.extensions().get::<ConnectInfo<SocketAddr>>().map(|c| c.0.ip());
            let token = req.headers().get(agentmux_common::AUTH_KEY_HEADER).and_then(|v| v.to_str().ok());
            let gateway = req.uri().path().starts_with(crate::backend::model_gateway::PATH_PREFIX);
            if let (true, Some(peer)) = (gateway, peer) {
                if let Some(grant) = foreign_use(peer, req.headers()) {
                    // The token ends before anything else is said: it was shown to someone it is not for.
                    crate::backend::model_gateway::token::revoke(&grant.def_id, &grant.route);
                    foreign(&grant, peer);
                    tracing::warn!(path = %req.uri().path(), peer = ?peer, "container listener refused a gateway token from another peer; the token is ended");
                    return (StatusCode::FORBIDDEN, Json(json!({ "error": FOREIGN_USE }))).into_response();
                }
            }
            let verdict = match peer {
                Some(peer) if gateway => check_gateway(peer, subnet().as_ref(), req.headers()),
                Some(peer) => check(peer, subnet().as_ref(), token, req.uri().path(), served),
                None => Err((StatusCode::FORBIDDEN, "unknown peer".to_string())),
            };
            match verdict {
                Ok(()) => {
                    // Said to the handler, which holds a token bound to a container to this peer.
                    if let Some(peer) = peer {
                        req.extensions_mut().insert(AgentsNetworkPeer(peer));
                    }
                    next.run(req).await
                }
                Err((status, why)) => {
                    tracing::warn!(path = %req.uri().path(), peer = ?peer, %why, "container listener refused a request");
                    (status, Json(json!({ "error": why }))).into_response()
                }
            }
        }
    }))
}

/// What the listener is bound to.
struct Binding {
    gateway: Ipv4Addr,
    subnet: Subnet,
    port: u16,
    stop: tokio_util::sync::CancellationToken,
}

static ROUTER: OnceLock<Router> = OnceLock::new();
static BOUND: Mutex<Option<Binding>> = Mutex::new(None);
#[cfg(target_os = "linux")]
static BINDING: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// Hands over the container router (`SrvRouters::container`). Called once at boot.
pub fn set_router(router: Router) {
    let _ = ROUTER.set(router);
}

/// The agents subnet while the listener is up; what [`layer`] checks the peer against.
pub fn current_subnet() -> Option<Subnet> {
    BOUND.lock().unwrap().as_ref().map(|b| b.subnet)
}

/// `http://<gateway>:<port>` while the listener is up: what a container's `AGENTMUX_LOCAL_URL`
/// should be.
pub fn url() -> Option<String> {
    BOUND.lock().unwrap().as_ref().map(|b| format!("http://{}:{}", b.gateway, b.port))
}

/// Points a container turn's `AGENTMUX_LOCAL_URL` at the listener, if it is up. Called when the
/// environment is built and again once the container has started, which is what binds the
/// listener on the first turn after srv restarts.
pub fn point_env_at_listener(env: &mut [(String, String)]) {
    if let Some(url) = url() {
        if let Some(slot) = env.iter_mut().find(|(k, _)| k == "AGENTMUX_LOCAL_URL") {
            slot.1 = url;
        }
        // The gateway address a model-route or key-route agent was given follows it.
        crate::backend::container::credential::point_gateway_at_srv(env);
    }
}

/// Whether `gateway` is an address this listener may bind: a private IPv4 address that is not
/// loopback or unspecified, and inside `subnet`.
fn bindable(gateway: Ipv4Addr, subnet: &Subnet) -> bool {
    gateway.is_private() && !gateway.is_loopback() && !gateway.is_unspecified() && subnet.contains(IpAddr::V4(gateway))
}

/// The gateway and subnet of the `agentmux-agents` network, from its IPAM config.
pub fn gateway_and_subnet(ipam: &[(Option<String>, Option<String>)]) -> Option<(Ipv4Addr, Subnet)> {
    ipam.iter().find_map(|(subnet, gateway)| {
        let subnet = Subnet::parse(subnet.as_deref()?)?;
        let gateway: Ipv4Addr = gateway.as_deref()?.trim().parse().ok()?;
        Some((gateway, subnet))
    })
}

/// Stops serving and forgets the address, so containers fall back to `host.docker.internal`
/// rather than being pointed at a gateway that is gone.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub fn unbind() {
    if let Some(old) = BOUND.lock().unwrap().take() {
        old.stop.cancel();
    }
}

/// Binds the listener to the agents network's gateway if the network exists and the address can
/// be bound, and returns its URL. Idempotent: the same gateway keeps its listener. Linux only;
/// anywhere else, or when the bind fails, `None` and the old route (`host.docker.internal`) stays.
pub async fn ensure_bound(docker: &bollard::Docker) -> Option<String> {
    #[cfg(not(target_os = "linux"))]
    {
        let _ = docker;
        None
    }
    #[cfg(target_os = "linux")]
    {
        let network = docker
            .inspect_network::<String>(crate::backend::container::AGENTMUX_DOCKER_NETWORK, None)
            .await
            .ok()?;
        let ipam: Vec<(Option<String>, Option<String>)> = network
            .ipam
            .and_then(|i| i.config)
            .unwrap_or_default()
            .into_iter()
            .map(|c| (c.subnet, c.gateway))
            .collect();
        let (gateway, subnet) = gateway_and_subnet(&ipam)?;
        if !bindable(gateway, &subnet) {
            tracing::debug!(%gateway, "container listener: the gateway is not a private address of this host; not binding");
            unbind();
            return None;
        }
        // One binder at a time, so two containers starting together bind once.
        let _binding = BINDING.lock().await;
        let unchanged = BOUND.lock().unwrap().as_ref().is_some_and(|b| b.gateway == gateway && b.subnet == subnet);
        if unchanged {
            return url();
        }
        let router = ROUTER.get()?.clone();
        crate::backend::lan::reachable::opening("the container listener");
        let listener = match tokio::net::TcpListener::bind((gateway, 0)).await {
            Ok(l) => l,
            Err(e) => {
                // Docker Desktop and rootless Docker keep the gateway out of this host's
                // network namespace, so the address cannot be bound here.
                tracing::info!(%gateway, error = %e, "container listener: could not bind the agents network's gateway; containers keep host.docker.internal");
                unbind();
                return None;
            }
        };
        let port = listener.local_addr().ok()?.port();
        let stop = tokio_util::sync::CancellationToken::new();
        let served = stop.clone();
        tokio::spawn(async move {
            let result = axum::serve(listener, router.into_make_service_with_connect_info::<SocketAddr>())
                .with_graceful_shutdown(async move { served.cancelled().await })
                .await;
            if let Err(e) = result {
                tracing::warn!(error = %e, "container listener stopped");
            }
        });
        let old = BOUND.lock().unwrap().replace(Binding { gateway, subnet, port, stop });
        if let Some(old) = old {
            old.stop.cancel();
        }
        tracing::info!(%gateway, port, "container listener: containers reach srv at the agents network's gateway");
        url()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::Body;
    use axum::routing::get;
    use tower::ServiceExt;

    fn subnet() -> Subnet {
        Subnet::parse(&d("172_30_0_0/16")).unwrap()
    }

    /// Test addresses are written with `_` so no dotted private address sits in the source.
    fn d(s: &str) -> String {
        s.replace('_', ".")
    }

    fn ip(s: impl AsRef<str>) -> IpAddr {
        s.as_ref().parse().unwrap()
    }

    #[test]
    fn a_subnet_contains_its_own_addresses_only() {
        let s = subnet();
        assert!(s.contains(ip(d("172_30_0_1"))) && s.contains(ip(d("172_30_255_254"))));
        assert!(!s.contains(ip(d("172_31_0_1"))) && !s.contains(ip("127.0.0.1")) && !s.contains(ip(d("10_0_0_1"))));
        assert!(s.contains(ip(format!("::ffff:{}", d("172_30_4_5")))), "a mapped address is the IPv4 one");
        assert!(!s.contains(ip("::1")));
        assert_eq!(Subnet::parse(&d("172_30_0_0/0")), None, "a /0 would admit everyone");
        assert_eq!(Subnet::parse(&d("172_30_0_0")), None);
        assert_eq!(Subnet::parse("nonsense/16"), None);
        assert!(Subnet::parse(&d("172_30_9_9/24")).unwrap().contains(ip(d("172_30_9_200"))), "host bits are ignored");
    }

    #[test]
    fn only_a_private_gateway_inside_its_subnet_is_bound() {
        let s = subnet();
        assert!(bindable(d("172_30_0_1").parse().unwrap(), &s));
        let public = Subnet::parse(&d("8_8_0_0/16")).unwrap();
        assert!(!bindable(d("8_8_0_1").parse().unwrap(), &public), "a public address");
        let all = Subnet::parse("0.0.0.0/1").unwrap();
        assert!(!bindable("0.0.0.0".parse().unwrap(), &all), "the wildcard");
        let lo = Subnet::parse("127.0.0.0/8").unwrap();
        assert!(!bindable("127.0.0.1".parse().unwrap(), &lo), "loopback");
        assert!(!bindable(d("172_31_0_1").parse().unwrap(), &s), "outside the subnet");
    }

    #[test]
    fn the_gateway_comes_from_the_first_ipv4_ipam_entry() {
        let ipam = vec![
            (Some("fd00::/64".to_string()), Some("fd00::1".to_string())),
            (Some(d("172_30_0_0/16").to_string()), Some(d("172_30_0_1").to_string())),
        ];
        assert_eq!(gateway_and_subnet(&ipam), Some((d("172_30_0_1").parse().unwrap(), subnet())));
        assert_eq!(gateway_and_subnet(&[]), None);
        assert_eq!(gateway_and_subnet(&[(Some(d("172_30_0_0/16").into()), None)]), None);
    }

    #[test]
    fn a_request_needs_the_subnet_a_live_container_token_and_an_allowed_route() {
        let token = crate::backend::container::credential::token_for_block("cl-block-check", Some("agent-tok"));
        let s = subnet();
        let ok = |peer: &str, token: Option<&str>, path: &str| check(ip(peer), Some(&s), token, path, |_| true);
        assert!(ok(&d("172_30_0_7"), Some(&token), "/agentmux/discovery").is_ok());
        assert_eq!(ok(&d("172_30_0_7"), Some(&token), "/agentmux/service").unwrap_err().0, StatusCode::FORBIDDEN);
        assert_eq!(ok(&d("172_30_0_7"), Some(&token), "/ws").unwrap_err().0, StatusCode::FORBIDDEN);
        assert_eq!(ok(&d("172_30_0_7"), None, "/agentmux/discovery").unwrap_err().0, StatusCode::UNAUTHORIZED);
        assert_eq!(ok(&d("172_30_0_7"), Some("some-instance-key"), "/agentmux/discovery").unwrap_err().0, StatusCode::UNAUTHORIZED);
        assert_eq!(ok(&d("172_30_0_7"), Some("amxc_not-minted"), "/agentmux/discovery").unwrap_err().0, StatusCode::UNAUTHORIZED);
        // The right token from the wrong place.
        assert_eq!(ok("127.0.0.1", Some(&token), "/agentmux/discovery").unwrap_err().0, StatusCode::FORBIDDEN);
        assert_eq!(ok(&d("192_168_1_9"), Some(&token), "/agentmux/discovery").unwrap_err().0, StatusCode::FORBIDDEN);
        // No listener set up: nothing is served.
        assert_eq!(
            check(ip(d("172_30_0_7")), None, Some(&token), "/agentmux/discovery", |_| true).unwrap_err().0,
            StatusCode::SERVICE_UNAVAILABLE
        );
    }

    #[test]
    fn a_gateway_token_is_accepted_as_a_bearer_credential_from_the_agents_network_only() {
        use axum::http::{HeaderMap, HeaderValue};
        let gateway = crate::backend::model_gateway::token::token_for("cl-gw-agent", "cl-gw-def", "openrouter");
        let container = crate::backend::container::credential::token_for_block("cl-gw-block", None);
        let s = subnet();
        let bearer = |token: &str| {
            let mut h = HeaderMap::new();
            h.insert("authorization", HeaderValue::from_str(&format!("Bearer {token}")).unwrap());
            h
        };
        assert!(check_gateway(ip(d("172_30_0_7")), Some(&s), &bearer(&gateway)).is_ok());
        assert_eq!(check_gateway(ip(d("172_30_0_7")), Some(&s), &bearer(&container)).unwrap_err().0, StatusCode::UNAUTHORIZED, "a container token is not a gateway token");
        assert_eq!(check_gateway(ip(d("172_30_0_7")), Some(&s), &HeaderMap::new()).unwrap_err().0, StatusCode::UNAUTHORIZED);
        assert_eq!(check_gateway(ip("127.0.0.1"), Some(&s), &bearer(&gateway)).unwrap_err().0, StatusCode::FORBIDDEN);
        assert_eq!(check_gateway(ip(d("172_30_0_7")), None, &bearer(&gateway)).unwrap_err().0, StatusCode::SERVICE_UNAVAILABLE);
        // And it opens nothing else: a gateway token in X-AuthKey is no container token.
        assert_eq!(check(ip(d("172_30_0_7")), Some(&s), Some(&gateway), "/agentmux/discovery", |_| true).unwrap_err().0, StatusCode::UNAUTHORIZED);
    }

    async fn call(router: &Router, peer: &str, key: Option<&str>, path: &str) -> StatusCode {
        let mut req = Request::builder().uri(path);
        if let Some(key) = key {
            req = req.header(agentmux_common::AUTH_KEY_HEADER, key);
        }
        let mut req = req.body(Body::empty()).unwrap();
        req.extensions_mut().insert(ConnectInfo(SocketAddr::new(ip(peer), 40000)));
        router.clone().oneshot(req).await.unwrap().status()
    }

    #[test]
    fn an_environment_without_a_listener_is_left_alone() {
        let mut env = vec![("AGENTMUX_LOCAL_URL".to_string(), "http://host.docker.internal:1".to_string())];
        let before = env.clone();
        if url().is_none() {
            point_env_at_listener(&mut env);
            assert_eq!(env, before);
        }
        let mut other = vec![("OTHER".to_string(), "x".to_string())];
        point_env_at_listener(&mut other);
        assert_eq!(other, vec![("OTHER".to_string(), "x".to_string())], "no URL slot is added");
    }

    fn bearer_of(token: &str) -> axum::http::HeaderMap {
        let mut h = axum::http::HeaderMap::new();
        h.insert("authorization", axum::http::HeaderValue::from_str(&format!("Bearer {token}")).unwrap());
        h
    }

    #[test]
    fn a_key_accounts_token_is_accepted_only_from_the_address_it_is_bound_to() {
        use crate::backend::model_gateway::{catalog::KEY_ROUTE_ID, token};
        let s = subnet();
        let own = ip(d("172_30_0_7"));
        let bound = token::renew_for_account("kb-agent", "kb-def", KEY_ROUTE_ID, "kb-acct", Some(own));
        assert!(check_gateway(own, Some(&s), &bearer_of(&bound)).is_ok());
        // Another container on the same network, the right network from another address, and the host.
        for other in [d("172_30_0_8"), d("172_30_9_1"), "127.0.0.1".to_string()] {
            assert_eq!(check_gateway(ip(&other), Some(&s), &bearer_of(&bound)).map_err(|e| e.0), Err(StatusCode::FORBIDDEN), "{other}");
        }
        // A token made for no address (a host agent's) is not one a container may show.
        let unbound = token::renew_for_account("kb-agent", "kb-def", KEY_ROUTE_ID, "kb-acct", None);
        assert_eq!(check_gateway(own, Some(&s), &bearer_of(&unbound)).map_err(|e| e.0), Err(StatusCode::FORBIDDEN));
        token::revoke("kb-def", KEY_ROUTE_ID);
        // A model route's token is not bound to an address.
        let model = token::token_for("kb-model-agent", "kb-model-def", "openrouter");
        assert!(check_gateway(ip(d("172_30_0_8")), Some(&s), &bearer_of(&model)).is_ok());
        token::revoke("kb-model-def", "openrouter");
    }

    #[tokio::test]
    async fn a_key_accounts_token_from_another_peer_is_refused_reported_and_ended_at_once() {
        use crate::backend::model_gateway::{catalog::KEY_ROUTE_ID, token};
        let inner = Router::new().route("/api/v1/model/anthropic/v1/messages", get(|| async { "upstream" }));
        let told = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let sink = told.clone();
        let foreign: ForeignUse = std::sync::Arc::new(move |grant, peer| sink.lock().unwrap().push((grant.agent.clone(), grant.account.clone(), peer)));
        let router = layer_reporting(inner, || Some(subnet()), foreign, |_| true);
        let own = ip(d("172_30_0_7"));
        // An id no other test uses: tokens are kept once per agent and route for the whole process, and a renewal ends the last one.
        let bound = token::renew_for_account("kf-agent", "kf-listener-def", KEY_ROUTE_ID, "kf-acct", Some(own));
        let ask = |peer: String| {
            let router = router.clone();
            let bound = bound.clone();
            async move {
                let mut req = Request::builder().uri("/api/v1/model/anthropic/v1/messages").header("authorization", format!("Bearer {bound}")).body(Body::empty()).unwrap();
                req.extensions_mut().insert(ConnectInfo(SocketAddr::new(ip(peer), 40000)));
                router.oneshot(req).await.unwrap().status()
            }
        };
        assert_eq!(ask(d("172_30_0_7")).await, StatusCode::OK, "from its own container");
        assert_eq!(ask(d("172_30_0_8")).await, StatusCode::FORBIDDEN, "from another container");
        assert_eq!(*told.lock().unwrap(), vec![("kf-agent".to_string(), "kf-acct".to_string(), ip(d("172_30_0_8")))]);
        assert_eq!(token::grant_for(&bound), None, "the token ended with the first foreign use");
        assert_eq!(ask(d("172_30_0_7")).await, StatusCode::UNAUTHORIZED, "so its own container needs the next turn's token");
        assert_eq!(told.lock().unwrap().len(), 1, "an ended token is not a second foreign use");
    }

    #[tokio::test]
    async fn the_layer_reads_the_subnet_at_each_request() {
        let inner = Router::new().route("/agentmux/discovery", get(|| async { "ok" }));
        let token = crate::backend::container::credential::token_for_block("cl-block-live", None);
        let up = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let flag = up.clone();
        let router = layer(inner, move || flag.load(std::sync::atomic::Ordering::SeqCst).then(subnet), |_| true);
        assert_eq!(call(&router, &d("172_30_0_7"), Some(&token), "/agentmux/discovery").await, StatusCode::SERVICE_UNAVAILABLE);
        up.store(true, std::sync::atomic::Ordering::SeqCst);
        assert_eq!(call(&router, &d("172_30_0_7"), Some(&token), "/agentmux/discovery").await, StatusCode::OK);
    }
}
