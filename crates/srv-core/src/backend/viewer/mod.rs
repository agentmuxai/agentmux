// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The viewer: a read-only window onto this channel's agents for a paired
//! device (agentmux-mobile's SPEC_AGENT_STATUS_AND_LIVE_PANE_FEED_2026_10_07
//! §4, §5, §13.2, §13.3).
//!
//! What it adds next to the LAN routes, and why each part exists:
//! - a credential that is not public: a per-device viewer token, handed out
//!   once against a pairing code shown on this screen, stored hashed, and
//!   revocable (`pairing`, `storage::viewer_devices`). Never the `lan_key`
//!   (anyone on the network has it) and never the instance `auth_key`.
//! - encryption on the wire: the viewer routes are served only on a TLS
//!   listener whose self-signed certificate the device pins by the
//!   fingerprint in the QR (`cert`). The listener follows LAN discovery like
//!   the other LAN listeners (`lan::listeners`), on its own port of the LAN
//!   port range.
//! - the feed itself: an agent's transcript, a bounded snapshot then live
//!   appends (`feed`, the route in `server::http_viewer`), with what a device
//!   is never shown from it taken out on the host (`filter`).

pub mod audit;
pub mod away;
pub mod away_check;
pub mod away_computer;
pub mod away_grant;
pub mod away_proof;
pub mod away_seal;
pub mod cert;
pub mod client;
pub mod feed;
pub mod filter;
pub mod origin;
pub mod pairing;
pub mod panes;
pub mod sends;
pub mod signing;
pub mod terminal;

use std::collections::HashMap;
use std::net::IpAddr;
use std::path::PathBuf;
use std::sync::atomic::{AtomicI64, AtomicU16, Ordering};
use std::sync::{Arc, OnceLock};

use tokio_util::sync::CancellationToken;

/// Open feeds one device may hold; the next gets 503.
pub const MAX_FEEDS_PER_DEVICE: usize = 4;
/// Open feeds this srv serves in all; the next gets 503.
pub const MAX_FEEDS: usize = 16;
/// A device's `last_seen_ms` is written at most this often.
pub const LAST_SEEN_EVERY_MS: i64 = 60_000;

/// Why a feed was refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FeedRefused {
    PerDevice,
    Total,
    /// The host's person stopped this device's viewing ([`ViewerService::stop_viewing`]).
    Stopped,
}

/// One open feed: its lease's id, the token that ends it, and, for an agent's feed, the agent and when it opened.
struct OpenFeed {
    id: u64,
    token: CancellationToken,
    agent: Option<(String, i64)>,
}

/// Called when who watches which agent, or who sent one a message, changes (srv publishes `ViewerWatchingChanged`).
pub type WatchingHook = Arc<dyn Fn() + Send + Sync>;

#[derive(Default)]
struct FeedRegistry {
    by_device: HashMap<String, Vec<OpenFeed>>,
    next_id: u64,
    hook: Option<WatchingHook>,
    /// Devices whose viewing the host's person stopped: no feed opens until it is allowed again.
    stopped: std::collections::HashSet<String>,
}

impl FeedRegistry {
    fn total(&self) -> usize {
        self.by_device.values().map(Vec::len).sum()
    }
}

/// A paired device watching an agent, since its earliest feed of that agent still open opened (unix ms).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Watch {
    pub device_id: String,
    pub agent: String,
    pub since_ms: i64,
    /// When the device last sent the agent a message, if it did while this srv ran.
    pub last_sent_ms: Option<i64>,
}

/// One open feed's place under the caps. Dropping it frees the place;
/// `token` is cancelled when the device is revoked.
pub struct FeedLease {
    registry: Arc<parking_lot::Mutex<FeedRegistry>>,
    device_id: String,
    id: u64,
    pub token: CancellationToken,
    /// Run once when the feed closes (its Audit row, set by `audit::feed_opened`).
    on_close: Option<Box<dyn FnOnce() + Send + Sync>>,
}

