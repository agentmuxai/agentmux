// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! AgentMux Away's live views on this computer: who may be let in, how a view is kept honest while it runs, and every way it
//! ends.
//!
//! A browser paired through this computer's own "Pair a browser" is a viewer whose device id is `away:<pairing id>`, held in
//! the same feed registry as a paired phone, so the host's "who is watching" strip shows it and a feed ends the same way.
//! What this adds is the rule for it:
//!
//! - **In:** only with a grant this computer verified itself ([`super::away_grant::verify_grant`]), only while the person's
//!   "Allow AgentMux Away" is on, and only on a pairing this computer's own offer made and the person has not disconnected.
//!   Nothing here takes a bare pairing id: the gate cannot be called without a verified grant, so passing a request on at the
//!   relay is never enough. A grant opens one view once.
//! - **While it runs:** [`ViewerService::away_still_allowed`] is asked for every frame and every heartbeat. It says no, and
//!   cancels the view, the moment the setting is off, the pairing is not live, or the grant has run out and no fresh one
//!   came ([`ViewerService::away_renew`]).
//! - **Out:** Disconnect ([`ViewerService::away_end`], after the pairing is marked ended in the store, which holds across
//!   restarts) and the setting turning off ([`away_setting_changed`]) cancel the open feeds at once; they do not wait for the
//!   next frame.

use std::collections::HashMap;
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, OnceLock};

use tokio_util::sync::CancellationToken;

use super::away_grant::AwayGrant;
use super::away_proof::thumbprints_match;
use super::{FeedLease, FeedRefused, FeedRegistry, ViewerService};

/// The setting: whether this computer lets a paired browser watch. Off by default; only the person changes it.
pub const SETTING_ALLOW_AWAY: &str = "away:allow";

/// What a browser's device id starts with in the feed registry.
pub const AWAY_DEVICE_PREFIX: &str = "away:";

/// The feed registry's device id for a pairing.
pub fn away_device_id(pairing_id: &str) -> String {
    format!("{AWAY_DEVICE_PREFIX}{pairing_id}")
}

/// Why a browser is not let in, or no longer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AwayRefused {
    /// "Allow AgentMux Away" is off.
    Off,
    /// The pairing is not one this computer's own "Pair a browser" made, or the person disconnected it.
    NotLive,
    /// The pairing is this computer's own and live, but the person has not confirmed that the check codes match (or confirmed another
    /// browser key): the browser is not let in until they do.
    Unconfirmed,
    /// The grant has run out.
    Expired,
    /// This grant already opened or renewed a view.
    Replayed,
    /// The grant was issued before this srv started, so its use before a restart cannot be known.
    BeforeStart,
    /// A renewal for another pairing than the view's.
    OtherPairing,
    /// A renewal bound to another browser key than the one that proved itself for this view.
    OtherKey,
    /// A feed cap (per browser, or in all).
    Feed(FeedRefused),
}

/// The conditions that let a browser in, and in this order: the setting, then whether the pairing is live.
pub fn away_decision(allowed: bool, live: bool) -> Result<(), AwayRefused> {
    if !allowed {
        return Err(AwayRefused::Off);
    }
    if !live {
        return Err(AwayRefused::NotLive);
    }
    Ok(())
}

/// One open view of a paired browser: its place under the feed caps, and until when its grant counts.
pub struct AwayView {
    lease: Option<FeedLease>,
    token: CancellationToken,
    pairing_id: String,
    /// The thumbprint of the browser key this view's grant was bound to; a renewal must be bound to the same one.
    jkt: String,
    expires_ms: AtomicI64,
}

impl AwayView {
    pub fn pairing_id(&self) -> &str {
        &self.pairing_id
    }

    /// Cancelled when the view ends, however it ends.
    pub fn token(&self) -> &CancellationToken {
        &self.token
    }

    /// The view's place under the feed caps, to hand to the feed that serves it (freed when that feed ends). Once.
    pub fn take_lease(&mut self) -> Option<FeedLease> {
        self.lease.take()
    }

