// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The viewing srv's channel for one remote agent
//! (docs/specs/SPEC_REMOTE_PANES_WATCH_AND_DRIVE_AN_AGENT_ON_ANOTHER_COMPUTER_2026_11_20.md §4, §7): one feed and one
//! [`Ring`] per (host, agent), however many panes and windows show it; the feed closes when the last one does. At
//! most [`MAX_PANES`] are open at once (D13).
//!
//! The feed reconnects by itself while the host can't be reached, resuming from where the ring stands
//! (`Last-Event-ID`); it ends, saying why, when the host refuses this computer (unpaired there, computers not
//! allowed, the agent hidden, an AgentMux too old). What changes is told to subscribers as a [`Change`]; the lines
//! themselves are read from the ring.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use parking_lot::Mutex;
use serde::Serialize;
use tokio::sync::broadcast;
use tokio_util::sync::CancellationToken;

use super::by_list;
use super::host::{self, outdated_text, Hello, Host, Refusal};
use super::ring::{Ring, SseEvent, SseParser, RING_BYTES};
use crate::backend::tower::peers::{Peer, Peers};

/// The most remote agents open at once on this computer (D13).
pub const MAX_PANES: usize = 6;
/// The lines a page of older history asks the host for (its most).
const OLDER_PAGE: u32 = 2000;
/// The longest wait between two tries to reach a host that doesn't answer.
const MAX_BACKOFF: Duration = Duration::from_secs(30);

/// How the feed stands.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum Connection {
    Connecting,
    Live,
    /// The host can't be reached now; another try follows.
    Reconnecting { why: String },
    /// The host refused, and nothing more is tried: its `reason` (`unpaired`, `computers_off`, `hidden`,
    /// `outdated`, …) and what to tell the person.
    Ended { reason: String, message: String },
    /// A computer that had let this one in by its list refuses it for now (its person blocks computers, or it can't
    /// tell that this one is still theirs): shown as reconnecting, with the words why, and tried until it says
    /// otherwise.
    OnHold { message: String },
}

/// What changed in a remote pane.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Change {
    /// The ring was replaced: it now holds `from_line..next_line`.
    Snapshot { from_line: u64, next_line: u64 },
    /// `count` lines were added from `line`.
    Append { line: u64, count: usize },
    /// The host started over (its transcript was rewritten, or the feed lost its place); a snapshot follows.
    Reset { reason: String },
    /// Older lines were read back from the host: the ring now starts at `from_line`.
    Older { from_line: u64 },
    Status(serde_json::Value),
    Pending(serde_json::Value),
    Connection(Connection),
    /// The host's `hello` answered (at each open, so again after a reconnect): whether it lets this computer send.
    Send(String),
}

/// Told every change of every pane: its computer, its agent and the change (srv publishes it to the window).
pub type OnChange = Arc<dyn Fn(&str, &str, &Change) + Send + Sync>;

/// One remote agent, as this computer shows it.
pub struct RemotePane {
    pub peer_id: String,
    pub agent: String,
    pub ring: Mutex<Ring>,
    facts: Mutex<Facts>,
    changes: broadcast::Sender<Change>,
    stop: CancellationToken,
    /// Set when a send said the agent is not there: the feed is asked for again.
    missing: tokio::sync::Notify,
    on_change: Option<OnChange>,
    address_of: Option<AddressOf>,
}

/// The latest of what the feed said about the agent.
#[derive(Debug, Clone, Default)]
pub struct Facts {
    pub provider: String,
    /// Who the agent is, as the snapshot names it.
    pub identity: serde_json::Value,
    pub status: serde_json::Value,
    pub pending: serde_json::Value,
    pub connection: Option<Connection>,
    /// Whether the host lets this computer send, as its last `hello` said: `allowed`, `off`, or empty before it answered.
    pub send: String,
    /// The host's name, when it is one of my computers that let this one in by its list: no code, so a refusal means
    /// its person ended the access, not that a pairing is to be made again.
    pub listed_host: Option<String>,
}

/// What to do after one event.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Step {
    Continue,
    /// The ring can't follow on: open the feed again for a fresh snapshot.
    Resync,
    /// The host stops showing this agent here.
    End(String),
}

impl RemotePane {
    fn new(peer_id: &str, agent: &str) -> Self {
        Self {
            peer_id: peer_id.to_string(),
            agent: agent.to_string(),
            ring: Mutex::new(Ring::new(RING_BYTES)),
            facts: Mutex::new(Facts::default()),
            changes: broadcast::channel(256).0,
            stop: CancellationToken::new(),
            missing: tokio::sync::Notify::new(),
            on_change: None,
            address_of: None,
        }
    }