impl FeedLease {
    /// Run `f` when this feed closes, however it ends (the device went away, it was revoked or stopped).
    pub fn on_close(mut self, f: impl FnOnce() + Send + Sync + 'static) -> Self {
        self.on_close = Some(Box::new(f));
        self
    }
}

impl Drop for FeedLease {
    fn drop(&mut self) {
        if let Some(f) = self.on_close.take() {
            f();
        }
        let mut reg = self.registry.lock();
        let mut watched = false;
        if let Some(list) = reg.by_device.get_mut(&self.device_id) {
            watched = list.iter().any(|f| f.id == self.id && f.agent.is_some());
            list.retain(|f| f.id != self.id);
            if list.is_empty() {
                reg.by_device.remove(&self.device_id);
            }
        }
        let hook = reg.hook.clone().filter(|_| watched);
        drop(reg);
        if let Some(hook) = hook {
            hook();
        }
    }
}

/// The port the viewer listener is advertised on, process-wide, for the UDP
/// identity replies (which have no `AppState` in hand). Installed once by
/// `bootstrap`; absent in tests.
static ADVERTISED_PORT: OnceLock<Arc<AtomicU16>> = OnceLock::new();

/// The viewer listener's port while at least one viewer listener is bound.
pub fn advertised_viewer_port() -> Option<u16> {
    ADVERTISED_PORT.get().map(|p| p.load(Ordering::Relaxed)).filter(|p| *p != 0)
}

pub struct ViewerService {
    /// Where the certificate is kept; `None` keeps it in memory only.
    data_dir: Option<PathBuf>,
    tls: parking_lot::Mutex<Option<Arc<cert::ViewerTls>>>,
    pub pairing: pairing::Pairing,
    /// The challenges my computers sign to connect with no code.
    pub challenges: parking_lot::Mutex<pairing::Challenges>,
    /// Why a computer of mine that is ticked could not be told so, by its install id: `too_old` or `unreached`.
    pub offer_trouble: parking_lot::Mutex<HashMap<String, &'static str>>,
    /// When a computer of mine that is ticked was last offered to again because it asked, by its install id.
    pub asked_again: parking_lot::Mutex<HashMap<String, std::time::Instant>>,
    /// For a computer of mine whose offer this one could not connect to at the last try: the port it offered.
    pub connect_trouble: parking_lot::Mutex<HashMap<String, u16>>,
    /// How often Fleet asked the account about announced computers this minute: when the minute began, and the count for
    /// each announcing address.
    pub announced_asks: parking_lot::Mutex<(Option<std::time::Instant>, HashMap<String, u32>)>,
    pub hub: Arc<feed::FeedHub>,
    feeds: Arc<parking_lot::Mutex<FeedRegistry>>,
    max_per_device: usize,
    max_total: usize,
    /// 0 while no viewer listener is bound.
    advertised_port: Arc<AtomicU16>,
    /// The addresses viewer listeners are bound on, for the QR's `host`.
    bound: parking_lot::Mutex<Vec<IpAddr>>,
    /// The viewer port, held on loopback (bound, never listening) from the
    /// first time the listener comes up until exit, so another instance on
    /// this host never takes it from the range and the port a device saw
    /// stays ours across LAN off/on.
    reservation: parking_lot::Mutex<Option<(u16, socket2::Socket)>>,
    /// When each device's `last_seen_ms` was last written.
    last_seen_written: parking_lot::Mutex<HashMap<String, i64>>,
    /// What each device sent lately: its rate limit and `message_id`s.
    pub sends: parking_lot::Mutex<sends::SendLedger>,
    /// The nonces of computers' signed feed opens seen lately (`signing::NonceLog`).
    pub nonces: parking_lot::Mutex<signing::NonceLog>,
    /// When each device last sent each agent a message: `(device, agent)` -> unix ms.
    sent_to: parking_lot::Mutex<HashMap<(String, String), i64>>,
    /// The grants AgentMux Away has used lately (see [`away`]).
    away_seen: parking_lot::Mutex<away::SeenGrants>,
    /// When this viewer service started (unix ms): a grant issued before it is refused (see [`away`]).
    away_since: AtomicI64,
}