    /// When the current grant stops counting (unix ms).
    pub fn expires_at_ms(&self) -> i64 {
        self.expires_ms.load(Ordering::Relaxed)
    }
}

/// Every open feed whose device id is an Away one. Returns how many were cancelled.
fn close_all_away(feeds: &parking_lot::Mutex<FeedRegistry>) -> usize {
    let reg = feeds.lock();
    let mut closed = 0;
    for (device, list) in reg.by_device.iter() {
        if device.starts_with(AWAY_DEVICE_PREFIX) {
            for feed in list {
                feed.token.cancel();
                closed += 1;
            }
        }
    }
    closed
}

static AWAY_FEEDS: OnceLock<Arc<parking_lot::Mutex<FeedRegistry>>> = OnceLock::new();

/// Called when settings change, with the setting as it now is: turning it off ends every live view at once.
pub fn away_setting_changed(allowed: bool) {
    if allowed {
        return;
    }
    if let Some(feeds) = AWAY_FEEDS.get() {
        let closed = close_all_away(feeds);
        if closed > 0 {
            tracing::info!(closed, "away: the person turned AgentMux Away off; live views ended");
        }
    }
}

/// The grant ids used lately, with when each stops mattering, so one grant is not used twice.
#[derive(Default)]
pub(super) struct SeenGrants(HashMap<String, i64>);

impl SeenGrants {
    /// Remember `jti`; false when it was already used. Forgets the ones whose grants have long expired.
    fn note(&mut self, jti: &str, expires_ms: i64, now_ms: i64) -> bool {
        self.0.retain(|_, until| *until > now_ms);
        if self.0.contains_key(jti) {
            return false;
        }
        // A grant is checked with 30 s of clock drift: keep it past that.
        self.0.insert(jti.to_string(), expires_ms + 60_000);
        true
    }
}

impl ViewerService {
    /// Make this the registry [`away_setting_changed`] ends views in. Called once, with the process's viewer.
    pub(super) fn install_away(&self) {
        let _ = AWAY_FEEDS.set(Arc::clone(&self.feeds));
    }

    /// Let a browser open one feed of `agent`, or say why not. `allowed` is the setting; `live` whether this computer's own
    /// offer made the grant's pairing and the person has not disconnected it.
    pub fn away_open_feed(&self, allowed: bool, live: bool, grant: &AwayGrant, agent: &str, now_ms: i64) -> Result<AwayView, AwayRefused> {
        away_decision(allowed, live)?;
        self.away_grant_fresh(grant, now_ms)?;
        let lease = self.open_feed(&away_device_id(grant.pairing_id()), Some(agent)).map_err(AwayRefused::Feed)?;
        Ok(AwayView { token: lease.token.clone(), lease: Some(lease), pairing_id: grant.pairing_id().to_string(), jkt: grant.jkt().to_string(), expires_ms: AtomicI64::new(grant.expires_at_ms()) })
    }

    /// A grant counts once: not run out, not issued before this srv started (the grants used before a restart are not remembered), and
    /// not used before.
    fn away_grant_fresh(&self, grant: &AwayGrant, now_ms: i64) -> Result<(), AwayRefused> {
        if grant.expires_at_ms() <= now_ms {
            return Err(AwayRefused::Expired);
        }
        // The issue time is whole seconds, rounded down.
        if grant.issued_at_ms() + 1000 < self.away_since.load(Ordering::Relaxed) {
            return Err(AwayRefused::BeforeStart);
        }
        if !self.away_seen.lock().note(grant.jti(), grant.expires_at_ms(), now_ms) {
            return Err(AwayRefused::Replayed);
        }
        Ok(())
    }

    /// A fresh grant for the same pairing keeps a view going past its old grant's expiry.
    pub fn away_renew(&self, allowed: bool, live: bool, view: &AwayView, grant: &AwayGrant, now_ms: i64) -> Result<(), AwayRefused> {
        away_decision(allowed, live)?;
        if grant.pairing_id() != view.pairing_id() {
            return Err(AwayRefused::OtherPairing);
        }
        if !thumbprints_match(grant.jkt(), &view.jkt) {
            return Err(AwayRefused::OtherKey);
        }
        self.away_grant_fresh(grant, now_ms)?;
        view.expires_ms.fetch_max(grant.expires_at_ms(), Ordering::Relaxed);
        Ok(())
    }