    /// Reads the page of lines before the oldest held from the host, into the ring (as much as fits). How many
    /// lines were added: none when nothing older exists, or the ring is full.
    pub async fn read_older(&self, peers: &'static Peers) -> Result<usize, String> {
        let (gen, before) = {
            let ring = self.ring.lock();
            (ring.gen().to_string(), ring.from_line())
        };
        if gen.is_empty() || before == 0 {
            return Ok(0);
        }
        let host = Host::connect(peers, &self.peer_id).await?;
        let page = host.history(&self.agent, &format!("{gen}:{before}"), OLDER_PAGE).await.map_err(|r| match r {
            Refusal::Outdated { host_version } => outdated_text(&host.peer.hostname, &host_version, "show older lines"),
            r => why(&r, &host.peer.hostname),
        })?;
        let lines: Vec<String> = page["lines"].as_array().map(|a| a.iter().filter_map(|l| l.as_str().map(str::to_string)).collect()).unwrap_or_default();
        let (added, from_line) = {
            let mut ring = self.ring.lock();
            let added = ring.older(page["gen"].as_str().unwrap_or_default(), page["before"].as_u64().unwrap_or(u64::MAX), lines);
            (added, ring.from_line())
        };
        if added > 0 {
            self.tell(Change::Older { from_line });
        }
        Ok(added)
    }

    /// The host said it has no such agent (a send was refused): ask for the feed again, which says whether it is there.
    pub fn agent_missing(&self) {
        self.missing.notify_one();
    }

    /// What changes from now on. A subscriber that falls behind reads the ring again.
    pub fn subscribe(&self) -> broadcast::Receiver<Change> {
        self.changes.subscribe()
    }

    pub fn facts(&self) -> Facts {
        self.facts.lock().clone()
    }

    fn tell(&self, change: Change) {
        // A stopped pane says nothing more but how it ended: its feed may finish a step after it was stopped.
        if self.stop.is_cancelled() && !matches!(change, Change::Connection(Connection::Ended { .. })) {
            return;
        }
        if let Change::Connection(c) = &change {
            self.facts.lock().connection = Some(c.clone());
        }
        if let Some(on_change) = &self.on_change {
            on_change(&self.peer_id, &self.agent, &change);
        }
        let _ = self.changes.send(change);
    }

    /// Applies one of the host's events.
    fn apply(&self, event: &SseEvent) -> Step {
        let data: serde_json::Value = serde_json::from_str(&event.data).unwrap_or_default();
        let lines = || -> Vec<String> {
            data["lines"].as_array().map(|a| a.iter().filter_map(|l| l.as_str().map(str::to_string)).collect()).unwrap_or_default()
        };
        let gen = data["gen"].as_str().unwrap_or_default();
        match event.name.as_str() {
            "snapshot" => {
                let from_line = data["from_line"].as_u64().unwrap_or(0);
                let (from_line, next_line) = {
                    let mut ring = self.ring.lock();
                    ring.snapshot(gen, from_line, lines());
                    (ring.from_line(), ring.next_line())
                };
                {
                    let mut facts = self.facts.lock();
                    facts.provider = data["provider"].as_str().unwrap_or_default().to_string();
                    facts.identity = data["agent"].clone();
                }
                self.tell(Change::Snapshot { from_line, next_line });
                Step::Continue
            }
            "append" => {
                let line = data["line"].as_u64().unwrap_or(0);
                let appended = self.ring.lock().append(gen, line, lines());
                match appended {
                    Ok((_, 0)) => Step::Continue,
                    Ok((line, count)) => {
                        self.tell(Change::Append { line, count });
                        Step::Continue
                    }
                    Err(_) => Step::Resync,
                }
            }
            "reset" => {
                let reason = data["reason"].as_str().unwrap_or_default().to_string();
                if reason == "hidden" || reason == "gone" {
                    return Step::End(reason);
                }
                self.tell(Change::Reset { reason });
                Step::Continue
            }
            "status" => {
                self.facts.lock().status = data.clone();
                self.tell(Change::Status(data));
                Step::Continue
            }
            // The watched computer's person ticked or unticked Drive while the view is open.
            "send" => {
                let send = data["send"].as_str().unwrap_or_default().to_string();
                if self.facts.lock().send != send {
                    self.facts.lock().send = send.clone();
                    self.tell(Change::Send(send));
                }
                Step::Continue
            }
            "pending" => {
                self.facts.lock().pending = data.clone();
                self.tell(Change::Pending(data));
                Step::Continue
            }
            _ => Step::Continue,
        }
    }
}

/// This computer's install key, to ask a host that let it in by its list whether it still does.
pub type InstallKey = Arc<dyn Fn() -> Option<[u8; 32]> + Send + Sync>;

/// Where the network has a computer of mine now, by its install id.
pub type AddressOf = Arc<dyn Fn(&str) -> Vec<String> + Send + Sync>;

/// What a refused token ends the feed with when the host had let this computer in by its list (`listed_host`), once
/// the host has said it no longer does ([`host_ended_it`]). `None` for any other refusal or host.
fn access_ended(refusal: &Refusal, listed_host: Option<&str>) -> Option<Connection> {
    let host = listed_host?;
    let message = format!("Access ended by {host}: it no longer lets this computer watch it.");
    matches!(refusal, Refusal::Refused { status: 401, .. }).then(|| Connection::Ended { reason: "withdrawn".to_string(), message })
}