impl ViewerService {
    /// A viewer whose feeds watch `broker`.
    pub fn new(data_dir: Option<PathBuf>, broker: &crate::backend::mps::Broker) -> Arc<Self> {
        Self::with_limits(data_dir, broker, Arc::new(feed::FeedHub::default()), MAX_FEEDS_PER_DEVICE, MAX_FEEDS)
    }

    pub fn with_limits(
        data_dir: Option<PathBuf>,
        broker: &crate::backend::mps::Broker,
        hub: Arc<feed::FeedHub>,
        max_per_device: usize,
        max_total: usize,
    ) -> Arc<Self> {
        hub.install(broker);
        Arc::new(Self {
            data_dir,
            tls: parking_lot::Mutex::new(None),
            pairing: pairing::Pairing::new(),
            challenges: Default::default(),
            offer_trouble: Default::default(),
            asked_again: Default::default(),
            connect_trouble: Default::default(),
            announced_asks: Default::default(),
            hub,
            feeds: Arc::new(parking_lot::Mutex::new(FeedRegistry::default())),
            max_per_device,
            max_total,
            advertised_port: Arc::new(AtomicU16::new(0)),
            bound: parking_lot::Mutex::new(Vec::new()),
            reservation: parking_lot::Mutex::new(None),
            last_seen_written: parking_lot::Mutex::new(HashMap::new()),
            sends: parking_lot::Mutex::new(sends::SendLedger::default()),
            nonces: parking_lot::Mutex::new(signing::NonceLog::default()),
            sent_to: parking_lot::Mutex::new(HashMap::new()),
            away_seen: parking_lot::Mutex::new(away::SeenGrants::default()),
            away_since: AtomicI64::new(agentmux_common::time::now_ms()),
        })
    }

    /// Make this the process's viewer: its port is the advertised one (`advertised_viewer_port`), and a change of
    /// who watches which agent is published on `broker` (`ViewerWatchingChanged`), for the window's "being viewed"
    /// strip and chip.
    pub fn install_global(&self, broker: Arc<crate::backend::mps::Broker>) {
        let _ = ADVERTISED_PORT.set(Arc::clone(&self.advertised_port));
        self.install_away();
        self.set_watching_hook(Arc::new(move || {
            broker.publish_event::<crate::backend::mps_events::ViewerWatchingChanged>(&(), vec![], 0);
        }));
    }

    /// The handle the fleet feed reads `viewer_port` from.
    pub fn advertised_port_handle(&self) -> Arc<AtomicU16> {
        Arc::clone(&self.advertised_port)
    }

    pub fn advertised_port(&self) -> Option<u16> {
        Some(self.advertised_port.load(Ordering::Relaxed)).filter(|p| *p != 0)
    }

    /// The certificate, made and kept on first need.
    pub fn tls(&self) -> Result<Arc<cert::ViewerTls>, String> {
        let mut slot = self.tls.lock();
        if let Some(tls) = slot.as_ref() {
            return Ok(Arc::clone(tls));
        }
        let tls = Arc::new(match &self.data_dir {
            Some(dir) => cert::load_or_create(dir)?,
            None => return Err("the viewer has no data directory for its certificate".to_string()),
        });
        *slot = Some(Arc::clone(&tls));
        Ok(tls)
    }