    /// Whether a view already open may go on: asked for every frame and every heartbeat. When it may not, the view is cancelled.
    pub fn away_still_allowed(&self, allowed: bool, live: bool, view: &AwayView, now_ms: i64) -> bool {
        let ok = away_decision(allowed, live).is_ok() && now_ms < view.expires_at_ms();
        if !ok {
            view.token().cancel();
        }
        ok
    }

    /// The person disconnected `pairing_id`: its open feeds end now. (That the pairing is never let in again is the store's
    /// ended mark, written first.) Returns how many closed.
    pub fn away_end(&self, pairing_id: &str) -> usize {
        self.close_device_feeds(&away_device_id(pairing_id))
    }

    /// Every Away view ends now (the setting turned off). Returns how many closed.
    pub fn away_end_all(&self) -> usize {
        close_all_away(&self.feeds)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::mps::Broker;

    fn service() -> Arc<ViewerService> {
        let v = ViewerService::new(None, &Broker::new());
        // The tests' clock is a small number; this srv "started" at the beginning of it.
        v.away_since.store(0, Ordering::Relaxed);
        v
    }

    const NOW: i64 = 1_000_000;
    const ID: &str = "pairing-one";

    fn grant(pairing: &str, jti: &str, expires_ms: i64) -> AwayGrant {
        AwayGrant::for_test(pairing, jti, expires_ms - 120_000, expires_ms)
    }

    fn open(v: &ViewerService, pairing: &str, jti: &str) -> AwayView {
        v.away_open_feed(true, true, &grant(pairing, jti, NOW + 120_000), "agent", NOW).unwrap()
    }

    #[test]
    fn a_browser_is_let_in_only_with_the_setting_on_and_a_live_pairing_and_a_fresh_grant() {
        let v = service();
        let g = grant(ID, "j1", NOW + 120_000);
        assert_eq!(v.away_open_feed(false, true, &g, "agent", NOW).err(), Some(AwayRefused::Off));
        assert_eq!(v.away_open_feed(true, false, &g, "agent", NOW).err(), Some(AwayRefused::NotLive));
        // The setting is read first: with it off the answer does not say whose the pairing is.
        assert_eq!(v.away_open_feed(false, false, &g, "agent", NOW).err(), Some(AwayRefused::Off));
        assert_eq!(v.away_open_feed(true, true, &grant(ID, "j0", NOW), "agent", NOW).err(), Some(AwayRefused::Expired));
        assert_eq!(v.open_feeds(), 0, "no refusal took a place");
        assert!(v.away_open_feed(true, true, &g, "agent", NOW).is_ok());
    }

    #[test]
    fn a_grant_issued_before_this_srv_started_is_refused_because_its_earlier_use_is_not_remembered() {
        let v = service();
        v.away_since.store(NOW - 30_000, Ordering::Relaxed);
        let before = AwayGrant::for_test(ID, "j1", NOW - 60_000, NOW + 60_000);
        assert_eq!(v.away_open_feed(true, true, &before, "agent", NOW).err(), Some(AwayRefused::BeforeStart));
        let after = AwayGrant::for_test(ID, "j2", NOW - 10_000, NOW + 110_000);
        let view = v.away_open_feed(true, true, &after, "agent", NOW).unwrap();
        let old_renewal = AwayGrant::for_test(ID, "j3", NOW - 50_000, NOW + 70_000);
        assert_eq!(v.away_renew(true, true, &view, &old_renewal, NOW).err(), Some(AwayRefused::BeforeStart));
    }

    #[test]
    fn one_grant_opens_one_view() {
        let v = service();
        let g = grant(ID, "j1", NOW + 120_000);
        let _first = v.away_open_feed(true, true, &g, "agent", NOW).unwrap();
        assert_eq!(v.away_open_feed(true, true, &g, "agent", NOW).err(), Some(AwayRefused::Replayed));
    }

    #[test]
    fn a_view_is_asked_again_for_every_frame_and_ends_when_a_condition_goes() {
        let v = service();
        let view = open(&v, ID, "j1");
        assert!(v.away_still_allowed(true, true, &view, NOW + 1));
        assert!(!view.token().is_cancelled());
        assert!(!v.away_still_allowed(false, true, &view, NOW + 2), "setting turned off");
        assert!(view.token().is_cancelled(), "and the view is over, not only refused");

        let view = open(&v, ID, "j2");
        assert!(!v.away_still_allowed(true, false, &view, NOW + 1), "pairing no longer live");
        assert!(view.token().is_cancelled());
    }

    #[test]
    fn a_view_ends_when_its_grant_runs_out_unless_a_fresh_one_arrives() {
        let v = service();
        let view = open(&v, ID, "j1");
        assert!(v.away_still_allowed(true, true, &view, NOW + 119_999));
        // A fresh grant before the end keeps it going, and an older one never shortens it.
        v.away_renew(true, true, &view, &grant(ID, "j2", NOW + 200_000), NOW + 100_000).unwrap();
        v.away_renew(true, true, &view, &grant(ID, "j3", NOW + 150_000), NOW + 100_000).unwrap();
        assert_eq!(view.expires_at_ms(), NOW + 200_000);
        assert!(v.away_still_allowed(true, true, &view, NOW + 199_999));
        assert!(!v.away_still_allowed(true, true, &view, NOW + 200_000), "at expiry");
        assert!(view.token().is_cancelled());
    }

    #[test]
    fn a_renewal_must_be_fresh_for_the_same_pairing_and_unused() {
        let v = service();
        let view = open(&v, ID, "j1");
        let at = NOW + 10;
        assert_eq!(v.away_renew(true, true, &view, &grant("another", "j2", NOW + 200_000), at).err(), Some(AwayRefused::OtherPairing));
        assert_eq!(v.away_renew(true, true, &view, &grant(ID, "j3", at), at).err(), Some(AwayRefused::Expired));
        assert_eq!(v.away_renew(true, true, &view, &grant(ID, "j1", NOW + 200_000), at).err(), Some(AwayRefused::Replayed), "the grant that opened it");
        assert_eq!(v.away_renew(false, true, &view, &grant(ID, "j4", NOW + 200_000), at).err(), Some(AwayRefused::Off));
        // A real grant for this pairing bound to another browser key does not keep this view alive.
        let other_key = AwayGrant::for_test_jkt(ID, "j5", at, NOW + 200_000, "another-thumbprint");
        assert_eq!(v.away_renew(true, true, &view, &other_key, at).err(), Some(AwayRefused::OtherKey));
        assert_eq!(view.expires_at_ms(), NOW + 120_000, "nothing above moved it");
    }

    #[test]
    fn disconnect_ends_that_pairings_open_views_at_once_and_no_other() {
        let v = service();
        let one = open(&v, ID, "j1");
        let two = open(&v, ID, "j2");
        let other = open(&v, "another-pairing", "j3");
        assert_eq!(v.away_end(ID), 2);
        assert!(one.token().is_cancelled() && two.token().is_cancelled());
        assert!(!other.token().is_cancelled(), "a different pairing's view goes on");
    }

    #[test]
    fn turning_the_setting_off_ends_every_away_view_and_no_other_viewer() {
        let v = service();
        let a = open(&v, "p1", "j1");
        let b = open(&v, "p2", "j2");
        let phone = v.open_feed("a-paired-phone", Some("agent")).unwrap();
        assert_eq!(v.away_end_all(), 2);
        assert!(a.token().is_cancelled() && b.token().is_cancelled());
        assert!(!phone.token.is_cancelled(), "a paired phone is not an Away view");
    }

    #[test]
    fn the_device_id_carries_the_prefix_the_registry_sweeps_by() {
        assert_eq!(away_device_id("abc"), "away:abc");
    }
}