/// A refusal from such a host that may pass: the token stands and it says computers are not let in now.
fn on_hold(refusal: &Refusal, listed_host: Option<&str>) -> Option<Connection> {
    let host = listed_host?;
    let held = matches!(refusal, Refusal::Refused { status: 403, reason, .. } if reason == "computers_off");
    let message = format!("{host} is not letting this computer watch it now. It connects again by itself once it does.");
    held.then(|| Connection::OnHold { message })
}

/// Whether the host paired as `peer_id` says it no longer ticks this computer. `false` when it can't be asked: a token
/// it refuses may only be on its way to being replaced.
async fn host_ended_it(peers: &'static Peers, peer_id: &str, install_key: Option<&InstallKey>) -> bool {
    let peer = peers.computers().into_iter().find(|p| p.id == peer_id);
    match (peer, install_key.and_then(|key| key())) {
        (Some(peer), Some(seed)) => by_list::says_not_ticked(&peer, &seed).await,
        _ => false,
    }
}

/// What a refusal ends the feed with, or `None` when it is worth trying again. `host` is the computer's name (empty
/// when unknown).
fn ending(refusal: &Refusal, host: &str) -> Option<Connection> {
    let name = if host.is_empty() { "That computer" } else { host };
    let (reason, message) = match refusal {
        Refusal::Unreachable(_) => return None,
        Refusal::Outdated { host_version } => ("outdated".to_string(), outdated_text(host, host_version, "show its agents here")),
        Refusal::Newer { host_version } => ("newer".to_string(), host::newer_text(host, host_version)),
        Refusal::Refused { status: 401, reason, error } if reason == "forgotten" => (reason.clone(), error.clone()),
        Refusal::Refused { status: 401, .. } => ("unpaired".into(), "That computer no longer accepts this one (it was unpaired there). Pair again.".into()),
        // Only a pairing by link gets here with this: a computer let in by its list is held instead ([`on_hold`]).
        Refusal::Refused { status: 403, reason, .. } if reason == "computers_off" => (
            reason.clone(),
            format!("{name} doesn't let a computer paired by link watch its agents now. Its person can change that there in Settings \u{203a} Paired devices."),
        ),
        Refusal::Refused { status, reason, error } if *status == 403 || *status == 404 => {
            let code = if reason.is_empty() { if *status == 404 { "not_found" } else { "refused" } } else { reason };
            // A host that gave no words gets this computer's: never a banner with nothing in it.
            // "No such agent" is said in this computer's words, as a sentence.
            let message = if *status == 404 {
                closed_there(host)
            } else if !error.is_empty() {
                error.clone()
            } else {
                format!("{name} refused to show that agent.")
            };
            (code.to_string(), message)
        }
        Refusal::Refused { .. } => return None,
    };
    Some(Connection::Ended { reason, message })
}

fn why(refusal: &Refusal, host: &str) -> String {
    match refusal {
        Refusal::Unreachable(why) => why.clone(),
        Refusal::Refused { status, error, .. } => format!("{status} {error}"),
        Refusal::Outdated { host_version } => outdated_text(host, host_version, "show its agents here"),
        Refusal::Newer { host_version } => host::newer_text(host, host_version),
    }
}

/// The name of the computer paired as `peer_id` (empty when it isn't paired any more).
fn host_name(peers: &Peers, peer_id: &str) -> String {
    peers.computers().into_iter().find(|p| p.id == peer_id).map(|p| p.hostname).unwrap_or_default()
}

/// How long the watched computer goes on showing an agent that runs nowhere there, before it ends the view: long enough for a restart.
pub const GONE_GRACE: Duration = Duration::from_secs(30);

/// The words when the agent is no longer there.
fn closed_there(host: &str) -> String {
    let host = if host.is_empty() { "That computer" } else { host };
    format!("{host} doesn't show that agent any more: it was closed or hidden there.")
}

/// The words while the agent is not there and may come back: the view waits, and offers no Drive.
fn missing_for_now(host: &str) -> Connection {
    let host = if host.is_empty() { "That computer" } else { host };
    Connection::OnHold { message: format!("{host} doesn't show that agent right now. It connects again by itself if it comes back.") }
}

/// How long a view that was live goes on asking a computer that says it has no such agent: one that has just restarted
/// answers so until its panes are back with its window.
const COMING_BACK: Duration = Duration::from_secs(90);

/// Whether `refusal` is such an answer, still worth asking again: `missing_since` is when the first one came.
fn coming_back(refusal: &Refusal, was_live: bool, missing_since: &mut Option<Instant>) -> bool {
    was_live && matches!(refusal, Refusal::Refused { status: 404, .. }) && missing_since.get_or_insert_with(Instant::now).elapsed() < COMING_BACK
}

/// The first wait before trying a host again.
const FIRST_BACKOFF: Duration = Duration::from_secs(1);

/// How long to wait before the next try, and the wait after that: a feed that brought lines before it was lost
/// starts the backoff over; one that brought none (a host that opens the feed and ends it at once) keeps doubling.
fn next_wait(backoff: Duration, brought_lines: bool) -> (Duration, Duration) {
    let wait = if brought_lines { FIRST_BACKOFF } else { backoff };
    (wait, (wait * 2).min(MAX_BACKOFF))
}

