// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! One browser's session of AgentMux Away on this computer: what it must show before it sees anything, and what it can see.
//!
//! The session does not carry bytes itself. A link (two channels of text messages) joins it to whatever does: the relay's stream
//! route hands in what the browser sent and takes out what this computer says. The carrier is not trusted to read or to steer: the two
//! ends agree a key it never sees (`away_seal`), and by the time a message arrives here the carrier has done its own part; this
//! computer trusts none of it:
//!
//! 1. **hello**: the browser's grant, its public device key and its ephemeral key for the session. The grant is checked here
//!    (signature against the keys pinned in this build, account, computer, expiry), and the device key must be the one the grant is
//!    bound to. The agent is not named here: the carrier does not learn which one.
//! 2. **challenge**: a fresh random nonce and this computer's ephemeral key, signed (`csig`) with this install's Away key over the
//!    nonce, the grant's id and both ephemeral keys (`away_computer`): the browser checks it against the computer key it holds for
//!    the pairing before it sends anything. The session key follows from the two ephemeral keys and the nonce.
//! 3. **proof**, the first sealed frame: the agent the browser asks for, and its signature, with the device key, over the nonce, the
//!    grant's id, both ephemeral keys and the agent. A carrier that swapped a key cannot have this open, or verify. Only now is the
//!    view opened: the setting, the pairing and the feed caps are asked, and the grant counts as used.
//! 4. **ready**, then the agent's conversation feed as `event` messages: the same feed a paired phone gets (what srv holds secret is
//!    held back from it), and nothing else. There is no message that sends to the agent, opens a terminal or reads anything but this
//!    feed.
//!
//! After the proof every message either way is a sealed frame (`{"t":"sealed","c":...}`); a frame that does not open ends the session.
//! Before it, a refusal is one plain word.
//!
//! While it runs, a fresh grant for the same pairing (`grant`) keeps it going; without one it ends when its grant does. The view is
//! asked about every second and at every event: the setting, the pairing, the grant's expiry. Disconnect and turning the setting off
//! end it at once (the feed's own cancel), whatever this loop is doing.

use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;
use tokio::sync::mpsc;
use tokio::time::timeout;
use tokio_util::sync::CancellationToken;

use super::away::{admit, renew, verified, view_allowed, who_i_am};
use crate::backend::viewer::away::AwayView;
use crate::backend::viewer::away_computer::ComputerKey;
use crate::backend::viewer::away_grant::{pinned_grant_keys, AwayGrant};
use crate::backend::viewer::away_proof::{device_key_from_jwk, new_nonce, proof_message, thumbprints_match};
use crate::backend::viewer::away_seal::{Channel, Ephemeral, InOrder, Side};
use crate::server::http_viewer::{agent_hidden, feed_stream, provider_of, AgentProbe, FeedSource, FeedTiming};
use crate::server::AppState;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;

/// How long a browser has to say hello, and then to prove its key.
const STEP_TIMEOUT: Duration = Duration::from_secs(10);
/// How often a view is asked again, besides at every event.
const CHECK_EVERY: Duration = Duration::from_secs(1);
/// How long the carrier may leave a message untaken before the view ends.
const SEND_TIMEOUT: Duration = Duration::from_secs(5);
/// The longest message taken from a browser.
const MAX_MESSAGE: usize = 16 * 1024;
/// The most of the feed one message carries: what fits one of the carrier's frames once escaped and sealed.
const MAX_EVENT: usize = 8 * 1024;
/// How long a frame missing from the browser's is waited for.
const GAP_TIMEOUT: Duration = Duration::from_secs(3);

/// The two ends of a session as this computer holds them.
pub(crate) struct AwayLink {
    /// What the browser sent, one message per item, as the carrier received it. Closed when the browser is gone.
    pub incoming: mpsc::Receiver<String>,
    /// What this computer says to the browser.
    pub outgoing: mpsc::Sender<Outgoing>,
}

/// The sealed channel to one browser: the session reads with it, and each message is sealed with it as it is written.
type SharedChannel = Arc<Mutex<Channel>>;

fn lock(channel: &SharedChannel) -> MutexGuard<'_, Channel> {
    channel.lock().unwrap_or_else(|e| e.into_inner())
}

/// One message for the carrier.
pub(crate) enum Outgoing {
    /// In the clear: the challenge and a refusal.
    Word(String),
    /// To be said sealed. It takes its number in the channel only as it is written, so one that is never written leaves no gap
    /// for the browser to wait at. A piece of the feed names its view: once that view has ended it is not to be written.
    Sealed { plain: Vec<u8>, channel: SharedChannel, view: Option<CancellationToken> },
}

impl Outgoing {
    /// The text to write now, or `None` for a piece of the feed of a view that has ended.
    pub(crate) fn into_text(self) -> Option<String> {
        match self {
            Self::Word(text) => Some(text),
            Self::Sealed { plain, channel, view } => {
                if view.is_some_and(|view| view.is_cancelled()) {
                    return None;
                }
                let frame = lock(&channel).seal(&plain)?;
                serde_json::to_string(&Out::Sealed { c: &URL_SAFE_NO_PAD.encode(frame) }).ok()
            }
        }
    }
}

/// What a browser may say in the clear: hello, then only sealed frames.
#[derive(Deserialize)]
#[serde(tag = "t", rename_all = "lowercase", deny_unknown_fields)]
enum In {
    Hello { grant: String, jwk: serde_json::Value, epk: String },
    Sealed { c: String },
}

/// What a browser may say inside a sealed frame.
#[derive(Deserialize)]
#[serde(tag = "t", rename_all = "lowercase", deny_unknown_fields)]
enum Inside {
    Proof { agent: String, sig: String },
    Grant { grant: String },
    Bye,
}

