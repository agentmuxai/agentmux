// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The person's own model servers as gateway routes.
//!
//! A server is `{ name, url }` in the setting [`SETTING`], which only the person writes
//! (`settings_consent::PERSON_ONLY`): an agent may propose one, never add or change one, because the address is a way for an
//! agent to reach another device through srv. The route is `local-<name>`: no key, every model counted at no price, and the
//! models are what the server lists, read by [`super::local_server_read`] and kept here. Only an address on this computer
//! or on a private network is ever called, never a link-local one (cloud metadata) and never srv's own port, and a name is
//! looked at again when it is connected to ([`name_problem`] and [`Pinned`]).

use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use serde_json::Value;

use super::catalog::{Model, Protocol, Route};
use super::own_endpoint;

/// The setting that holds the person's servers: a list of `{"name": "...", "url": "http://..."}`.
pub const SETTING: &str = "model:local_servers";
/// What every local route's id starts with. No other route has this start, so a name can never be a catalog route's.
pub const ID_PREFIX: &str = "local-";
/// The most servers kept and the most models one server contributes.
const MAX_SERVERS: usize = 8;
pub const MAX_MODELS: usize = 50;
/// The window assumed for a model the server does not report one for. A smaller one is told to the harness, which compacts
/// early; a larger one would truncate silently, so the guess is a low one.
pub const DEFAULT_CONTEXT: u32 = 32_768;

/// One server the person added.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Server {
    pub name: String,
    pub url: String,
}

/// A model as the server lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Listed {
    pub id: String,
    pub context: u32,
    pub images: bool,
    pub thinking: bool,
}

/// What one read of a server found: its models, and the protocols it answers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Read {
    pub models: Vec<Listed>,
    pub protocols: Vec<Protocol>,
}

/// Every protocol: what a server is taken to answer until it is probed.
pub const ALL_PROTOCOLS: [Protocol; 3] = [Protocol::Messages, Protocol::ChatCompletions, Protocol::Responses];

/// The fixed list for a set of protocols, in the order of [`ALL_PROTOCOLS`]: routes hold `&'static` lists.
fn protocol_list(found: &[Protocol]) -> &'static [Protocol] {
    const M: Protocol = Protocol::Messages;
    const C: Protocol = Protocol::ChatCompletions;
    const R: Protocol = Protocol::Responses;
    match (found.contains(&M), found.contains(&C), found.contains(&R)) {
        (true, true, true) => &[M, C, R],
        (true, true, false) => &[M, C],
        (true, false, true) => &[M, R],
        (false, true, true) => &[C, R],
        (true, false, false) => &[M],
        (false, true, false) => &[C],
        (false, false, true) => &[R],
        (false, false, false) => &[],
    }
}

const NO_MODELS: &[Model] = &[];

struct Live {
    listed: Vec<Listed>,
    protocols: &'static [Protocol],
    models: &'static [Model],
    reachable: bool,
    read_at: Option<Instant>,
}

#[derive(Default)]
struct Registry {
    servers: Vec<Server>,
    live: HashMap<String, Live>,
    routes: HashMap<String, &'static Route>,
}

fn registry() -> &'static Mutex<Registry> {
    static REGISTRY: OnceLock<Mutex<Registry>> = OnceLock::new();
    REGISTRY.get_or_init(Default::default)
}

fn leak(s: String) -> &'static str {
    Box::leak(s.into_boxed_str())
}

/// Whether `route` is one of the person's local servers.
pub fn is_local(route: &str) -> bool {
    route.starts_with(ID_PREFIX)
}

/// Why `name` is not a server name: lower-case words and digits joined by single hyphens, up to 32 characters.
pub fn name_refusal(name: &str) -> Option<&'static str> {
    let ok = !name.is_empty()
        && name.len() <= 32
        && !name.starts_with('-')
        && !name.ends_with('-')
        && !name.contains("--")
        && name.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-');
    (!ok).then_some("a server's name is lower-case letters, digits and single hyphens, up to 32 characters")
}

