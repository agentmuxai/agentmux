// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Who may read the fleet feed (`GET /agentmux/fleet` and `/agentmux/fleet/events`; `SPEC_LAN_PEOPLE_AND_PAIRING_CODE_GATE` sections 5.1, 5.2
//! and 10). The feed lists the agents of this machine and where each runs, so it is gated like the other routes that name them:
//!
//! - an install of my own fleet (`account`, `paired-own`, `legacy`) reads the whole feed;
//! - a device paired with this machine through the viewer pairing, which sends its viewer token, reads the minimal feed (names, where each
//!   runs and each one's state);
//! - a paired device whose viewing this machine's person stopped, or a computer while other computers aren't let in, is told that, with
//!   the reason the viewer's own routes give; it is never told it is not paired, which would make it forget the pairing;
//! - another person's machine is told nothing is shared with it yet, until sharing filters the answer;
//! - anyone else (an unpaired install, a request with no envelope that is not a paired device) is refused once the grace of section 10 has
//!   ended. Until then it reads the minimal feed and the first such request of the day is logged with the reason, so a machine that
//!   still needs pairing or an upgrade can be found while it keeps working.

use axum::http::{header, HeaderMap, StatusCode};

use axum::response::{IntoResponse, Response};
use axum::Json;

use super::classify::{grace_open, Classified};
use super::layer::{forbidden, FleetView};
use crate::backend::lan::gate::{PeerState, NOT_PAIRED};
use crate::backend::reactive::types::LanOrigin;
use crate::backend::viewer::FeedRefused;
use crate::server::AppState;

/// What the feed's caller is, as far as this route can tell.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Caller {
    /// An install of my own fleet.
    OwnFleet,
    /// A device paired through the viewer pairing, with its token.
    PairedDevice,
    /// Another person's paired machine.
    PairedPerson,
    /// A paired computer while this machine's person doesn't let other computers watch.
    ShutOut,
    /// A paired device whose viewing this machine's person stopped; it stays paired.
    Stopped,
    /// A device token that could not be looked up now.
    Unread,
    /// Anyone else; the sentence is why, for the person on the sending machine.
    Unproven(String),
}

/// The answer to a request for the feed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Answer {
    /// The feed, whole or minimal.
    View { minimal: bool },
    /// The feed with the minimal view, for a caller that would be refused but is covered by the grace; the reason is logged.
    Excused { why: String },
    /// Not answered, with the sentence.
    Refuse(String),
    /// Not answered while this machine's person has stopped the device's viewing.
    Stopped,
    /// Not answered while other computers aren't let in.
    ComputersOff,
    /// Not answered now; the same request may be answered later.
    TryAgain,
}

/// The rule, as a function of who asks and whether the grace still runs.
pub(crate) fn decide(caller: &Caller, grace_open: bool) -> Answer {
    match caller {
        Caller::OwnFleet => Answer::View { minimal: false },
        Caller::PairedDevice => Answer::View { minimal: true },
        Caller::PairedPerson => Answer::Refuse("nothing is shared with this machine yet".to_string()),
        Caller::ShutOut => Answer::ComputersOff,
        Caller::Stopped => Answer::Stopped,
        Caller::Unread => Answer::TryAgain,
        Caller::Unproven(why) if grace_open => Answer::Excused { why: why.clone() },
        Caller::Unproven(why) if why.is_empty() => Answer::Refuse(NOT_PAIRED.to_string()),
        Caller::Unproven(why) => Answer::Refuse(format!("{NOT_PAIRED}: {why}")),
    }
}

/// Who asks, from what the gate learned of the request. `trusted_origin` says the state in `classified` rests on something the sender proved (an
/// install envelope) or on the grace for a host from before envelopes; a request with neither has no state of its own to read.
pub(crate) fn caller_of(classified: &Classified, trusted_origin: bool, device: bool) -> Caller {
    if trusted_origin {
        match classified.state {
            PeerState::Account | PeerState::PairedOwn | PeerState::Legacy => return Caller::OwnFleet,
            PeerState::PairedPerson => return Caller::PairedPerson,
            PeerState::Unpaired => {}
        }
    }
    if device {
        return Caller::PairedDevice;
    }
    Caller::Unproven(classified.why.clone())
}

/// The caller the viewer token in `authorization` makes: a device paired with this machine, told apart when its
/// viewing is stopped or it is a computer that is not let in now (`http_viewer_computers::device_admitted`, as the
/// viewer's own routes ask). `None` for anything else.
fn token_caller(state: &AppState, authorization: Option<&str>) -> Option<Caller> {
    let Some(token) = authorization
        .and_then(|v| v.strip_prefix("Bearer "))
        .map(str::trim)
        .filter(|t| t.starts_with(crate::backend::viewer::pairing::TOKEN_PREFIX))
    else {
        return None;
    };
    let hash = crate::backend::viewer::pairing::token_hash(token);
    let Ok(devices) = state.mstore.viewer_device_token_hashes() else { return Some(Caller::Unread) };
    let mut found = None;
    // Every stored hash is compared, so the time taken does not say which one matched.
    for (id, stored) in devices {
        if agentmux_common::secret_eq::secret_eq(stored.as_bytes(), hash.as_bytes()) {
            found = Some(id);
        }
    }
    let id = found?;
    if state.viewer.viewing_stopped(&id) {
        return Some(Caller::Stopped);
    }
    Some(if crate::server::http_viewer_computers::device_admitted(state, &id) { Caller::PairedDevice } else { Caller::ShutOut })
}