    /// The viewer port: the one already held, else the first port of
    /// `candidates` free on loopback, now held. `None` when none is free.
    pub fn reserve_port(&self, candidates: impl IntoIterator<Item = u16>) -> Option<u16> {
        let mut slot = self.reservation.lock();
        if let Some((port, _)) = slot.as_ref() {
            return Some(*port);
        }
        for port in candidates {
            let Ok(socket) = socket2::Socket::new(socket2::Domain::IPV4, socket2::Type::STREAM, None) else {
                continue;
            };
            let addr = std::net::SocketAddr::from(([127, 0, 0, 1], port));
            if socket.bind(&addr.into()).is_ok() {
                *slot = Some((port, socket));
                return Some(port);
            }
        }
        None
    }

    /// Record which addresses viewer listeners are bound on, and advertise
    /// the port while there is at least one.
    pub fn set_bound(&self, addrs: Vec<IpAddr>, port: u16) {
        let up = !addrs.is_empty();
        *self.bound.lock() = addrs;
        self.advertised_port.store(if up { port } else { 0 }, Ordering::Relaxed);
    }

    /// The IPv4 address the QR names: the primary outbound one when a viewer
    /// listener is bound there, else the first bound IPv4 address.
    pub fn pair_host(&self) -> Option<IpAddr> {
        let bound = self.bound.lock().clone();
        let primary = crate::backend::lan::listeners::primary_lan_ipv4();
        primary
            .filter(|p| bound.contains(p))
            .or_else(|| bound.iter().copied().find(IpAddr::is_ipv4))
    }

    /// Take a place for one more feed of `device_id`, or say why not. `agent` names the agent an agent's feed
    /// watches, so the host can show who watches it ([`Self::watching`]); a terminal's or the system figures' feed
    /// has none.
    pub fn open_feed(&self, device_id: &str, agent: Option<&str>) -> Result<FeedLease, FeedRefused> {
        let mut reg = self.feeds.lock();
        if reg.stopped.contains(device_id) {
            return Err(FeedRefused::Stopped);
        }
        if reg.total() >= self.max_total {
            return Err(FeedRefused::Total);
        }
        if reg.by_device.get(device_id).map_or(0, Vec::len) >= self.max_per_device {
            return Err(FeedRefused::PerDevice);
        }
        reg.next_id += 1;
        let id = reg.next_id;
        let token = CancellationToken::new();
        let agent = agent.map(|a| (a.to_string(), agentmux_common::time::now_ms()));
        let hook = reg.hook.clone().filter(|_| agent.is_some());
        reg.by_device.entry(device_id.to_string()).or_default().push(OpenFeed { id, token: token.clone(), agent });
        drop(reg);
        if let Some(hook) = hook {
            hook();
        }
        Ok(FeedLease { registry: Arc::clone(&self.feeds), device_id: device_id.to_string(), id, token, on_close: None })
    }

    /// Whether `device_id` has a feed open now.
    pub fn has_feed(&self, device_id: &str) -> bool {
        self.feeds.lock().by_device.get(device_id).is_some_and(|list| !list.is_empty())
    }

    /// Close every open feed of `device_id` (it was revoked, or the host's person stopped its viewing). Returns
    /// how many.
    pub fn close_device_feeds(&self, device_id: &str) -> usize {
        let reg = self.feeds.lock();
        let Some(list) = reg.by_device.get(device_id) else { return 0 };
        for feed in list {
            feed.token.cancel();
        }
        list.len()
    }

    /// The host's person stops `device_id`'s viewing: its open feeds end now and it opens none until
    /// [`Self::allow_viewing`] (or srv restarts). Its pairing and grants stay. Returns how many feeds closed.
    pub fn stop_viewing(&self, device_id: &str) -> usize {
        self.feeds.lock().stopped.insert(device_id.to_string());
        self.close_device_feeds(device_id)
    }

    /// Let a device whose viewing was stopped open feeds again.
    pub fn allow_viewing(&self, device_id: &str) {
        self.feeds.lock().stopped.remove(device_id);
    }

    /// Whether the host's person stopped `device_id`'s viewing.
    pub fn viewing_stopped(&self, device_id: &str) -> bool {
        self.feeds.lock().stopped.contains(device_id)
    }