/// Whether `ip` is on this computer or on a private network: loopback, RFC 1918, or a unique-local IPv6 address.
fn on_private_network(ip: IpAddr) -> bool {
    match ip.to_canonical() {
        IpAddr::V4(v4) => v4.is_loopback() || v4.is_private(),
        IpAddr::V6(v6) => v6.is_loopback() || (v6.segments()[0] & 0xfe00) == 0xfc00,
    }
}

/// Why a call to `ip` at `port` is refused: it is not on this computer or a private network, it is a link-local or
/// unspecified address (cloud metadata, "this machine" by another spelling), or it is srv itself. An IPv4 address written as
/// an IPv6 one is judged as the IPv4 address it is.
pub fn ip_problem(ip: IpAddr, port: Option<u16>, own: &[String]) -> Option<&'static str> {
    let ip = ip.to_canonical();
    if let Some(why) = own_endpoint::connect_problem(ip) {
        return Some(why);
    }
    if !on_private_network(ip) {
        return Some("its address is not on this computer or a private network");
    }
    own_endpoint::ip_problem(ip, port, own)
}

/// Why a server at `base_url` is not called, judged on what is written: an address that is not a plain web address, or a
/// literal address [`ip_problem`] refuses. A name other than `localhost` is judged when it is looked up ([`name_problem`]).
pub fn address_problem(base_url: &str, own: &[String]) -> Option<&'static str> {
    let Ok(url) = url::Url::parse(base_url.trim()) else { return Some("its address is not a web address") };
    if !matches!(url.scheme(), "http" | "https") {
        return Some("its address must be http or https");
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Some("its address has a user name or password in it");
    }
    if url.query().is_some() || url.fragment().is_some() {
        return Some("its address has a query or a fragment in it");
    }
    let port = url.port_or_known_default();
    match url.host() {
        None => Some("its address names no host"),
        Some(url::Host::Ipv4(ip)) => ip_problem(IpAddr::V4(ip), port, own),
        Some(url::Host::Ipv6(ip)) => ip_problem(IpAddr::V6(ip), port, own),
        Some(url::Host::Domain(name)) => {
            let name = name.trim_end_matches('.').to_ascii_lowercase();
            (name == "localhost" || name.ends_with(".localhost")).then(|| ip_problem(IpAddr::from([127, 0, 0, 1]), port, own)).flatten()
        }
    }
}

/// The addresses a name was looked up as just before a call, by lower-case name: what the connection then uses, so a name
/// that answers differently between the check and the connection is not called at the new address.
fn pins() -> &'static Mutex<HashMap<String, Vec<IpAddr>>> {
    static PINS: OnceLock<Mutex<HashMap<String, Vec<IpAddr>>>> = OnceLock::new();
    PINS.get_or_init(Default::default)
}

/// Looks up the name in `base_url` (when its host is a name) and judges every address it has, with the port that will be
/// called: one that [`ip_problem`] refuses refuses the whole name. When all are fine they are kept for the connection
/// ([`Pinned`]). `None` for an address written as numbers, which [`address_problem`] judged.
pub async fn name_problem(base_url: &str, own: &[String]) -> Option<&'static str> {
    let (name, port) = own_endpoint::domain_of(base_url)?;
    let Ok(found) = tokio::net::lookup_host((name.as_str(), port)).await else { return Some("its name does not resolve") };
    let ips: Vec<IpAddr> = found.map(|a| a.ip()).collect();
    if ips.is_empty() {
        return Some("its name does not resolve");
    }
    if let Some(why) = ips.iter().find_map(|ip| ip_problem(*ip, Some(port), own)) {
        return Some(why);
    }
    pins().lock().unwrap().insert(name.trim_end_matches('.').to_ascii_lowercase(), ips);
    None
}

/// The resolver of the gateway's client for these servers: a name is connected to only at the addresses [`name_problem`] just
/// judged, and never looked up again by the client, so nothing it is told later can send the call elsewhere.
pub struct Pinned;