/// How one open feed ended.
enum Lost {
    /// Try again: why, whether it brought lines first, and whether to resume from where the ring stands.
    /// `hidden`: the host said it stopped showing the agent, so its having none is not about a restart.
    Retry { why: String, brought_lines: bool, resume: bool, hidden: bool },
    Stopped,
    /// A send said the agent is not there: ask for the feed again.
    Missing,
    Ended(Connection),
}

/// Opens the feed: the pairing kept here, the host's `hello`, then the signed open.
async fn open(pane: &RemotePane, peers: &'static Peers, resume: bool) -> Result<reqwest::Response, Refusal> {
    let Some(kept) = peers.computers().into_iter().find(|p| p.id == pane.peer_id) else {
        // Ended by that computer: the pane says so, as one that was open at the time does.
        if let Some(name) = host::who_stopped(&pane.peer_id) {
            pane.facts.lock().listed_host = Some(name);
        }
        let message = "This view's connection to that computer is gone. Open the agent again from Fleet.".to_string();
        return Err(Refusal::Refused { status: 401, reason: "forgotten".into(), error: message });
    };
    if !kept.install_id.is_empty() {
        pane.facts.lock().listed_host = Some(kept.hostname.clone());
    }
    let (host, hello) = reach(pane, peers, &kept).await?;
    pane.facts.lock().send = hello.send.clone();
    pane.tell(Change::Send(hello.send));
    let last = if resume { pane.ring.lock().event_id() } else { None };
    host.open_feed(&pane.agent, last.as_deref()).await
}

/// The host of `kept` and what it says. A computer of mine may have moved, and may be listed at more than one address:
/// all the network has for it are tried beside the kept one, which goes first while the network still lists it and last
/// when it does not. The address that answers with the certificate it was paired with is kept.
async fn reach(pane: &RemotePane, peers: &'static Peers, kept: &Peer) -> Result<(Host, Hello), Refusal> {
    let listed = match &pane.address_of {
        Some(address_of) if !kept.install_id.is_empty() => address_of(&kept.install_id),
        _ => Vec::new(),
    };
    let kept_listed = listed.contains(&kept.host);
    let mut addresses: Vec<String> = listed.into_iter().filter(|address| *address != kept.host).collect();
    addresses.insert(if kept_listed { 0 } else { addresses.len() }, kept.host.clone());
    let mut unreached = String::new();
    for address in addresses {
        // Kept, but its secrets couldn't be read now (a locked keychain): worth trying again.
        let host = Host::connect(peers, &kept.id).await.map_err(Refusal::Unreachable)?.at(&address);
        let answer = host.hello().await;
        match answer {
            Err(Refusal::Unreachable(why)) => unreached = why,
            answer => {
                if address != kept.host {
                    peers.moved_to(&kept.id, &address, kept.port);
                }
                return answer.map(|hello| (host, hello));
            }
        }
    }
    Err(Refusal::Unreachable(unreached))
}

/// Reads an open feed into the pane until it is lost, stopped or ended.
async fn follow(pane: &RemotePane, mut feed: reqwest::Response, host: &str) -> Lost {
    let mut parser = SseParser::default();
    let mut brought_lines = false;
    loop {
        let chunk = tokio::select! {
            // A stopped pane stops first, whatever else is ready.
            biased;
            _ = pane.stop.cancelled() => return Lost::Stopped,
            _ = pane.missing.notified() => return Lost::Missing,
            c = feed.chunk() => c,
        };
        let why = match chunk {
            Ok(Some(chunk)) => match parser.push(&chunk) {
                Ok(events) => {
                    for event in &events {
                        match pane.apply(event) {
                            Step::Continue => brought_lines |= matches!(event.name.as_str(), "snapshot" | "append"),
                            Step::Resync => return Lost::Retry { why: "the feed lost its place".into(), brought_lines, resume: false, hidden: false },
                            // A computer says "hidden" too when it stops letting this one in: ask again, and its answer says
                            // which it is.
                            Step::End(reason) if reason == "hidden" => {
                                return Lost::Retry { why: "the host stopped showing it".into(), brought_lines, resume: true, hidden: true };
                            }
                            Step::End(reason) => {
                                let message = if reason == "gone" { closed_there(host) } else { "That agent is no longer shown to other computers.".to_string() };
                                return Lost::Ended(Connection::Ended { reason, message });
                            }
                        }
                    }
                    continue;
                }
                Err(e) => e,
            },
            Ok(None) => "the host closed the feed".to_string(),
            Err(e) if e.is_timeout() => "the host went quiet".to_string(),
            Err(_) => "the connection dropped".to_string(),
        };
        return Lost::Retry { why, brought_lines, resume: true, hidden: false };
    }
}