/// The view of the feed this request gets, or the refusal. `classified` is what the gate made of the request's origin.
pub(crate) fn view_for(state: &AppState, origin: &LanOrigin, classified: &Classified, peer_ip: Option<std::net::IpAddr>, headers: &HeaderMap) -> Result<FleetView, Response> {
    let now = agentmux_common::time::now_secs();
    let trusted_origin = matches!(origin, LanOrigin::Install(_) | LanOrigin::OldHost);
    let mut caller = caller_of(classified, trusted_origin, false);
    if matches!(caller, Caller::Unproven(_)) {
        if let Some(device) = token_caller(state, headers.get(header::AUTHORIZATION).and_then(|v| v.to_str().ok())) {
            caller = device;
        }
    }
    let grace = state.mstore.wan_identity().or_else(crate::backend::storage::wan_identity::global).is_some_and(|w| grace_open(&w, now));
    let install = if let LanOrigin::Install(id) = origin { id.as_str() } else { "" };
    match decide(&caller, grace) {
        Answer::View { minimal } => Ok(FleetView { minimal }),
        Answer::Excused { why } => {
            let who = if install.is_empty() { peer_ip.map_or_else(|| "unknown".to_string(), |ip| ip.to_string()) } else { install.to_string() };
            note_excused(&who, &why, now);
            Ok(FleetView { minimal: true })
        }
        Answer::Refuse(why) => Err(forbidden(install, &why)),
        Answer::Stopped => Err(crate::server::http_viewer::feed_refused(FeedRefused::Stopped)),
        Answer::ComputersOff => Err(crate::server::http_viewer_computers::refused()),
        Answer::TryAgain => {
            let body = serde_json::json!({ "error": "the paired device could not be read; try again" });
            Err((StatusCode::SERVICE_UNAVAILABLE, Json(body)).into_response())
        }
    }
}

/// What a request that opened the event stream carried, so the stream can ask again whether its caller would still be answered: the stream
/// outlives the request, and the grace ends, a device is unpaired and an install is unpaired while it runs.
#[derive(Clone, Debug)]
pub(crate) struct Recheck {
    origin: LanOrigin,
    peer_ip: Option<std::net::IpAddr>,
    authorization: Option<String>,
}

impl Recheck {
    pub(crate) fn of(origin: &LanOrigin, peer_ip: Option<std::net::IpAddr>, headers: &HeaderMap) -> Self {
        Self { origin: origin.clone(), peer_ip, authorization: headers.get(header::AUTHORIZATION).and_then(|v| v.to_str().ok()).map(str::to_string) }
    }
}

/// Whether the caller of `recheck` would be answered now: the same rule as when its request came, over what is true now.
pub(crate) async fn admitted(state: &AppState, recheck: &Recheck) -> bool {
    let now = agentmux_common::time::now_secs();
    let grace = state.mstore.wan_identity().or_else(crate::backend::storage::wan_identity::global).is_some_and(|w| grace_open(&w, now));
    // A host from before envelopes is excused only while the grace runs.
    if recheck.origin == LanOrigin::OldHost && !grace {
        return false;
    }
    let classified = match &recheck.origin {
        LanOrigin::Install(id) => super::classify::classify_from(state, id, recheck.peer_ip).await,
        LanOrigin::OldHost => Classified { state: PeerState::Legacy, why: String::new(), pairing: None },
        _ => Classified { state: PeerState::Unpaired, why: String::new(), pairing: None },
    };
    let trusted_origin = matches!(recheck.origin, LanOrigin::Install(_) | LanOrigin::OldHost);
    let mut caller = caller_of(&classified, trusted_origin, false);
    if matches!(caller, Caller::Unproven(_)) {
        if let Some(device) = token_caller(state, recheck.authorization.as_deref()) {
            caller = device;
        }
    }
    matches!(decide(&caller, grace), Answer::View { .. } | Answer::Excused { .. })
}

/// How often an open event stream asks again whether its caller would still be answered.
pub(crate) const RECHECK_EVERY: std::time::Duration = std::time::Duration::from_secs(30);

/// `stream`, ended as soon as a look every `every` finds that its caller would no longer be answered. The caller reconnects and is told why.
pub(crate) fn while_admitted<S>(stream: S, state: AppState, recheck: Recheck, every: std::time::Duration) -> impl futures_util::Stream<Item = S::Item> + Send + 'static
where
    S: futures_util::Stream + Send + 'static,
    S::Item: Send + 'static,
{
    use futures_util::StreamExt;
    async_stream::stream! {
        let mut stream = Box::pin(stream);
        let mut look = tokio::time::interval_at(tokio::time::Instant::now() + every, every);
        look.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            tokio::select! {
                item = stream.next() => match item {
                    Some(item) => yield item,
                    None => break,
                },
                _ = look.tick() => {
                    if !admitted(&state, &recheck).await {
                        break;
                    }
                }
            }
        }
    }
}