impl reqwest::dns::Resolve for Pinned {
    fn resolve(&self, name: reqwest::dns::Name) -> reqwest::dns::Resolving {
        let found = pins().lock().unwrap().get(&name.as_str().trim_end_matches('.').to_ascii_lowercase()).cloned();
        Box::pin(pinned(found))
    }
}

async fn pinned(found: Option<Vec<IpAddr>>) -> Result<reqwest::dns::Addrs, Box<dyn std::error::Error + Send + Sync>> {
    let ips = found.ok_or("a name is called only after it was judged")?;
    Ok(Box::new(ips.into_iter().map(|ip| std::net::SocketAddr::new(ip, 0))))
}

/// The client for these servers: never through a proxy, no redirect followed, names resolved by [`Pinned`]; connecting is
/// bounded and so is each wait for the next chunk, with no limit on the whole answer.
pub fn client() -> &'static reqwest::Client {
    static CLIENT: OnceLock<reqwest::Client> = OnceLock::new();
    CLIENT.get_or_init(|| {
        crate::http_client::local_client_with(|b| {
            b.redirect(reqwest::redirect::Policy::none())
                .dns_resolver(Arc::new(Pinned))
                .connect_timeout(Duration::from_secs(15))
                .read_timeout(Duration::from_secs(300))
        })
    })
}

/// The servers the setting names that may be called, at most [`MAX_SERVERS`], the first of a name kept. One that may not
/// is left out and said in the log, with its name and why, never its address.
pub fn servers_in(settings: &HashMap<String, Value>) -> Vec<Server> {
    let own = own_endpoint::srv_addresses();
    let mut out: Vec<Server> = Vec::new();
    for entry in settings.get(SETTING).and_then(Value::as_array).into_iter().flatten() {
        let (Some(name), Some(url)) = (entry.get("name").and_then(Value::as_str), entry.get("url").and_then(Value::as_str)) else {
            tracing::warn!(setting = SETTING, "model gateway: a local server needs a name and a url; left out");
            continue;
        };
        let (name, url) = (name.trim(), url.trim());
        if let Some(why) = name_refusal(name).or_else(|| address_problem(url, &own)) {
            tracing::warn!(setting = SETTING, server = name, "model gateway: a local server is left out: {why}");
        } else if out.iter().all(|s| s.name != name) && out.len() < MAX_SERVERS {
            out.push(Server { name: name.to_string(), url: url.to_string() });
        }
    }
    out
}

fn model_of(listed: &Listed) -> Model {
    let id = leak(listed.id.clone());
    Model { id, label: id, context: listed.context, tools: true, thinking: listed.thinking, images: listed.images, price_in: 0.0, price_out: 0.0, price_cache_read: 0.0 }
}

fn build(server: &Server, models: &'static [Model], protocols: &'static [Protocol]) -> &'static Route {
    Box::leak(Box::new(Route {
        id: leak(format!("{ID_PREFIX}{}", server.name)),
        label: leak(format!("{} (local server)", server.name)),
        protocols,
        base_url: leak(server.url.trim_end_matches('/').to_string()),
        key_label: "",
        models,
        default_model: models.first().map_or("", |m| m.id),
    }))
}

/// Makes `servers` the ones there are. A server whose address changed starts again with no models until it is read; one
/// that is gone is forgotten.
pub fn set_servers(servers: Vec<Server>) {
    let mut reg = registry().lock().unwrap();
    let before = std::mem::take(&mut reg.servers);
    reg.live.retain(|name, _| servers.iter().any(|s| &s.name == name && before.iter().any(|b| b.name == s.name && b.url == s.url)));
    reg.routes.retain(|name, _| servers.iter().any(|s| &s.name == name));
    for server in &servers {
        let (models, protocols) = match reg.live.get(&server.name) {
            Some(l) => (l.models, l.protocols),
            None => (NO_MODELS, protocol_list(&ALL_PROTOCOLS)),
        };
        let unchanged = reg.routes.get(&server.name).is_some_and(|r| r.base_url == server.url.trim_end_matches('/') && std::ptr::eq(r.models, models) && r.protocols == protocols);
        if !unchanged {
            let route = build(server, models, protocols);
            reg.routes.insert(server.name.clone(), route);
        }
    }
    reg.servers = servers;
}