/// Runs `pane`'s feed until it is stopped or the host refuses.
async fn run(pane: Arc<RemotePane>, peers: &'static Peers, install_key: Option<InstallKey>) {
    let mut backoff = FIRST_BACKOFF;
    let mut resume = true;
    // A view that has been live may find its agent missing only for a moment ([`coming_back`]).
    let (mut was_live, mut missing_since) = (false, None);
    pane.tell(Change::Connection(Connection::Connecting));
    loop {
        // While the agent is missing: how long is left before the view ends, so that the last try is not late.
        let mut left = None;
        let opened = tokio::select! {
            // A stopped pane stops first, whatever else is ready.
            biased;
            _ = pane.stop.cancelled() => return,
            r = open(&pane, peers, resume) => r,
        };
        let (next_state, brought_lines) = match opened {
            Ok(feed) => {
                pane.tell(Change::Connection(Connection::Live));
                (was_live, missing_since) = (true, None);
                match follow(&pane, feed, &host_name(peers, &pane.peer_id)).await {
                    Lost::Stopped => return,
                    Lost::Missing => {
                        resume = true;
                        // When it went is not known here. It is counted as gone for as long as the other computer would have gone on
                        // showing it, so this view ends no later than one that computer ends.
                        missing_since = Instant::now().checked_sub(GONE_GRACE + Duration::from_secs(5));
                        (missing_for_now(&host_name(peers, &pane.peer_id)), true)
                    }
                    Lost::Ended(end) => {
                        pane.tell(Change::Connection(end));
                        return;
                    }
                    Lost::Retry { why, brought_lines, resume: from_ring, hidden } => {
                        resume = from_ring;
                        was_live &= !hidden;
                        (Connection::Reconnecting { why }, brought_lines)
                    }
                }
            }
            Err(refusal) => {
                let name = host_name(peers, &pane.peer_id);
                let listed_host = pane.facts.lock().listed_host.clone();
                if let Some(hold) = on_hold(&refusal, listed_host.as_deref()) {
                    (hold, false)
                } else if let Some(end) = access_ended(&refusal, listed_host.as_deref()) {
                    // With the entry gone here the host has withdrawn it; otherwise the host is asked.
                    let gone = matches!(&refusal, Refusal::Refused { reason, .. } if reason == "forgotten");
                    let ended = gone
                        || tokio::select! {
                            biased;
                            _ = pane.stop.cancelled() => return,
                            ended = host_ended_it(peers, &pane.peer_id, install_key.as_ref()) => ended,
                        };
                    if ended {
                        pane.tell(Change::Connection(end));
                        return;
                    }
                    let why = format!("{} is setting up the connection again.", listed_host.as_deref().unwrap_or_default());
                    (Connection::Reconnecting { why }, false)
                } else if coming_back(&refusal, was_live, &mut missing_since) {
                    left = missing_since.map(|since| COMING_BACK.saturating_sub(since.elapsed()));
                    (missing_for_now(&name), false)
                } else if let Some(end) = ending(&refusal, &name) {
                    pane.tell(Change::Connection(end));
                    return;
                } else {
                    (Connection::Reconnecting { why: why(&refusal, &name) }, false)
                }
            }
        };
        pane.tell(Change::Connection(next_state));
        let (wait, next) = next_wait(backoff, brought_lines);
        backoff = next;
        let wait = left.map_or(wait, |left| wait.min(left.max(FIRST_BACKOFF)));
        tokio::select! {
            // A stopped pane stops first, whatever else is ready.
            biased;
            _ = pane.stop.cancelled() => return,
            _ = tokio::time::sleep(wait) => {}
        }
    }
}

/// The remote agents open on this computer.
pub struct Panes {
    open: Mutex<HashMap<(String, String), (Arc<RemotePane>, usize)>>,
    /// Which (computer, agent) each of the window's panes shows.
    blocks: Mutex<HashMap<String, (String, String)>>,
    peers: &'static Peers,
    on_change: Option<OnChange>,
    install_key: Option<InstallKey>,
    address_of: Option<AddressOf>,
}

static GLOBAL: std::sync::OnceLock<Panes> = std::sync::OnceLock::new();

impl Panes {
    pub fn new(peers: &'static Peers) -> Self {
        Self { open: Mutex::new(HashMap::new()), blocks: Mutex::new(HashMap::new()), peers, on_change: None, install_key: None, address_of: None }
    }

    /// The same, looking for a computer of mine that moved where `address_of` says it is now.
    pub fn with_addresses(mut self, address_of: AddressOf) -> Self {
        self.address_of = Some(address_of);
        self
    }

    /// The same, asking a host that refuses its token with `install_key` whether the access ended.
    pub fn with_install_key(mut self, install_key: InstallKey) -> Self {
        self.install_key = Some(install_key);
        self
    }

    /// The same, telling `on_change` every change of every pane.
    pub fn with_on_change(mut self, on_change: OnChange) -> Self {
        self.on_change = Some(on_change);
        self
    }