    /// Call `hook` whenever who watches which agent, or who sent one a message, changes.
    pub fn set_watching_hook(&self, hook: WatchingHook) {
        self.feeds.lock().hook = Some(hook);
    }

    /// Record that `device_id` sent `agent` a message at `now_ms`: it is driving the agent.
    pub fn note_sent(&self, device_id: &str, agent: &str, now_ms: i64) {
        self.sent_to.lock().insert((device_id.to_string(), agent.to_string()), now_ms);
        let hook = self.feeds.lock().hook.clone();
        if let Some(hook) = hook {
            hook();
        }
    }

    /// Who watches which agent now: one entry per device and agent, by device and then agent.
    pub fn watching(&self) -> Vec<Watch> {
        let mut by: std::collections::BTreeMap<(String, String), i64> = std::collections::BTreeMap::new();
        for (device_id, list) in &self.feeds.lock().by_device {
            for (agent, opened_ms) in list.iter().filter_map(|f| f.agent.as_ref()) {
                let since = by.entry((device_id.clone(), agent.clone())).or_insert(*opened_ms);
                *since = (*since).min(*opened_ms);
            }
        }
        let sent_to = self.sent_to.lock();
        by.into_iter()
            .map(|((device_id, agent), since_ms)| {
                let last_sent_ms = sent_to.get(&(device_id.clone(), agent.clone())).copied();
                Watch { device_id, agent, since_ms, last_sent_ms }
            })
            .collect()
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn open_feeds(&self) -> usize {
        self.feeds.lock().total()
    }

    /// Whether `device_id`'s `last_seen_ms` is due to be written at `now_ms`;
    /// records it when it is.
    pub fn last_seen_due(&self, device_id: &str, now_ms: i64) -> bool {
        let mut written = self.last_seen_written.lock();
        match written.get(device_id) {
            Some(at) if now_ms - at < LAST_SEEN_EVERY_MS => false,
            _ => {
                written.insert(device_id.to_string(), now_ms);
                true
            }
        }
    }

    /// Forget a revoked device's throttle entry and what it sent.
    pub fn forget_device(&self, device_id: &str) {
        self.last_seen_written.lock().remove(device_id);
        self.sends.lock().forget_device(device_id);
        self.sent_to.lock().retain(|(device, _), _| device != device_id);
        self.allow_viewing(device_id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn service(per_device: usize, total: usize) -> Arc<ViewerService> {
        let broker = crate::backend::mps::Broker::new();
        ViewerService::with_limits(None, &broker, Arc::new(feed::FeedHub::default()), per_device, total)
    }

    #[test]
    fn feeds_are_capped_per_device_and_in_all() {
        let v = service(2, 3);
        let a1 = v.open_feed("a", None).unwrap();
        let _a2 = v.open_feed("a", None).unwrap();
        assert_eq!(v.open_feed("a", None).err(), Some(FeedRefused::PerDevice));
        let _b1 = v.open_feed("b", None).unwrap();
        assert_eq!(v.open_feed("c", None).err(), Some(FeedRefused::Total));
        drop(a1);
        assert_eq!(v.open_feeds(), 2);
        assert!(v.open_feed("c", None).is_ok(), "a closed feed frees its place");
    }

    #[test]
    fn closing_a_devices_feeds_cancels_only_its_own() {
        let v = service(4, 16);
        let a1 = v.open_feed("a", None).unwrap();
        let a2 = v.open_feed("a", None).unwrap();
        let b1 = v.open_feed("b", None).unwrap();
        assert_eq!(v.close_device_feeds("a"), 2);
        assert!(a1.token.is_cancelled() && a2.token.is_cancelled());
        assert!(!b1.token.is_cancelled());
        assert_eq!(v.close_device_feeds("nobody"), 0);
    }

    #[test]
    fn who_watches_which_agent_is_listed_and_each_change_calls_the_hook() {
        let v = service(4, 16);
        let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let counted = Arc::clone(&calls);
        v.set_watching_hook(Arc::new(move || {
            counted.fetch_add(1, Ordering::SeqCst);
        }));
        let _terminal = v.open_feed("pixel", None).unwrap();
        assert!(v.watching().is_empty(), "a terminal's feed watches no agent");
        assert_eq!(calls.load(Ordering::SeqCst), 0);
        let first = v.open_feed("studio", Some("Clamk")).unwrap();
        let second = v.open_feed("studio", Some("Clamk")).unwrap();
        let _other = v.open_feed("pixel", Some("Korp")).unwrap();
        let listed = v.watching();
        assert_eq!(listed.iter().map(|w| (w.device_id.as_str(), w.agent.as_str())).collect::<Vec<_>>(), [("pixel", "Korp"), ("studio", "Clamk")]);
        assert_eq!(calls.load(Ordering::SeqCst), 3);
        v.note_sent("studio", "Clamk", 42);
        assert_eq!(v.watching()[1].last_sent_ms, Some(42));
        drop(first);
        assert_eq!(v.watching().len(), 2, "still open in its second feed");
        drop(second);
        assert_eq!(v.watching().len(), 1);
        assert_eq!(calls.load(Ordering::SeqCst), 6, "three opens, a send and two closes");
    }

    #[test]
    fn a_stopped_device_opens_no_feed_until_it_is_allowed_again_or_forgotten() {
        let v = service(4, 16);
        let open = v.open_feed("studio", Some("Clamk")).unwrap();
        assert_eq!(v.stop_viewing("studio"), 1);
        assert!(open.token.is_cancelled() && v.viewing_stopped("studio"));
        assert_eq!(v.open_feed("studio", Some("Clamk")).err(), Some(FeedRefused::Stopped));
        assert!(v.open_feed("pixel", Some("Clamk")).is_ok(), "only that device");
        v.allow_viewing("studio");
        assert!(v.open_feed("studio", Some("Clamk")).is_ok());
        v.stop_viewing("studio");
        v.forget_device("studio");
        assert!(!v.viewing_stopped("studio"), "revoking clears it");
    }

    #[test]
    fn last_seen_is_written_at_most_once_a_minute() {
        let v = service(4, 16);
        assert!(v.last_seen_due("a", 1_000));
        assert!(!v.last_seen_due("a", 1_000 + LAST_SEEN_EVERY_MS - 1));
        assert!(v.last_seen_due("b", 1_000), "per device");
        assert!(v.last_seen_due("a", 1_000 + LAST_SEEN_EVERY_MS));
    }

    #[test]
    fn the_port_is_reserved_once_and_skips_a_taken_one() {
        let taken = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let taken_port = taken.local_addr().unwrap().port();
        let free = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        let v = service(4, 16);
        assert_eq!(v.reserve_port([taken_port, free]), Some(free));
        assert!(
            std::net::TcpListener::bind(("127.0.0.1", free)).is_err(),
            "the reservation holds the port against other instances"
        );
        assert_eq!(v.reserve_port([taken_port]), Some(free), "kept, not chosen again");
    }

    #[test]
    fn the_port_is_advertised_only_while_bound() {
        let v = service(4, 16);
        assert_eq!(v.advertised_port(), None);
        v.set_bound(vec![IpAddr::from([198, 51, 100, 7])], 29702);
        assert_eq!(v.advertised_port(), Some(29702));
        assert_eq!(v.pair_host(), Some(IpAddr::from([198, 51, 100, 7])));
        v.set_bound(Vec::new(), 29702);
        assert_eq!(v.advertised_port(), None);
        assert_eq!(v.pair_host(), None);
    }

    #[test]
    fn without_a_data_directory_there_is_no_certificate() {
        assert!(service(4, 16).tls().is_err());
    }
}