static EXCUSED_LOGGED: std::sync::LazyLock<std::sync::Mutex<std::collections::HashMap<String, i64>>> = std::sync::LazyLock::new(Default::default);
const MAX_LOGGED: usize = 512;

/// Say once per caller per day that the feed was read by someone who would be refused after the grace, and why. Whether it was said.
pub(crate) fn note_excused(who: &str, why: &str, now: i64) -> bool {
    let day = now / 86_400;
    let mut seen = EXCUSED_LOGGED.lock().unwrap_or_else(|e| e.into_inner());
    if seen.get(who) == Some(&day) {
        return false;
    }
    if seen.len() >= MAX_LOGGED {
        seen.clear();
    }
    seen.insert(who.to_string(), day);
    let why = if why.is_empty() { "it is not paired with this machine" } else { why };
    tracing::info!(caller = %who, "lan gate: the fleet feed was read by a caller that is refused after the grace ({why}); it keeps working until the grace ends, then it must be paired");
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unproven() -> Caller {
        Caller::Unproven("its AgentMux sends no install envelope".into())
    }

    #[test]
    fn my_own_fleet_reads_the_whole_feed_at_any_time() {
        assert_eq!(decide(&Caller::OwnFleet, true), Answer::View { minimal: false });
        assert_eq!(decide(&Caller::OwnFleet, false), Answer::View { minimal: false });
    }

    #[test]
    fn a_paired_device_reads_the_minimal_feed_at_any_time() {
        assert_eq!(decide(&Caller::PairedDevice, true), Answer::View { minimal: true });
        assert_eq!(decide(&Caller::PairedDevice, false), Answer::View { minimal: true });
    }

    #[test]
    fn an_unsigned_request_reads_the_minimal_feed_in_the_grace_and_is_refused_after_it() {
        assert!(matches!(decide(&unproven(), true), Answer::Excused { .. }));
        match decide(&unproven(), false) {
            Answer::Refuse(why) => {
                assert!(why.starts_with(NOT_PAIRED));
                assert!(why.contains("no install envelope"));
            }
            other => panic!("expected a refusal, got {other:?}"),
        }
    }

    #[test]
    fn another_persons_machine_is_told_nothing_is_shared_whatever_the_grace() {
        for grace in [true, false] {
            assert_eq!(decide(&Caller::PairedPerson, grace), Answer::Refuse("nothing is shared with this machine yet".to_string()));
        }
    }

    #[test]
    fn a_computer_that_is_not_let_in_is_refused_in_the_grace_too() {
        for grace in [true, false] {
            assert_eq!(decide(&Caller::ShutOut, grace), Answer::ComputersOff);
            assert_eq!(decide(&Caller::Stopped, grace), Answer::Stopped);
        }
    }

    #[test]
    fn a_refusal_with_no_reason_still_says_not_paired() {
        assert_eq!(decide(&Caller::Unproven(String::new()), false), Answer::Refuse(NOT_PAIRED.to_string()));
    }

    fn classified(state: PeerState, why: &str) -> Classified {
        Classified { state, why: why.to_string(), pairing: None }
    }

    #[test]
    fn the_caller_follows_the_state_of_the_proven_install() {
        assert_eq!(caller_of(&classified(PeerState::Account, ""), true, false), Caller::OwnFleet);
        assert_eq!(caller_of(&classified(PeerState::PairedOwn, ""), true, false), Caller::OwnFleet);
        assert_eq!(caller_of(&classified(PeerState::Legacy, ""), true, false), Caller::OwnFleet);
        assert_eq!(caller_of(&classified(PeerState::PairedPerson, ""), true, false), Caller::PairedPerson);
        assert_eq!(caller_of(&classified(PeerState::Unpaired, "revoked"), true, false), Caller::Unproven("revoked".into()));
    }

    #[test]
    fn a_state_with_no_proven_install_is_never_trusted_and_a_paired_device_is_told_apart() {
        // An unproven request is classified unpaired by the gate; a state it was given by nothing the sender proved is not read.
        assert_eq!(caller_of(&classified(PeerState::Legacy, ""), false, false), Caller::Unproven(String::new()));
        assert_eq!(caller_of(&classified(PeerState::Unpaired, "x"), false, true), Caller::PairedDevice);
        // A device token does not lower what an install of my own fleet reads.
        assert_eq!(caller_of(&classified(PeerState::PairedOwn, ""), true, true), Caller::OwnFleet);
    }

    #[test]
    fn the_grace_is_logged_once_per_caller_per_day() {
        let who = format!("fleet-test-{}", crate::backend::lan::pairing::code::fresh_nonce().iter().map(|b| format!("{b:02x}")).collect::<String>());
        assert!(note_excused(&who, "why", 86_400 * 10));
        assert!(!note_excused(&who, "why", 86_400 * 10 + 5));
        assert!(note_excused(&who, "why", 86_400 * 11));
    }
}