/// Called with every settings change and at the watcher's turns: the servers the setting names now. Acts only when what the
/// setting names has changed since the last call, so a settings write that does not touch it leaves the servers as they are.
pub fn settings_changed(settings: &HashMap<String, Value>) {
    static NAMED: Mutex<Vec<Server>> = Mutex::new(Vec::new());
    let servers = servers_in(settings);
    {
        let mut named = NAMED.lock().unwrap();
        if *named == servers {
            return;
        }
        named.clone_from(&servers);
    }
    set_servers(servers);
}

/// Keeps what a read of `name`'s server found, taking it to answer every protocol. A read that failed leaves the models it
/// had, and says the server is not reachable.
pub fn record_read(name: &str, read: Result<Vec<Listed>, String>) {
    record(name, read.map(|models| Read { models, protocols: ALL_PROTOCOLS.to_vec() }));
}

/// Keeps what a read of `name`'s server found: its models and the protocols it answers, so the route is offered only to
/// harnesses that speak one of them. A read that failed leaves what it had, and says the server is not reachable.
pub fn record(name: &str, read: Result<Read, String>) {
    let mut reg = registry().lock().unwrap();
    let Some(server) = reg.servers.iter().find(|s| s.name == name).cloned() else { return };
    let now = Some(Instant::now());
    let live = reg.live.entry(name.to_string()).or_insert(Live { listed: Vec::new(), protocols: protocol_list(&ALL_PROTOCOLS), models: NO_MODELS, reachable: false, read_at: None });
    live.read_at = now;
    match read {
        Err(_) => live.reachable = false,
        Ok(read) => {
            live.reachable = true;
            let protocols = protocol_list(&read.protocols);
            if live.listed != read.models || live.protocols != protocols {
                let models: Vec<Model> = read.models.iter().map(model_of).collect();
                live.models = Box::leak(models.into_boxed_slice());
                live.listed = read.models;
                live.protocols = protocols;
                let route = build(&server, live.models, live.protocols);
                reg.routes.insert(name.to_string(), route);
            }
        }
    }
}

/// The local route with this id.
pub fn route(id: &str) -> Option<&'static Route> {
    let name = id.strip_prefix(ID_PREFIX)?;
    registry().lock().unwrap().routes.get(name).copied()
}

/// Every local route, in the order the servers were written.
pub fn routes() -> Vec<&'static Route> {
    let reg = registry().lock().unwrap();
    reg.servers.iter().filter_map(|s| reg.routes.get(&s.name).copied()).collect()
}

/// The server a local route id names.
pub fn server_of(id: &str) -> Option<Server> {
    let name = id.strip_prefix(ID_PREFIX)?;
    registry().lock().unwrap().servers.iter().find(|s| s.name == name).cloned()
}

/// Whether the last read of the route's server found it: `None` when it has not been read yet.
pub fn reachable(id: &str) -> Option<bool> {
    let name = id.strip_prefix(ID_PREFIX)?;
    registry().lock().unwrap().live.get(name).map(|l| l.reachable)
}

/// The servers not read within `max_age` (or never).
pub fn stale(max_age: Duration) -> Vec<Server> {
    let reg = registry().lock().unwrap();
    let fresh = |name: &str| reg.live.get(name).and_then(|l| l.read_at).is_some_and(|at| at.elapsed() < max_age);
    reg.servers.iter().filter(|s| !fresh(&s.name)).cloned().collect()
}

#[cfg(test)]
#[path = "local_server_tests.rs"]
mod tests;