    /// Makes `panes` the app's, once (srv does at start, with its publisher); later calls keep the first.
    pub fn install_global(panes: Panes) -> &'static Panes {
        let _ = GLOBAL.set(panes);
        Self::global()
    }

    /// The app's panes if srv has installed them; never makes a set of its own (one made early would lack the publisher).
    pub fn installed() -> Option<&'static Panes> {
        GLOBAL.get()
    }

    pub fn global() -> &'static Panes {
        GLOBAL.get_or_init(|| Panes::new(Peers::global()))
    }

    pub fn peers(&self) -> &'static Peers {
        self.peers
    }

    /// A pane showing `agent` of the host paired as `peer_id`: the open one, or a new one whose feed starts now.
    /// Refused past [`MAX_PANES`]. Each open is closed with [`Panes::close`].
    pub fn open(&self, peer_id: &str, agent: &str) -> Result<Arc<RemotePane>, String> {
        let mut open = self.open.lock();
        let key = (peer_id.to_string(), agent.to_string());
        if let Some((pane, users)) = open.get_mut(&key) {
            *users += 1;
            return Ok(pane.clone());
        }
        if open.len() >= MAX_PANES {
            return Err(format!("At most {MAX_PANES} agents of other computers can be open at once: close one first."));
        }
        let pane = RemotePane { on_change: self.on_change.clone(), address_of: self.address_of.clone(), ..RemotePane::new(peer_id, agent) };
        let pane = Arc::new(pane);
        tokio::spawn(run(pane.clone(), self.peers, self.install_key.clone()));
        open.insert(key, (pane.clone(), 1));
        Ok(pane)
    }

    /// The window's pane `block_id` shows `agent` of `peer_id`: opened once however often the pane asks (a reload
    /// asks again), and the agent it showed before, if another, closed for it.
    pub fn open_for(&self, block_id: &str, peer_id: &str, agent: &str) -> Result<Arc<RemotePane>, String> {
        let want = (peer_id.to_string(), agent.to_string());
        // Held across the look, the open and the record, so two opens of one pane at once count it once. (The
        // lock order is `blocks`, then `open`, everywhere.)
        let mut blocks = self.blocks.lock();
        let before = blocks.get(block_id).cloned();
        if before.as_ref() == Some(&want) {
            if let Some(pane) = self.get(peer_id, agent) {
                return Ok(pane);
            }
        }
        if let Some((p, a)) = before {
            blocks.remove(block_id);
            self.close(&p, &a);
        }
        let pane = self.open(peer_id, agent)?;
        blocks.insert(block_id.to_string(), want);
        Ok(pane)
    }

    /// A send to `agent` on `peer_id` was told there is no such agent ([`RemotePane::agent_missing`]).
    pub fn agent_missing(&self, peer_id: &str, agent: &str) {
        if let Some(pane) = self.get(peer_id, agent) {
            pane.agent_missing();
        }
    }

    /// The pairing with `peer_id` was forgotten here: every pane of that computer ends now, saying so, and no
    /// window pane counts as showing it.
    pub fn end_computer(&self, peer_id: &str) {
        let mut blocks = self.blocks.lock();
        blocks.retain(|_, (p, _)| p != peer_id);
        let ended: Vec<Arc<RemotePane>> = {
            let mut open = self.open.lock();
            let keys: Vec<_> = open.keys().filter(|(p, _)| p == peer_id).cloned().collect();
            keys.into_iter().filter_map(|k| open.remove(&k)).map(|(pane, _)| pane).collect()
        };
        drop(blocks);
        for pane in ended {
            pane.stop.cancel();
            let message = "This computer no longer keeps its pairing with that computer. Pair again.".to_string();
            pane.tell(Change::Connection(Connection::Ended { reason: "forgotten".into(), message }));
        }
    }

    /// The window's pane `block_id` is gone, or shows something else now.
    pub fn close_for(&self, block_id: &str) {
        let shown = self.blocks.lock().remove(block_id);
        if let Some((peer_id, agent)) = shown {
            self.close(&peer_id, &agent);
        }
    }

    /// One shower of the pane is gone; the last one closes its feed and drops its ring.
    pub fn close(&self, peer_id: &str, agent: &str) {
        let mut open = self.open.lock();
        let key = (peer_id.to_string(), agent.to_string());
        let Some((pane, users)) = open.get_mut(&key) else { return };
        *users -= 1;
        if *users == 0 {
            pane.stop.cancel();
            open.remove(&key);
        }
    }

    /// The open pane for `agent` of `peer_id`.
    pub fn get(&self, peer_id: &str, agent: &str) -> Option<Arc<RemotePane>> {
        self.open.lock().get(&(peer_id.to_string(), agent.to_string())).map(|(p, _)| p.clone())
    }

    pub fn len(&self) -> usize {
        self.open.lock().len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn event(name: &str, data: serde_json::Value) -> SseEvent {
        SseEvent { name: name.into(), id: None, data: data.to_string() }
    }

    #[test]
    fn the_feeds_events_fill_the_ring_and_say_what_changed() {
        let pane = RemotePane::new("p", "demo");
        let mut changes = pane.subscribe();
        let snapshot = serde_json::json!({ "provider": "claude", "agent": { "name": "demo" }, "gen": "g", "from_line": 4, "next_line": 6, "lines": ["a", "b"] });
        assert_eq!(pane.apply(&event("snapshot", snapshot)), Step::Continue);
        assert_eq!(changes.try_recv().unwrap(), Change::Snapshot { from_line: 4, next_line: 6 });
        assert_eq!(pane.facts().provider, "claude");

        assert_eq!(pane.apply(&event("append", serde_json::json!({ "gen": "g", "line": 6, "lines": ["c"] }))), Step::Continue);
        assert_eq!(changes.try_recv().unwrap(), Change::Append { line: 6, count: 1 });
        assert_eq!(pane.ring.lock().range(0, 10), (4, vec!["a".to_string(), "b".into(), "c".into()]));

        // Lines the ring can't follow on from: open again for a snapshot.
        assert_eq!(pane.apply(&event("append", serde_json::json!({ "gen": "g", "line": 9, "lines": ["x"] }))), Step::Resync);
        assert_eq!(pane.apply(&event("append", serde_json::json!({ "gen": "h", "line": 7, "lines": ["x"] }))), Step::Resync);

        pane.apply(&event("status", serde_json::json!({ "state": "working" })));
        assert_eq!(pane.facts().status["state"], "working");
        assert_eq!(pane.apply(&event("reset", serde_json::json!({ "reason": "rewritten" }))), Step::Continue);
        assert_eq!(pane.apply(&event("reset", serde_json::json!({ "reason": "hidden" }))), Step::End("hidden".into()));
        assert_eq!(pane.apply(&event("reset", serde_json::json!({ "reason": "gone" }))), Step::End("gone".into()));
    }

    #[test]
    fn a_refusal_ends_the_feed_and_an_unreachable_host_is_tried_again() {
        assert_eq!(ending(&Refusal::Unreachable("down".into()), "studio"), None);
        assert_eq!(ending(&Refusal::Refused { status: 503, reason: String::new(), error: String::new() }, "studio"), None);
        let ended = |r: Refusal| match ending(&r, "studio") {
            Some(Connection::Ended { reason, .. }) => reason,
            other => panic!("{other:?}"),
        };
        assert_eq!(ended(Refusal::Refused { status: 401, reason: "revoked".into(), error: String::new() }), "unpaired");
        assert_eq!(ended(Refusal::Refused { status: 403, reason: "computers_off".into(), error: "off".into() }), "computers_off");
        assert_eq!(ended(Refusal::Refused { status: 404, reason: String::new(), error: String::new() }), "not_found");
        assert_eq!(ended(Refusal::Outdated { host_version: String::new() }), "outdated");
        assert_eq!(ended(Refusal::Newer { host_version: "0.99.1".into() }), "newer");
        assert!(matches!(ending(&Refusal::Newer { host_version: "0.99.1".into() }, "studio"), Some(Connection::Ended { message, .. }) if message.contains("studio") && message.contains("0.99.1")));
        assert_eq!(ended(Refusal::Refused { status: 401, reason: "forgotten".into(), error: "pair again".into() }), "forgotten");
    }

    #[tokio::test]
    async fn a_window_pane_opens_its_agent_once_and_switching_closes_the_one_it_showed() {
        let dir = tempfile::tempdir().unwrap();
        let (peers, _) = crate::backend::tower::peers::test_support::peers_in(dir.path());
        let panes = Panes::new(peers);
        panes.open_for("b1", "p", "a").unwrap();
        panes.open_for("b1", "p", "a").expect("a reload asks again");
        panes.open_for("b2", "p", "a").unwrap();
        assert_eq!(panes.len(), 1);
        panes.open_for("b1", "p", "other").unwrap();
        assert_eq!(panes.len(), 2);
        panes.close_for("b2");
        assert!(panes.get("p", "a").is_none(), "b1 moved on and b2 closed: nothing shows it");
        panes.close_for("b1");
        panes.close_for("b1");
        assert!(panes.is_empty());
    }

    #[test]
    fn a_missing_agent_is_asked_for_again_only_by_a_view_that_was_live_and_only_for_a_while() {
        let missing = Refusal::Refused { status: 404, reason: String::new(), error: String::new() };
        let mut since = None;
        assert!(!coming_back(&missing, false, &mut since), "a view that never showed it ends at once");
        assert!(coming_back(&missing, true, &mut since));
        assert!(since.is_some());
        let unpaired = Refusal::Refused { status: 401, reason: String::new(), error: String::new() };
        assert!(!coming_back(&unpaired, true, &mut since));
        let long_ago = Instant::now().checked_sub(COMING_BACK);
        if let Some(long_ago) = long_ago {
            assert!(!coming_back(&missing, true, &mut Some(long_ago)));
        }
    }

    #[test]
    fn a_send_event_changes_what_the_pane_may_do_and_is_told_only_when_it_differs() {
        let pane = RemotePane::new("p", "a");
        let mut changes = pane.subscribe();
        for send in ["allowed", "off"] {
            assert_eq!(pane.apply(&event("send", serde_json::json!({ "send": send }))), Step::Continue);
            assert_eq!(pane.facts().send, send);
            assert!(matches!(changes.try_recv(), Ok(Change::Send(told)) if told == send));
            pane.apply(&event("send", serde_json::json!({ "send": send })));
            assert!(changes.try_recv().is_err(), "the same again says nothing");
        }
    }

    #[tokio::test]
    async fn forgetting_a_computer_ends_its_panes_at_once_and_leaves_the_others() {
        let dir = tempfile::tempdir().unwrap();
        let (peers, _) = crate::backend::tower::peers::test_support::peers_in(dir.path());
        let panes = Panes::new(peers);
        let gone = panes.open_for("b1", "p", "a").unwrap();
        panes.open_for("b2", "p", "b").unwrap();
        panes.open_for("b3", "q", "a").unwrap();
        panes.end_computer("p");
        assert!(gone.stop.is_cancelled());
        assert!(matches!(gone.facts().connection, Some(Connection::Ended { ref reason, .. }) if reason == "forgotten"));
        assert_eq!(panes.len(), 1, "only the other computer's pane is left");
        panes.close_for("b1");
        assert_eq!(panes.len(), 1, "its window pane no longer counts as showing it");
        panes.close_for("b3");
        assert!(panes.is_empty());
    }

    #[test]
    fn a_feed_lost_before_it_brought_lines_waits_longer_each_time() {
        let mut backoff = FIRST_BACKOFF;
        let mut waits = Vec::new();
        for _ in 0..7 {
            let (wait, next) = next_wait(backoff, false);
            waits.push(wait.as_secs());
            backoff = next;
        }
        assert_eq!(waits, [1, 2, 4, 8, 16, 30, 30], "a host that opens and ends the feed at once is not hammered");
        assert_eq!(next_wait(backoff, true), (FIRST_BACKOFF, FIRST_BACKOFF * 2), "a feed that brought lines starts over");
    }

    /// A pairing forgotten here ends the feed with its own words; one whose secrets can't be read now is tried again.
    #[tokio::test]
    async fn a_pairing_gone_here_ends_the_feed_and_an_unreadable_one_is_retried() {
        let dir = tempfile::tempdir().unwrap();
        let (peers, _) = crate::backend::tower::peers::test_support::peers_in(dir.path());
        let pane = RemotePane::new("gone", "demo");
        let refusal = open(&pane, peers, true).await.unwrap_err();
        assert!(matches!(ending(&refusal, ""), Some(Connection::Ended { ref reason, ref message }) if reason == "forgotten" && message.contains("Open the agent again")));

        // Kept on disk, but with no secrets to read (a keychain that refuses): not the end of it.
        let peer = crate::backend::tower::peers::Peer {
            id: "kept".into(),
            hostname: "studio".into(),
            host: "127.0.0.1".into(),
            port: 9,
            fingerprint: crate::backend::tower::peers::test_support::FP.into(),
            device_id: "d".into(),
            paired_ms: 1,
            computer: true,
            channel: String::new(),
            install_id: String::new(),
        };
        crate::backend::tower::peers::test_support::keep(peers, peer);
        let refusal = open(&RemotePane::new("kept", "demo"), peers, true).await.unwrap_err();
        assert!(matches!(refusal, Refusal::Unreachable(_)), "{refusal:?}");
        assert_eq!(ending(&refusal, "studio"), None);
    }

    /// The banner always has words, in this computer's voice, and an older computer is told which version to update to.
    #[test]
    fn a_refusal_with_no_words_still_ends_the_feed_with_some_and_an_older_computer_names_the_version() {
        let words = |r: Refusal| match ending(&r, "studio") {
            Some(Connection::Ended { message, .. }) => message,
            other => panic!("{other:?}"),
        };
        let bare_404 = words(Refusal::Refused { status: 404, reason: String::new(), error: String::new() });
        assert!(bare_404.contains("studio") && bare_404.contains("closed or hidden"), "{bare_404}");
        let gone = words(Refusal::Refused { status: 404, reason: String::new(), error: "no such agent".into() });
        assert_eq!(gone, "studio doesn't show that agent any more: it was closed or hidden there.", "a sentence, not the host's code words");
        let bare_403 = words(Refusal::Refused { status: 403, reason: String::new(), error: String::new() });
        assert!(bare_403.contains("studio") && bare_403.contains("refused"), "{bare_403}");
        // Never the other computer's own "this computer", which reads here as this one: it is named.
        let off = words(Refusal::Refused { status: 403, reason: "computers_off".into(), error: "this computer is off".into() });
        assert!(off.starts_with("studio doesn't let a computer paired by link watch its agents now."), "{off}");
        assert_eq!(words(Refusal::Refused { status: 403, reason: "stopped".into(), error: "it is off".into() }), "it is off");

        let own = host::own_version();
        let old = words(Refusal::Outdated { host_version: "0.60.1".into() });
        assert_eq!(old, format!("studio runs AgentMux 0.60.1, which is too old to show its agents here: update it to AgentMux {own} or newer."));
        let unknown = words(Refusal::Outdated { host_version: String::new() });
        assert!(unknown.contains(&format!("update it to AgentMux {own} or newer")), "{unknown}");
        assert_eq!(why(&Refusal::Outdated { host_version: "0.60.1".into() }, "studio"), old);
    }
}