/// What this computer says in the clear. Nothing about why a browser was refused beyond the one word.
#[derive(Serialize)]
#[serde(tag = "t", rename_all = "lowercase")]
enum Out<'a> {
    Challenge { nonce: &'a str, epk: &'a str, csig: &'a str },
    Sealed { c: &'a str },
    End { reason: &'static str },
}

/// What this computer says inside a sealed frame.
#[derive(Serialize)]
#[serde(tag = "t", rename_all = "lowercase")]
enum Said<'a> {
    Ready,
    Event { sse: &'a str },
    End { reason: &'static str },
}

/// The clocks, so a test need not wait for them.
#[derive(Clone, Copy)]
pub(crate) struct SessionTiming {
    pub step: Duration,
    pub check: Duration,
    /// The longest one message waits to be taken by the carrier.
    pub send: Duration,
    /// How long a frame missing from the browser's is waited for.
    pub gap: Duration,
    /// The agent feed's own clocks (how often it looks for a line the agent has just written).
    pub feed: FeedTiming,
}

impl Default for SessionTiming {
    fn default() -> Self {
        Self { step: STEP_TIMEOUT, check: CHECK_EVERY, send: SEND_TIMEOUT, gap: GAP_TIMEOUT, feed: FeedTiming::default() }
    }
}

/// What a session is held against: the keys pinned in this build and who this computer is.
pub(crate) struct Held {
    pub keys: Vec<[u8; 65]>,
    pub who: (String, String),
    /// This install's Away key, which signs the challenge. `None` when this install has no identity to make it from: nobody is let in.
    pub computer: Option<Arc<ComputerKey>>,
}

impl Held {
    /// This build's pinned keys and this computer's own account and install id.
    pub(crate) fn of(state: &AppState) -> Self {
        Self { keys: pinned_grant_keys(), who: who_i_am(state), computer: computer_key().map(Arc::new) }
    }
}

/// This install's Away key, made from its own signing seed.
pub(crate) fn computer_key() -> Option<ComputerKey> {
    let instance = crate::backend::storage::wan_identity::global()?.instance_get().ok()??;
    ComputerKey::from_seed(&instance.private_key)
}

/// A browser that proved its key and was let in: its view, the agent and the sealed channel to it.
struct Opened {
    view: AwayView,
    agent_id: String,
    block_id: String,
    channel: SharedChannel,
}

/// Say `out` in the clear, giving up when the carrier does not take it in time.
async fn say(link: &AwayLink, out: Out<'_>, wait: Duration) -> bool {
    let Ok(text) = serde_json::to_string(&out) else { return false };
    matches!(timeout(wait, link.outgoing.send(Outgoing::Word(text))).await, Ok(Ok(())))
}

/// Say `said` sealed.
async fn say_sealed(link: &AwayLink, channel: &SharedChannel, said: Said<'_>, wait: Duration) -> bool {
    let Ok(plain) = serde_json::to_vec(&said) else { return false };
    let out = Outgoing::Sealed { plain, channel: channel.clone(), view: None };
    matches!(timeout(wait, link.outgoing.send(out)).await, Ok(Ok(())))
}

/// Say `said`, a piece of a running view's feed: a carrier that stops taking messages cannot hold the view open. While it waits
/// the view is still asked every `check`, the wait ends when the view is cancelled as well as when it times out, and a piece still
/// waiting when the view ends is not written.
async fn say_while(state: &AppState, link: &AwayLink, channel: &SharedChannel, said: Said<'_>, view: &AwayView, timing: SessionTiming) -> bool {
    let Ok(plain) = serde_json::to_vec(&said) else { return false };
    let send = timeout(timing.send, link.outgoing.send(Outgoing::Sealed { plain, channel: channel.clone(), view: Some(view.token().clone()) }));
    tokio::pin!(send);
    let mut tick = tokio::time::interval(timing.check);
    loop {
        tokio::select! {
            biased;
            _ = view.token().cancelled() => return false,
            sent = &mut send => return matches!(sent, Ok(Ok(()))),
            _ = tick.tick() => {
                if !view_allowed(state, view) {
                    return false;
                }
            }
        }
    }
}

/// The browser's next message as text, or `None` when it has gone, was too slow, or sent too much.
async fn next_text(link: &mut AwayLink, step: Duration) -> Option<String> {
    timeout(step, link.incoming.recv()).await.ok()?.filter(|t| t.len() <= MAX_MESSAGE)
}

/// What a sealed frame says, or `None` for anything else: a message in the clear, a frame that does not open, or one that says what
/// is not allowed.
fn open_frame(channel: &mut Channel, text: &str) -> Option<Inside> {
    let In::Sealed { c } = serde_json::from_str::<In>(text).ok()? else { return None };
    let plain = channel.open(&URL_SAFE_NO_PAD.decode(c).ok()?)?;
    serde_json::from_slice(&plain).ok()
}

/// The sealed frames now in order after this message, or `None` for one that ends the session.
fn open_frames(channel: &mut Channel, inbox: &mut InOrder, text: &str) -> Option<Vec<Vec<u8>>> {
    let In::Sealed { c } = serde_json::from_str::<In>(text).ok()? else { return None };
    inbox.take(channel, &URL_SAFE_NO_PAD.decode(c).ok()?, std::time::Instant::now())
}

/// `text` in order, in pieces of at most `most` bytes (never splitting a character; `most` is at least 4).
fn pieces(mut text: &str, most: usize) -> impl Iterator<Item = &str> {
    std::iter::from_fn(move || {
        if text.is_empty() {
            return None;
        }
        let mut at = text.len().min(most);
        while !text.is_char_boundary(at) {
            at -= 1;
        }
        let (head, tail) = text.split_at(at);
        text = tail;
        Some(head)
    })
}

async fn refuse(link: &AwayLink, why: &str, wait: Duration) {
    tracing::info!(why, "away: a browser was not let in");
    say(link, Out::End { reason: "refused" }, wait).await;
}

/// The view for a browser that proved its key: the agent it asked for (not hidden from paired devices) and the gate. The `Err` is for
/// this computer's log only.
fn open_view(state: &AppState, grant: &AwayGrant, agent: &str) -> Result<(AwayView, String, String), String> {
    // By the name as it is addressed, or else as it is shown: "Loap #3" is registered as "Loap-3" (`agent_route_name`).
    let found = state
        .reactive_handler
        .get_agent(agent)
        .or_else(|| state.reactive_handler.get_agent(&agentmux_common::slug::agent_route_name(agent)))
        .filter(|f| !agent_hidden(state, &f.block_id))
        .ok_or("no such agent")?;
    let view = admit(state, grant, &found.agent_id).map_err(|why| format!("{why:?}"))?;
    Ok((view, found.agent_id.clone(), found.block_id.clone()))
}

/// Steps 1 to 3: hello, challenge, proof. `None` once the browser has been told it is refused (or has gone).
async fn handshake(state: &AppState, link: &mut AwayLink, held: &Held, timing: SessionTiming) -> Option<Opened> {
    // 1. hello
    let hello = next_text(link, timing.step).await.and_then(|t| serde_json::from_str::<In>(&t).ok());
    let Some(In::Hello { grant, jwk, epk }) = hello else {
        refuse(link, "no hello", timing.send).await;
        return None;
    };
    if !crate::server::app_api::away::away_allowed(state) {
        refuse(link, "setting off", timing.send).await;
        return None;
    }
    let Ok(grant) = verified(&held.who, &grant, &held.keys, agentmux_common::time::now_ms()) else {
        refuse(link, "grant", timing.send).await;
        return None;
    };
    let Some(key) = device_key_from_jwk(&jwk).filter(|k| thumbprints_match(k.thumbprint(), grant.jkt())) else {
        refuse(link, "device key", timing.send).await;
        return None;
    };
    // 2. challenge
    let (Some(nonce), Ok(browser_epk)) = (new_nonce(), URL_SAFE_NO_PAD.decode(epk.as_bytes())) else {
        refuse(link, "no nonce or key", timing.send).await;
        return None;
    };
    let ours = Ephemeral::new();
    let computer_epk = *ours.public();
    let Some(channel) = ours.agree(Side::Computer, &browser_epk, &nonce) else {
        refuse(link, "session key", timing.send).await;
        return None;
    };
    let channel: SharedChannel = Arc::new(Mutex::new(channel));
    let Some(csig) = held.computer.as_ref().and_then(|k| k.sign_challenge(&nonce, grant.jti(), &browser_epk, &computer_epk)) else {
        refuse(link, "no computer key", timing.send).await;
        return None;
    };
    let challenge = Out::Challenge { nonce: &URL_SAFE_NO_PAD.encode(nonce), epk: &URL_SAFE_NO_PAD.encode(computer_epk), csig: &URL_SAFE_NO_PAD.encode(csig) };
    if !say(link, challenge, timing.send).await {
        return None;
    }
    // 3. proof: the first sealed frame
    let proof = next_text(link, timing.step).await.and_then(|t| open_frame(&mut lock(&channel), &t));
    let Some(Inside::Proof { agent, sig }) = proof else {
        refuse(link, "no proof", timing.send).await;
        return None;
    };
    let message = proof_message(&nonce, grant.jti(), &browser_epk, &computer_epk, &agent);
    if !URL_SAFE_NO_PAD.decode(sig.as_bytes()).map(|sig| key.verify(&message, &sig)).unwrap_or(false) {
        refuse(link, "proof", timing.send).await;
        return None;
    }
    // Only now is the agent looked up: a hello without the key learns nothing about which agents exist or are hidden.
    match open_view(state, &grant, &agent) {
        Ok((view, agent_id, block_id)) => Some(Opened { view, agent_id, block_id, channel }),
        Err(why) => {
            refuse(link, &why, timing.send).await;
            None
        }
    }
}

/// Serve one browser until it ends, however it ends.
pub(crate) async fn run_session(state: &AppState, mut link: AwayLink, held: &Held, timing: SessionTiming) {
    let Some(opened) = handshake(state, &mut link, held, timing).await else { return };
    watch(state, link, held, timing, opened).await;
}

/// Step 4: ready, then the feed, until the view ends.
async fn watch(state: &AppState, mut link: AwayLink, held: &Held, timing: SessionTiming, opened: Opened) {
    let Opened { mut view, agent_id, block_id, channel } = opened;
    if !say_sealed(&link, &channel, Said::Ready, timing.send).await {
        view.token().cancel();
        return;
    }
    let Some(lease) = view.take_lease() else { return };
    tracing::info!(pairing = %view.pairing_id(), agent = %agent_id, "away: a paired browser is watching");
    // The feed, and with it the view's place under the feed caps, is dropped when the loop ends, before the last word is said.
    // `ran_out` is a feed that ended by itself (the agent went or was hidden, or the view fell behind): its last events say why.
    let ran_out = {
        let stream = feed_stream(
            FeedSource::of(state, &block_id),
            provider_of(state, &block_id),
            None,
            lease,
            timing.feed,
            AgentProbe::of(state, &agent_id),
        );
        tokio::pin!(stream);
        let mut tick = tokio::time::interval(timing.check);
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        let mut inbox = InOrder::default();
        'view: loop {
            tokio::select! {
                biased;
                _ = view.token().cancelled() => break false,
                _ = tick.tick() => {
                    if !view_allowed(state, &view) || inbox.stuck(std::time::Instant::now(), timing.gap) {
                        break false;
                    }
                }
                sent = link.incoming.recv() => {
                    // A browser that has gone, a message in the clear or a frame that is not to be had ends it.
                    let Some(frames) = sent.filter(|t| t.len() <= MAX_MESSAGE).and_then(|t| open_frames(&mut lock(&channel), &mut inbox, &t)) else {
                        break false;
                    };
                    for frame in frames {
                        match serde_json::from_slice::<Inside>(&frame) {
                            Ok(Inside::Grant { grant }) => {
                                if renew(state, &view, &grant, &held.keys, &held.who).is_err() {
                                    break 'view false;
                                }
                            }
                            // Anything else: a proof again, or goodbye.
                            _ => break 'view false,
                        }
                    }
                }
                chunk = stream.next() => match chunk {
                    None => break true,
                    Some(Ok(bytes)) => {
                        let text = String::from_utf8_lossy(&bytes);
                        for piece in pieces(&text, MAX_EVENT) {
                            if !view_allowed(state, &view) || !say_while(state, &link, &channel, Said::Event { sse: piece }, &view, timing).await {
                                break 'view false;
                            }
                        }
                    }
                    Some(Err(never)) => match never {},
                },
            }
        }
    };
    // A view ended for any other reason writes no more of its feed. After a feed that ran out, the last events are written
    // first: the last word is taken only behind them, and the view is marked ended after it.
    if !ran_out {
        view.token().cancel();
    }
    say_sealed(&link, &channel, Said::End { reason: "ended" }, timing.send).await;
    view.token().cancel();
    tracing::info!(pairing = %view.pairing_id(), "away: a paired browser's view ended");
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::viewer::away_proof::device_key_from_jwk;
    use crate::backend::viewer::away_computer::{challenge_message, verify_challenge};
    use crate::backend::viewer::away_seal::{Channel as Sealing, Ephemeral as BrowserEphemeral, Side as BrowserSide};
    use crate::server::http_viewer::tests::{append, register_defined};
    use base64::Engine;
    use ring::rand::SystemRandom;
    use ring::signature::{EcdsaKeyPair, KeyPair, ECDSA_P256_SHA256_FIXED_SIGNING};

    const SUB: &str = "account-sub-1";
    const COMPUTER: &str = "install-1";

    /// A P-256 key: the cloud's grant key in one test, a browser's device key in another.
    struct Key(EcdsaKeyPair);

    impl Key {
        fn new() -> Self {
            let rng = SystemRandom::new();
            let pkcs8 = EcdsaKeyPair::generate_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, &rng).unwrap();
            Self(EcdsaKeyPair::from_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, pkcs8.as_ref(), &rng).unwrap())
        }

        fn point(&self) -> [u8; 65] {
            self.0.public_key().as_ref().try_into().unwrap()
        }

        fn jwk(&self) -> serde_json::Value {
            let p = self.0.public_key().as_ref().to_vec();
            serde_json::json!({ "kty": "EC", "crv": "P-256", "x": URL_SAFE_NO_PAD.encode(&p[1..33]), "y": URL_SAFE_NO_PAD.encode(&p[33..]) })
        }

        fn thumbprint(&self) -> String {
            device_key_from_jwk(&self.jwk()).unwrap().thumbprint().to_string()
        }

        fn sign(&self, message: &[u8]) -> Vec<u8> {
            self.0.sign(&SystemRandom::new(), message).unwrap().as_ref().to_vec()
        }

        /// A grant for `pairing` bound to `jkt`, good for `ttl_s` seconds from now.
        fn grant(&self, pairing: &str, sub: &str, jti: &str, jkt: &str, ttl_s: i64) -> String {
            let iat = agentmux_common::time::now_ms() / 1000;
            let claims = serde_json::json!({
                "aud": "agentmux-remote", "sub": sub, "computerId": COMPUTER, "pairingId": pairing,
                "jti": jti, "cnf": { "jkt": jkt }, "iat": iat, "exp": iat + ttl_s,
            });
            let input = format!("{}.{}", URL_SAFE_NO_PAD.encode(br#"{"alg":"ES256","typ":"JWT"}"#), URL_SAFE_NO_PAD.encode(serde_json::to_vec(&claims).unwrap()));
            format!("{input}.{}", URL_SAFE_NO_PAD.encode(self.sign(input.as_bytes())))
        }
    }

    fn jti(n: u32) -> String {
        format!("grant-id-number-{n:08}")
    }

    fn quick() -> SessionTiming {
        SessionTiming {
            step: Duration::from_millis(1000),
            check: Duration::from_millis(40),
            send: Duration::from_millis(300),
            gap: Duration::from_millis(500),
            // The feed looks for a new line every 100 ms here, not every 5 s, so a test hears it well inside its own wait.
            feed: FeedTiming { follow_poll: Duration::from_millis(100), ..FeedTiming::default() },
        }
    }

    /// A computer with the setting on, one pairing it made, and an agent with two lines said.
    struct World {
        state: AppState,
        cloud: Key,
        held: Held,
        computer: Arc<ComputerKey>,
        agent: String,
        pairing: String,
    }

    fn set_allowed(state: &AppState, on: bool) {
        state.config_watcher.update_settings(serde_json::from_value(serde_json::json!({ "away:allow": on })).unwrap());
    }

    fn world() -> World {
        let state = crate::server::tests::test_state();
        let cloud = Key::new();
        set_allowed(&state, true);
        let pairing = "w".repeat(32);
        state.mstore.away_offer_insert(&pairing, 1).unwrap();
        let (agent, block, _) = register_defined(&state, "away-session");
        for text in ["first line said", "second line said"] {
            append(&state, &block, &serde_json::json!({ "type": "user", "message": { "role": "user", "content": text } }).to_string());
        }
        let seed: [u8; 32] = ring::rand::generate(&SystemRandom::new()).unwrap().expose();
        let computer = Arc::new(ComputerKey::from_seed(&seed).unwrap());
        let held = Held { keys: vec![cloud.point()], who: (SUB.to_string(), COMPUTER.to_string()), computer: Some(computer.clone()) };
        World { state, cloud, held, computer, agent, pairing }
    }

    struct Run {
        to: mpsc::Sender<String>,
        from: mpsc::Receiver<Outgoing>,
        task: tokio::task::JoinHandle<()>,
        /// The browser's end of the sealed channel, once it has proved its key.
        ch: Option<Sealing>,
        /// Every message the carrier was given, as the carrier saw it.
        raw: Vec<String>,
        /// The computer's public key, as the browser holds it for the pairing.
        computer_key: [u8; 65],
        /// What a person's confirmation at pairing writes into: the computer's store, and the pairing.
        state: AppState,
        pairing: String,
    }

    fn start(w: &World, timing: SessionTiming) -> Run {
        start_with(w, timing, 256)
    }

    /// A session whose carrier takes at most `room` messages before it stops taking any.
    fn start_with(w: &World, timing: SessionTiming, room: usize) -> Run {
        let (to, incoming) = mpsc::channel(16);
        let (outgoing, from) = mpsc::channel(room);
        let (state, held) = (w.state.clone(), Held { keys: w.held.keys.clone(), who: w.held.who.clone(), computer: w.held.computer.clone() });
        let task = tokio::spawn(async move { run_session(&state, AwayLink { incoming, outgoing }, &held, timing).await });
        Run { to, from, task, ch: None, raw: Vec::new(), computer_key: *w.computer.public(), state: w.state.clone(), pairing: w.pairing.clone() }
    }

    impl Run {
        async fn say(&self, v: serde_json::Value) {
            let _ = self.to.send(v.to_string()).await;
        }

        /// What a message from the computer says: a sealed frame is opened with the browser's end of the channel.
        fn read(&mut self, text: String) -> serde_json::Value {
            let m: serde_json::Value = serde_json::from_str(&text).unwrap();
            self.raw.push(text);
            if m["t"] != "sealed" {
                return m;
            }
            let frame = URL_SAFE_NO_PAD.decode(m["c"].as_str().unwrap()).unwrap();
            let plain = self.ch.as_mut().expect("a sealed frame before the proof").open(&frame).expect("a frame that does not open");
            serde_json::from_slice(&plain).unwrap()
        }

        /// The next message, taken as the connector takes it: a piece of an ended view's feed is passed over.
        async fn hear(&mut self) -> serde_json::Value {
            loop {
                let said = timeout(Duration::from_secs(5), self.from.recv()).await.expect("nothing heard in 5 s").expect("session ended without a word");
                if let Some(text) = said.into_text() {
                    return self.read(text);
                }
            }
        }

        /// A sealed frame carrying `v`, not sent.
        fn seal_frame(&mut self, v: serde_json::Value) -> String {
            let frame = self.ch.as_mut().expect("no channel yet").seal(v.to_string().as_bytes()).unwrap();
            serde_json::json!({ "t": "sealed", "c": URL_SAFE_NO_PAD.encode(frame) }).to_string()
        }

        /// Say `v` sealed. Returns the frame as sent.
        async fn say_in(&mut self, v: serde_json::Value) -> String {
            let frame = self.seal_frame(v);
            let _ = self.to.send(frame.clone()).await;
            frame
        }

        async fn say_raw(&self, text: String) {
            let _ = self.to.send(text).await;
        }

        /// The next message that is not an event.
        async fn hear_control(&mut self) -> serde_json::Value {
            loop {
                let m = self.hear().await;
                if m["t"] != "event" {
                    return m;
                }
            }
        }

        /// Nothing but events for `for_ms`; the first other message ends the wait and is returned.
        async fn quiet_for(&mut self, for_ms: u64) -> Option<serde_json::Value> {
            let end = tokio::time::Instant::now() + Duration::from_millis(for_ms);
            loop {
                match timeout(end - tokio::time::Instant::now(), self.from.recv()).await {
                    Err(_) => return None,
                    Ok(None) => return Some(serde_json::json!({ "t": "closed" })),
                    Ok(Some(said)) => {
                        let Some(text) = said.into_text() else { continue };
                        let m = self.read(text);
                        if m["t"] != "event" {
                            return Some(m);
                        }
                    }
                }
            }
        }
    }

    /// hello, challenge, proof as a browser with `key` would, up to what the computer answers after the proof.
    async fn go(w: &World, run: &mut Run, key: &Key, signer: &Key, grant: String) -> serde_json::Value {
        go_agent(run, key, signer, grant, &w.agent).await
    }

    fn b64(bytes: &[u8]) -> String {
        URL_SAFE_NO_PAD.encode(bytes)
    }

    /// A hello as a browser sends it: the grant, its public device key and its ephemeral key. No agent in it.
    fn hello(key: &Key, grant: &str, eph: &BrowserEphemeral) -> serde_json::Value {
        serde_json::json!({ "t": "hello", "grant": grant, "jwk": key.jwk(), "epk": b64(eph.public()) })
    }

    /// The sealed proof frame a browser sends: the agent and a signature over `message`.
    fn proof(ch: &mut Sealing, agent: &str, sig: Vec<u8>) -> String {
        let frame = ch.seal(serde_json::json!({ "t": "proof", "agent": agent, "sig": b64(&sig) }).to_string().as_bytes()).unwrap();
        serde_json::json!({ "t": "sealed", "c": b64(&frame) }).to_string()
    }

    /// hello, challenge, proof for `agent`, signed by `signer`; ends with what the computer answers after the proof. The person has
    /// confirmed the pairing for `key` first, as the check code step does.
    async fn go_agent(run: &mut Run, key: &Key, signer: &Key, grant: String, agent: &str) -> serde_json::Value {
        run.state.mstore.away_confirm(&run.pairing, &key.thumbprint(), 1).unwrap();
        go_unconfirmed(run, key, signer, grant, agent).await
    }

    /// The same without anyone having confirmed the pairing.
    async fn go_unconfirmed(run: &mut Run, key: &Key, signer: &Key, grant: String, agent: &str) -> serde_json::Value {
        let eph = BrowserEphemeral::new();
        let browser_epk = *eph.public();
        run.say(hello(key, &grant, &eph)).await;
        let challenge = run.hear().await;
        assert_eq!(challenge["t"], "challenge", "{challenge}");
        let nonce = URL_SAFE_NO_PAD.decode(challenge["nonce"].as_str().unwrap()).unwrap();
        let computer_epk = URL_SAFE_NO_PAD.decode(challenge["epk"].as_str().unwrap()).unwrap();
        // The browser checks the computer before it sends anything.
        let csig = URL_SAFE_NO_PAD.decode(challenge["csig"].as_str().unwrap()).unwrap();
        assert!(verify_challenge(&run.computer_key, &challenge_message(&nonce, &jti_of(&grant), &browser_epk, &computer_epk), &csig));
        let mut ch = eph.agree(BrowserSide::Browser, &computer_epk, &nonce).unwrap();
        let sig = signer.sign(&proof_message(&nonce, &jti_of(&grant), &browser_epk, &computer_epk, agent));
        let frame = proof(&mut ch, agent, sig);
        run.ch = Some(ch);
        run.say_raw(frame).await;
        run.hear_control().await
    }

    /// The grant's id, read back out of its own token.
    fn jti_of(token: &str) -> String {
        let body = URL_SAFE_NO_PAD.decode(token.split('.').nth(1).unwrap()).unwrap();
        serde_json::from_slice::<serde_json::Value>(&body).unwrap()["jti"].as_str().unwrap().to_string()
    }

    #[tokio::test]
    async fn an_agent_is_found_by_the_name_shown_for_it_as_well_as_the_one_it_is_addressed_by() {
        for name in ["Loap #3", "Loap-3"] {
            let w = world();
            let block = w.state.reactive_handler.get_agent(&w.agent).unwrap().block_id;
            // A fork's automatic name has a space and a number.
            w.state.reactive_handler.register_agent("Loap #3", &block, None).unwrap();
            let browser = Key::new();
            let mut run = start(&w, quick());
            let grant = w.cloud.grant(&w.pairing, SUB, &jti(1), &browser.thumbprint(), 120);
            let answer = go_agent(&mut run, &browser, &browser, grant, name).await;
            assert_eq!(answer["t"], "ready", "{name}: {answer}");
        }
    }

    #[tokio::test]
    async fn a_browser_that_proves_its_key_is_shown_the_agents_conversation() {
        let w = world();
        let browser = Key::new();
        let mut run = start(&w, quick());
        let grant = w.cloud.grant(&w.pairing, SUB, &jti(1), &browser.thumbprint(), 120);
        let answer = go(&w, &mut run, &browser, &browser, grant).await;
        assert_eq!(answer["t"], "ready", "{answer}");
        // The snapshot carries the two lines.
        let mut seen = String::new();
        while !(seen.contains("first line said") && seen.contains("second line said")) {
            let m = run.hear().await;
            assert_eq!(m["t"], "event");
            seen.push_str(m["sse"].as_str().unwrap());
        }
        assert_eq!(w.state.viewer.open_feeds(), 1);
        // And what the agent says next.
        append(&w.state, &w.state.reactive_handler.get_agent(&w.agent).unwrap().block_id, &serde_json::json!({ "type": "assistant", "note": "seventh line said" }).to_string());
        let mut next = String::new();
        // The feed carries each line as a JSON string, so its quotes arrive escaped: look for words, not for a quoted key.
        while !next.contains("seventh line said") {
            next.push_str(run.hear().await["sse"].as_str().unwrap());
        }
        run.say_in(serde_json::json!({ "t": "bye" })).await;
        assert_eq!(run.hear_control().await["t"], "end");
        run.task.await.unwrap();
        assert_eq!(w.state.viewer.open_feeds(), 0, "the view's place is given back");
        // What the carrier saw: the challenge in the clear, then only sealed frames, none with the agent or what it said.
        assert!(run.raw[0].contains("challenge"));
        assert!(run.raw[1..].iter().all(|t| t.starts_with("{\"t\":\"sealed\"")), "{:?}", run.raw);
        assert!(run.raw.iter().all(|t| !t.contains("line said") && !t.contains(&w.agent)));
    }

    #[tokio::test]
    async fn a_browser_that_cannot_sign_with_the_key_its_grant_names_sees_nothing_and_takes_no_place() {
        let w = world();
        let browser = Key::new();
        let thief = Key::new();
        let mut run = start(&w, quick());
        // It holds the real grant (and the real public key) but signs with another key.
        let grant = w.cloud.grant(&w.pairing, SUB, &jti(1), &browser.thumbprint(), 120);
        let answer = go(&w, &mut run, &browser, &thief, grant).await;
        assert_eq!(answer, serde_json::json!({ "t": "end", "reason": "refused" }));
        run.task.await.unwrap();
        assert_eq!(w.state.viewer.open_feeds(), 0);
        // The grant was not spent by that: the real browser can still use it.
        let mut again = start(&w, quick());
        let grant = w.cloud.grant(&w.pairing, SUB, &jti(1), &browser.thumbprint(), 120);
        assert_eq!(go(&w, &mut again, &browser, &browser, grant).await["t"], "ready");
    }

    #[tokio::test]
    async fn a_public_key_that_is_not_the_one_in_the_grant_is_refused_before_any_challenge() {
        let w = world();
        let browser = Key::new();
        let other = Key::new();
        let mut run = start(&w, quick());
        let grant = w.cloud.grant(&w.pairing, SUB, &jti(1), &browser.thumbprint(), 120);
        run.say(hello(&other, &grant, &BrowserEphemeral::new())).await;
        assert_eq!(run.hear().await, serde_json::json!({ "t": "end", "reason": "refused" }));
    }

    #[tokio::test]
    async fn a_grant_from_another_key_account_or_for_a_pairing_made_elsewhere_is_refused() {
        let w = world();
        let browser = Key::new();
        let jkt = browser.thumbprint();
        let hello_with = |grant: String| hello(&browser, &grant, &BrowserEphemeral::new());
        for (n, grant) in [
            (1, Key::new().grant(&w.pairing, SUB, &jti(1), &jkt, 120)),
            (2, w.cloud.grant(&w.pairing, "someone-else", &jti(2), &jkt, 120)),
            (3, "not-a-grant".to_string()),
        ] {
            let mut run = start(&w, quick());
            run.say(hello_with(grant)).await;
            assert_eq!(run.hear().await, serde_json::json!({ "t": "end", "reason": "refused" }), "case {n}");
        }
        // A grant that verifies, for a pairing this computer's own offer never made: refused after the proof, with no place taken.
        let mut run = start(&w, quick());
        let grant = w.cloud.grant(&"x".repeat(32), SUB, &jti(4), &jkt, 120);
        assert_eq!(go(&w, &mut run, &browser, &browser, grant).await, serde_json::json!({ "t": "end", "reason": "refused" }));
        assert_eq!(w.state.viewer.open_feeds(), 0);
    }

    #[tokio::test]
    async fn nothing_is_let_in_with_the_setting_off_or_for_an_unknown_agent_or_without_a_hello_or_a_proof_in_time() {
        let w = world();
        let browser = Key::new();
        let jkt = browser.thumbprint();
        // No hello at all.
        let mut run = start(&w, quick());
        assert_eq!(run.hear().await, serde_json::json!({ "t": "end", "reason": "refused" }));
        // An agent that does not exist is not told apart from one that does until the key is proved: the first answer is the same.
        let mut run = start(&w, quick());
        let grant = w.cloud.grant(&w.pairing, SUB, &jti(1), &jkt, 120);
        assert_eq!(go_agent(&mut run, &browser, &browser, grant, "nobody-here").await, serde_json::json!({ "t": "end", "reason": "refused" }), "refused only after a proof that verifies");
        // A hello and then silence.
        let mut run = start(&w, quick());
        run.say(hello(&browser, &w.cloud.grant(&w.pairing, SUB, &jti(2), &jkt, 120), &BrowserEphemeral::new())).await;
        assert_eq!(run.hear().await["t"], "challenge");
        assert_eq!(run.hear().await["reason"], "refused");
        // The setting off.
        set_allowed(&w.state, false);
        let mut run = start(&w, quick());
        let grant = w.cloud.grant(&w.pairing, SUB, &jti(3), &jkt, 120);
        run.say(hello(&browser, &grant, &BrowserEphemeral::new())).await;
        assert_eq!(run.hear().await["reason"], "refused");
        assert_eq!(w.state.viewer.open_feeds(), 0);
    }

    #[tokio::test]
    async fn the_setting_turned_off_or_a_disconnect_ends_a_view_that_is_running() {
        let w = world();
        let browser = Key::new();
        for (n, how) in ["setting", "disconnect"].into_iter().enumerate() {
            set_allowed(&w.state, true);
            let mut run = start(&w, quick());
            let grant = w.cloud.grant(&w.pairing, SUB, &jti(10 + n as u32), &browser.thumbprint(), 120);
            assert_eq!(go(&w, &mut run, &browser, &browser, grant).await["t"], "ready", "{how}");
            if how == "setting" {
                set_allowed(&w.state, false);
            } else {
                w.state.mstore.away_offer_end(&w.pairing, 5).unwrap();
                w.state.viewer.away_end(&w.pairing);
            }
            let end = run.quiet_for(3000).await.expect("the view did not end");
            assert_eq!(end, serde_json::json!({ "t": "end", "reason": "ended" }), "{how}");
            run.task.await.unwrap();
            assert_eq!(w.state.viewer.open_feeds(), 0, "{how}");
        }
    }

    #[tokio::test]
    async fn a_grant_that_runs_out_ends_the_view_unless_a_fresh_one_arrives() {
        let w = world();
        let browser = Key::new();
        let jkt = browser.thumbprint();
        // No renewal: it ends with its grant.
        let mut run = start(&w, quick());
        let grant = w.cloud.grant(&w.pairing, SUB, &jti(1), &jkt, 2);
        assert_eq!(go(&w, &mut run, &browser, &browser, grant).await["t"], "ready");
        let end = run.quiet_for(4000).await.expect("the view outlived its grant");
        assert_eq!(end, serde_json::json!({ "t": "end", "reason": "ended" }));
        // A fresh grant for the same pairing keeps it going past the first one's end.
        let mut run = start(&w, quick());
        let grant = w.cloud.grant(&w.pairing, SUB, &jti(2), &jkt, 2);
        assert_eq!(go(&w, &mut run, &browser, &browser, grant).await["t"], "ready");
        run.say_in(serde_json::json!({ "t": "grant", "grant": w.cloud.grant(&w.pairing, SUB, &jti(3), &jkt, 120) })).await;
        assert_eq!(run.quiet_for(3000).await, None, "renewed, it goes on");
        // A renewal that does not verify ends it.
        run.say_in(serde_json::json!({ "t": "grant", "grant": w.cloud.grant(&w.pairing, "someone-else", &jti(4), &jkt, 120) })).await;
        assert_eq!(run.quiet_for(3000).await, Some(serde_json::json!({ "t": "end", "reason": "ended" })));
    }

    #[tokio::test]
    async fn a_renewal_bound_to_another_browser_key_ends_the_view() {
        let w = world();
        let browser = Key::new();
        let other = Key::new();
        let mut run = start(&w, quick());
        let grant = w.cloud.grant(&w.pairing, SUB, &jti(1), &browser.thumbprint(), 120);
        assert_eq!(go(&w, &mut run, &browser, &browser, grant).await["t"], "ready");
        // A real grant for the same pairing and account, bound to a key that never proved itself here.
        run.say_in(serde_json::json!({ "t": "grant", "grant": w.cloud.grant(&w.pairing, SUB, &jti(2), &other.thumbprint(), 120) })).await;
        assert_eq!(run.quiet_for(3000).await, Some(serde_json::json!({ "t": "end", "reason": "ended" })));
    }

    #[tokio::test]
    async fn a_carrier_that_stops_taking_messages_does_not_keep_a_view_open_past_a_disconnect() {
        let w = world();
        let browser = Key::new();
        // Room for two messages, and a send wait far longer than the test: only the cancel can end it.
        let timing = SessionTiming { send: Duration::from_secs(30), ..quick() };
        let mut run = start_with(&w, timing, 2);
        let grant = w.cloud.grant(&w.pairing, SUB, &jti(1), &browser.thumbprint(), 120);
        assert_eq!(go(&w, &mut run, &browser, &browser, grant).await["t"], "ready");
        // The carrier now takes nothing more: the feed's events fill the channel and the next send waits.
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert_eq!(w.state.viewer.open_feeds(), 1);
        w.state.mstore.away_offer_end(&w.pairing, 5).unwrap();
        w.state.viewer.away_end(&w.pairing);
        // The view's place is given back at once, while the carrier still takes nothing: the last word waits for it, not the place.
        let end = tokio::time::Instant::now() + Duration::from_secs(3);
        while w.state.viewer.open_feeds() != 0 {
            assert!(tokio::time::Instant::now() < end, "the view was still open");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        // The carrier takes messages again: the pieces left waiting are not written, and the last word still opens at the
        // browser's end, so nothing it was waiting for is missing.
        assert_eq!(run.hear_control().await, serde_json::json!({ "t": "end", "reason": "ended" }));
        timeout(Duration::from_secs(3), run.task).await.expect("the session did not return").unwrap();
    }

    #[tokio::test]
    async fn a_feed_that_ends_by_itself_says_why_before_the_last_word() {
        let w = world();
        let browser = Key::new();
        // Room for one message, as the connector gives.
        let mut run = start_with(&w, quick(), 1);
        let grant = w.cloud.grant(&w.pairing, SUB, &jti(1), &browser.thumbprint(), 120);
        assert_eq!(go(&w, &mut run, &browser, &browser, grant).await["t"], "ready");
        let block_id = w.state.reactive_handler.get_agent(&w.agent).unwrap().block_id;
        let block = w.state.mstore.get::<crate::backend::obj::Block>(&block_id).unwrap().unwrap();
        let def_id = crate::backend::obj::meta_get_string(&block.meta, "agentId", "");
        assert!(w.state.mstore.agent_hide_from_devices_set(&def_id, true).unwrap());
        let mut said = String::new();
        let last = loop {
            let m = run.hear().await;
            if m["t"] != "event" {
                break m;
            }
            said.push_str(m["sse"].as_str().unwrap());
        };
        assert_eq!(last, serde_json::json!({ "t": "end", "reason": "ended" }));
        assert!(said.ends_with("event: reset\ndata: {\"reason\":\"hidden\"}\n\n"), "the reason was not heard: {said}");
    }

    #[tokio::test]
    async fn one_grant_opens_one_view_and_another_message_from_the_browser_ends_it() {
        let w = world();
        let browser = Key::new();
        let jkt = browser.thumbprint();
        let mut first = start(&w, quick());
        let grant = w.cloud.grant(&w.pairing, SUB, &jti(1), &jkt, 120);
        assert_eq!(go(&w, &mut first, &browser, &browser, grant.clone()).await["t"], "ready");
        // The same grant, proved again by a second session: refused.
        let mut second = start(&w, quick());
        assert_eq!(go(&w, &mut second, &browser, &browser, grant).await, serde_json::json!({ "t": "end", "reason": "refused" }));
        // Anything but a fresh grant, from a browser already watching, ends the view: there is no way to ask for more.
        first.say(serde_json::json!({ "t": "hello", "grant": "x", "jwk": {}, "epk": "y" })).await;
        assert_eq!(first.quiet_for(3000).await, Some(serde_json::json!({ "t": "end", "reason": "ended" })));
        let mut third = start(&w, quick());
        let grant = w.cloud.grant(&w.pairing, SUB, &jti(2), &jkt, 120);
        assert_eq!(go(&w, &mut third, &browser, &browser, grant).await["t"], "ready");
        third.say_in(serde_json::json!({ "t": "send", "text": "run this" })).await;
        assert_eq!(third.quiet_for(3000).await, Some(serde_json::json!({ "t": "end", "reason": "ended" })), "no message sends to the agent");
    }

    #[tokio::test]
    async fn a_hello_without_a_usable_ephemeral_key_is_refused_and_the_agent_is_never_named_in_the_clear() {
        let w = world();
        let browser = Key::new();
        let grant = w.cloud.grant(&w.pairing, SUB, &jti(1), &browser.thumbprint(), 120);
        for (n, epk) in [(1, "".to_string()), (2, b64(&[4u8; 65])), (3, b64(&[4u8; 10]))] {
            let mut run = start(&w, quick());
            run.say(serde_json::json!({ "t": "hello", "grant": grant, "jwk": browser.jwk(), "epk": epk })).await;
            assert_eq!(run.hear().await, serde_json::json!({ "t": "end", "reason": "refused" }), "case {n}");
        }
        // A hello that names the agent is not a hello: the carrier is not given that to read.
        let mut run = start(&w, quick());
        let eph = BrowserEphemeral::new();
        run.say(serde_json::json!({ "t": "hello", "grant": grant, "jwk": browser.jwk(), "epk": b64(eph.public()), "agent": w.agent })).await;
        assert_eq!(run.hear().await, serde_json::json!({ "t": "end", "reason": "refused" }));
    }

    #[tokio::test]
    async fn a_pairing_the_person_has_not_confirmed_for_this_browsers_key_lets_nobody_in() {
        let w = world();
        let browser = Key::new();
        let other = Key::new();
        let jkt = browser.thumbprint();
        // Not confirmed at all: refused after the proof, with no place taken, and the grant is not spent.
        let mut run = start(&w, quick());
        let grant = w.cloud.grant(&w.pairing, SUB, &jti(1), &jkt, 120);
        assert_eq!(go_unconfirmed(&mut run, &browser, &browser, grant, &w.agent).await, serde_json::json!({ "t": "end", "reason": "refused" }));
        assert_eq!(w.state.viewer.open_feeds(), 0);
        // Confirmed for another browser's key: this one, with a real grant of the same pairing, is still refused.
        assert!(w.state.mstore.away_confirm(&w.pairing, &other.thumbprint(), 2).unwrap());
        let mut run = start(&w, quick());
        let grant = w.cloud.grant(&w.pairing, SUB, &jti(1), &jkt, 120);
        assert_eq!(go_unconfirmed(&mut run, &browser, &browser, grant, &w.agent).await, serde_json::json!({ "t": "end", "reason": "refused" }));
        assert_eq!(w.state.viewer.open_feeds(), 0);
        // The browser the person confirmed is let in.
        let mut run = start(&w, quick());
        let grant = w.cloud.grant(&w.pairing, SUB, &jti(2), &other.thumbprint(), 120);
        assert_eq!(go_unconfirmed(&mut run, &other, &other, grant, &w.agent).await["t"], "ready");
    }

    #[tokio::test]
    async fn the_challenge_is_signed_by_the_computers_key_and_a_computer_with_no_key_lets_nobody_in() {
        let w = world();
        let browser = Key::new();
        let jkt = browser.thumbprint();
        let eph = BrowserEphemeral::new();
        let mut run = start(&w, quick());
        let grant = w.cloud.grant(&w.pairing, SUB, &jti(1), &jkt, 120);
        run.say(hello(&browser, &grant, &eph)).await;
        let challenge = run.hear().await;
        let nonce = URL_SAFE_NO_PAD.decode(challenge["nonce"].as_str().unwrap()).unwrap();
        let computer_epk = URL_SAFE_NO_PAD.decode(challenge["epk"].as_str().unwrap()).unwrap();
        let csig = URL_SAFE_NO_PAD.decode(challenge["csig"].as_str().unwrap()).unwrap();
        let message = challenge_message(&nonce, &jti_of(&grant), eph.public(), &computer_epk);
        assert!(verify_challenge(w.computer.public(), &message, &csig));
        // Not another computer's key, and not over another session's keys: a browser that checks refuses a carrier's own challenge.
        let seed: [u8; 32] = ring::rand::generate(&SystemRandom::new()).unwrap().expose();
        assert!(!verify_challenge(ComputerKey::from_seed(&seed).unwrap().public(), &message, &csig));
        assert!(!verify_challenge(w.computer.public(), &challenge_message(&nonce, &jti_of(&grant), BrowserEphemeral::new().public(), &computer_epk), &csig));
        // A computer with no key of its own refuses before any challenge.
        let (to, incoming) = mpsc::channel(16);
        let (outgoing, mut from) = mpsc::channel(16);
        let held = Held { keys: w.held.keys.clone(), who: w.held.who.clone(), computer: None };
        let state = w.state.clone();
        let task = tokio::spawn(async move { run_session(&state, AwayLink { incoming, outgoing }, &held, quick()).await });
        to.send(hello(&browser, &w.cloud.grant(&w.pairing, SUB, &jti(2), &jkt, 120), &BrowserEphemeral::new()).to_string()).await.unwrap();
        let said: serde_json::Value = serde_json::from_str(&from.recv().await.unwrap().into_text().unwrap()).unwrap();
        assert_eq!(said, serde_json::json!({ "t": "end", "reason": "refused" }));
        task.await.unwrap();
    }

    #[tokio::test]
    async fn a_carrier_that_swaps_an_ephemeral_key_cannot_have_a_proof_accepted() {
        let w = world();
        let browser = Key::new();
        let grant = w.cloud.grant(&w.pairing, SUB, &jti(1), &browser.thumbprint(), 120);
        // The carrier gives the computer its own key in place of the browser's: the browser's sealed proof does not open there.
        let mut run = start(&w, quick());
        let (eph, carrier) = (BrowserEphemeral::new(), BrowserEphemeral::new());
        run.say(serde_json::json!({ "t": "hello", "grant": grant, "jwk": browser.jwk(), "epk": b64(carrier.public()) })).await;
        let challenge = run.hear().await;
        let nonce = URL_SAFE_NO_PAD.decode(challenge["nonce"].as_str().unwrap()).unwrap();
        let computer_epk = URL_SAFE_NO_PAD.decode(challenge["epk"].as_str().unwrap()).unwrap();
        let browser_epk = *eph.public();
        let mut ch = eph.agree(BrowserSide::Browser, &computer_epk, &nonce).unwrap();
        let sig = browser.sign(&proof_message(&nonce, &jti_of(&grant), &browser_epk, &computer_epk, &w.agent));
        run.say_raw(proof(&mut ch, &w.agent, sig)).await;
        assert_eq!(run.hear().await, serde_json::json!({ "t": "end", "reason": "refused" }));
        assert_eq!(w.state.viewer.open_feeds(), 0);
        // A proof that opens (the carrier relayed keys faithfully) but was signed over other keys than the ones in this session.
        let mut run = start(&w, quick());
        let grant = w.cloud.grant(&w.pairing, SUB, &jti(2), &browser.thumbprint(), 120);
        let eph = BrowserEphemeral::new();
        run.say(hello(&browser, &grant, &eph)).await;
        let challenge = run.hear().await;
        let nonce = URL_SAFE_NO_PAD.decode(challenge["nonce"].as_str().unwrap()).unwrap();
        let computer_epk = URL_SAFE_NO_PAD.decode(challenge["epk"].as_str().unwrap()).unwrap();
        let mut ch = eph.agree(BrowserSide::Browser, &computer_epk, &nonce).unwrap();
        let elsewhere = BrowserEphemeral::new();
        let sig = browser.sign(&proof_message(&nonce, &jti_of(&grant), elsewhere.public(), &computer_epk, &w.agent));
        run.say_raw(proof(&mut ch, &w.agent, sig)).await;
        assert_eq!(run.hear().await, serde_json::json!({ "t": "end", "reason": "refused" }));
        assert_eq!(w.state.viewer.open_feeds(), 0);
    }

    #[tokio::test]
    async fn a_frame_that_is_in_the_clear_repeated_reordered_or_changed_ends_a_running_view() {
        let w = world();
        let browser = Key::new();
        let jkt = browser.thumbprint();
        let renewal = |n: u32| serde_json::json!({ "t": "grant", "grant": w.cloud.grant(&w.pairing, SUB, &jti(n), &jkt, 120) });
        for (n, how) in ["clear", "repeat", "reorder", "changed"].into_iter().enumerate() {
            let mut run = start(&w, quick());
            let grant = w.cloud.grant(&w.pairing, SUB, &jti(20 + n as u32), &jkt, 120);
            assert_eq!(go(&w, &mut run, &browser, &browser, grant).await["t"], "ready", "{how}");
            match how {
                "clear" => run.say(renewal(30)).await,
                "repeat" => {
                    let frame = run.say_in(renewal(31)).await;
                    assert_eq!(run.quiet_for(500).await, None, "a fresh frame is taken");
                    run.say_raw(frame).await;
                }
                "reorder" => {
                    let (first, second) = (run.seal_frame(renewal(32)), run.seal_frame(renewal(33)));
                    let _ = first;
                    run.say_raw(second).await;
                }
                _ => {
                    let mut frame = run.seal_frame(renewal(34));
                    let at = frame.len() - 6;
                    let swap = if &frame[at..at + 1] == "A" { "B" } else { "A" };
                    frame.replace_range(at..at + 1, swap);
                    run.say_raw(frame).await;
                }
            }
            assert_eq!(run.quiet_for(3000).await, Some(serde_json::json!({ "t": "end", "reason": "ended" })), "{how}");
            run.task.await.unwrap();
            assert_eq!(w.state.viewer.open_feeds(), 0, "{how}");
        }
    }

    /// A session behind the connector, over a connection whose writes can be held. `written` is every write begun.
    fn start_held(w: &World) -> (Run, Arc<std::sync::atomic::AtomicBool>, Arc<tokio::sync::Semaphore>, Arc<std::sync::Mutex<Vec<String>>>) {
        use crate::server::app_api::away_connector::bridge;
        use futures_util::{sink, stream};
        use std::sync::atomic::{AtomicBool, Ordering};
        use tokio_tungstenite::tungstenite::Message;

        let (to, from_browser) = mpsc::channel::<String>(16);
        let (to_browser, from) = mpsc::channel::<Outgoing>(256);
        let held_now = Arc::new(AtomicBool::new(false));
        let gate = Arc::new(tokio::sync::Semaphore::new(0));
        let written = Arc::new(std::sync::Mutex::new(Vec::new()));
        let read = stream::unfold(from_browser, |mut rx| async move {
            rx.recv().await.map(|text| (Ok::<_, std::convert::Infallible>(Message::Text(text.into())), rx))
        });
        let (h, g, seen) = (held_now.clone(), gate.clone(), written.clone());
        let write = sink::unfold((), move |(), m: Message| {
            let (h, g, seen, to_browser) = (h.clone(), g.clone(), seen.clone(), to_browser.clone());
            async move {
                let text = m.into_text().unwrap().to_string();
                // The connector's own words are not the session's.
                if !text.starts_with("{\"relay\"") {
                    seen.lock().unwrap().push(text.clone());
                    if h.load(Ordering::SeqCst) {
                        g.acquire().await.unwrap().forget();
                    }
                    let _ = to_browser.send(Outgoing::Word(text)).await;
                }
                Ok::<(), std::convert::Infallible>(())
            }
        });
        let (state, held) = (w.state.clone(), Held { keys: w.held.keys.clone(), who: w.held.who.clone(), computer: w.held.computer.clone() });
        let timing = SessionTiming { send: Duration::from_secs(30), ..quick() };
        let task = tokio::spawn(async move {
            bridge(Box::pin(read), Box::pin(write), Duration::from_secs(600), Duration::from_secs(30), |link| async move {
                run_session(&state, link, &held, timing).await
            })
            .await
        });
        let run = Run { to, from, task, ch: None, raw: Vec::new(), computer_key: *w.computer.public(), state: w.state.clone(), pairing: w.pairing.clone() };
        (run, held_now, gate, written)
    }

    #[tokio::test]
    async fn a_write_that_does_not_finish_does_not_hold_a_view_open_and_no_feed_is_written_after_it_ends() {
        for how in ["setting off", "disconnect"] {
            let w = world();
            let browser = Key::new();
            let (mut run, held_now, gate, written) = start_held(&w);
            let grant = w.cloud.grant(&w.pairing, SUB, &jti(1), &browser.thumbprint(), 120);
            assert_eq!(go(&w, &mut run, &browser, &browser, grant).await["t"], "ready", "{how}");
            // The snapshot is out; from here no write finishes until it is let.
            assert_eq!(run.quiet_for(500).await, None, "{how}");
            held_now.store(true, std::sync::atomic::Ordering::SeqCst);
            let before = written.lock().unwrap().len();
            let block = w.state.reactive_handler.get_agent(&w.agent).unwrap().block_id;
            for n in 0..6 {
                append(&w.state, &block, &serde_json::json!({ "type": "assistant", "note": format!("{n} {}", "long ".repeat(4000)) }).to_string());
            }
            tokio::time::sleep(Duration::from_millis(600)).await;
            assert_eq!(written.lock().unwrap().len(), before + 1, "{how}: one write is under way");
            if how == "setting off" {
                set_allowed(&w.state, false);
            } else {
                w.state.mstore.away_offer_end(&w.pairing, 5).unwrap();
                w.state.viewer.away_end(&w.pairing);
            }
            let end = tokio::time::Instant::now() + Duration::from_secs(2);
            while w.state.viewer.open_feeds() != 0 {
                assert!(tokio::time::Instant::now() < end, "{how}: the view was still open");
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
            assert_eq!(written.lock().unwrap().len(), before + 1, "{how}: nothing more was begun");
            gate.add_permits(100);
            timeout(Duration::from_secs(5), run.task).await.expect("the session did not return").unwrap();
            // The write that was under way, then only the end.
            assert_eq!(written.lock().unwrap().len(), before + 2, "{how}");
        }
    }

    #[tokio::test]
    async fn two_frames_from_the_browser_that_arrive_swapped_do_not_end_the_view() {
        let w = world();
        let browser = Key::new();
        let jkt = browser.thumbprint();
        let renewal = |n: u32| serde_json::json!({ "t": "grant", "grant": w.cloud.grant(&w.pairing, SUB, &jti(n), &jkt, 120) });
        let mut run = start(&w, quick());
        let grant = w.cloud.grant(&w.pairing, SUB, &jti(1), &jkt, 120);
        assert_eq!(go(&w, &mut run, &browser, &browser, grant).await["t"], "ready");
        let (first, second) = (run.seal_frame(renewal(2)), run.seal_frame(renewal(3)));
        run.say_raw(second).await;
        run.say_raw(first).await;
        assert_eq!(run.quiet_for(1500).await, None, "the view goes on, past the time a gap is waited for");
        assert_eq!(w.state.viewer.open_feeds(), 1);
    }

    #[test]
    fn a_long_text_is_split_in_order_without_cutting_a_character() {
        let text = "é".repeat(10) + "tail";
        let split: Vec<&str> = pieces(&text, 7).collect();
        assert!(split.iter().all(|p| p.len() <= 7 && !p.is_empty()), "{split:?}");
        assert_eq!(split.concat(), text);
        assert_eq!(pieces("", 7).count(), 0);
    }

    #[tokio::test]
    async fn a_watching_browser_is_in_the_hosts_strip_and_stop_viewing_ends_it_and_keeps_it_out_until_allowed_again() {
        use crate::server::app_api::viewer::{stop_watching_impl, watching_impl};
        let w = world();
        let browser = Key::new();
        let jkt = browser.thumbprint();
        let mut run = start(&w, quick());
        let grant = w.cloud.grant(&w.pairing, SUB, &jti(1), &jkt, 120);
        assert_eq!(go(&w, &mut run, &browser, &browser, grant).await["t"], "ready");
        let watching = watching_impl(&w.state).unwrap().watching;
        assert_eq!(watching.len(), 1, "{watching:?}");
        let device_id = format!("away:{}", w.pairing);
        assert_eq!((watching[0].device_id.as_str(), watching[0].device_kind.as_str()), (device_id.as_str(), "away"));
        assert_eq!(watching[0].agent, w.state.reactive_handler.get_agent(&w.agent).unwrap().agent_id);

        // Stop viewing: the view ends now, and the next one is refused.
        assert_eq!(stop_watching_impl(&w.state, &device_id, false).unwrap().feeds_closed, 1);
        assert_eq!(run.quiet_for(3000).await, Some(serde_json::json!({ "t": "end", "reason": "ended" })));
        let mut again = start(&w, quick());
        let grant = w.cloud.grant(&w.pairing, SUB, &jti(2), &jkt, 120);
        assert_eq!(go(&w, &mut again, &browser, &browser, grant).await, serde_json::json!({ "t": "end", "reason": "refused" }));
        // Allowed again: it can watch.
        stop_watching_impl(&w.state, &device_id, true).unwrap();
        let mut back = start(&w, quick());
        let grant = w.cloud.grant(&w.pairing, SUB, &jti(3), &jkt, 120);
        assert_eq!(go(&w, &mut back, &browser, &browser, grant).await["t"], "ready");
        // A pairing this computer did not make is neither listed nor stopped.
        assert!(stop_watching_impl(&w.state, &format!("away:{}", "z".repeat(32)), false).is_err());
    }
}
