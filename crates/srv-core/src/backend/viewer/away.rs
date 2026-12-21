// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! AgentMux Away's live views on this computer: who may be let in, how a view is kept honest while it runs, and every way it
//! ends.
//!
//! A browser paired through this computer's own "Pair a browser" is a viewer whose device id is `away:<pairing id>`, held in
//! the same feed registry as a paired phone, so the host's "who is watching" strip shows it and a feed ends the same way.
//! What this adds is the rule for it:
//!
//! - **In:** only while the person's "Allow AgentMux Away" is on, and only on a pairing id this computer's own offer made
//!   (the caller reads both and passes them in; the relay has already checked the grant before it passes a request on).
//! - **While it runs:** [`ViewerService::away_still_allowed`] is asked for every frame and every heartbeat, and says no the
//!   moment the setting is off, the pairing is not this computer's, or the person disconnected it.
//! - **Out:** Disconnect ([`ViewerService::away_end`]) and the setting turning off ([`away_setting_changed`]) cancel the
//!   open feeds at once; they do not wait for the next frame. A Disconnect also keeps that pairing out until this srv
//!   restarts, even when the relay could not be told (a restart then relies on the relay's own revoke).

use std::sync::{Arc, OnceLock};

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
    /// The pairing id is not one this computer's own "Pair a browser" made.
    NotMadeHere,
    /// The person disconnected this pairing.
    Ended,
    /// A feed cap (per browser, or in all).
    Feed(FeedRefused),
}

/// The two conditions that let a browser in, and in this order: the setting, then whose pairing it is.
pub fn away_decision(allowed: bool, made_here: bool) -> Result<(), AwayRefused> {
    if !allowed {
        return Err(AwayRefused::Off);
    }
    if !made_here {
        return Err(AwayRefused::NotMadeHere);
    }
    Ok(())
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

impl ViewerService {
    /// Make this the registry [`away_setting_changed`] ends views in. Called once, with the process's viewer.
    pub(super) fn install_away(&self) {
        let _ = AWAY_FEEDS.set(Arc::clone(&self.feeds));
    }

    /// Let a browser open one feed of `agent`, or say why not. `allowed` is the setting, `made_here` whether this computer's own
    /// offer made `pairing_id`.
    pub fn away_open_feed(&self, allowed: bool, made_here: bool, pairing_id: &str, agent: &str) -> Result<FeedLease, AwayRefused> {
        away_decision(allowed, made_here)?;
        self.open_feed(&away_device_id(pairing_id), Some(agent)).map_err(|e| match e {
            FeedRefused::Stopped => AwayRefused::Ended,
            other => AwayRefused::Feed(other),
        })
    }

    /// Whether a view already open may go on: asked for every frame and every heartbeat.
    pub fn away_still_allowed(&self, allowed: bool, made_here: bool, pairing_id: &str) -> bool {
        away_decision(allowed, made_here).is_ok() && !self.viewing_stopped(&away_device_id(pairing_id))
    }

    /// The person disconnected `pairing_id`: its open feeds end now and it opens none until this srv restarts. Returns how many closed.
    pub fn away_end(&self, pairing_id: &str) -> usize {
        self.stop_viewing(&away_device_id(pairing_id))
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
        ViewerService::new(None, &Broker::new())
    }

    const ID: &str = "pairing-one";

    #[test]
    fn a_browser_is_let_in_only_with_the_setting_on_and_a_pairing_made_here() {
        let v = service();
        assert_eq!(v.away_open_feed(false, true, ID, "agent").err(), Some(AwayRefused::Off));
        assert_eq!(v.away_open_feed(true, false, ID, "agent").err(), Some(AwayRefused::NotMadeHere));
        // The setting is read first: with it off the answer does not say whose the pairing is.
        assert_eq!(v.away_open_feed(false, false, ID, "agent").err(), Some(AwayRefused::Off));
        assert_eq!(v.open_feeds(), 0);
        assert!(v.away_open_feed(true, true, ID, "agent").is_ok());
    }

    #[test]
    fn a_view_is_asked_again_for_every_frame_and_stops_when_a_condition_goes() {
        let v = service();
        assert!(v.away_still_allowed(true, true, ID));
        assert!(!v.away_still_allowed(false, true, ID), "setting turned off");
        assert!(!v.away_still_allowed(true, false, ID), "not a pairing made here");
        v.away_end(ID);
        assert!(!v.away_still_allowed(true, true, ID), "disconnected");
        assert!(v.away_still_allowed(true, true, "another-pairing"), "another pairing is not touched");
    }

    #[test]
    fn disconnect_ends_that_pairings_open_views_at_once_and_keeps_it_out() {
        let v = service();
        let one = v.away_open_feed(true, true, ID, "agent").unwrap();
        let two = v.away_open_feed(true, true, ID, "other-agent").unwrap();
        let other = v.away_open_feed(true, true, "another-pairing", "agent").unwrap();
        assert_eq!(v.away_end(ID), 2);
        assert!(one.token.is_cancelled() && two.token.is_cancelled());
        assert!(!other.token.is_cancelled(), "a different pairing's view goes on");
        assert_eq!(v.away_open_feed(true, true, ID, "agent").err(), Some(AwayRefused::Ended));
    }

    #[test]
    fn turning_the_setting_off_ends_every_away_view_and_no_other_viewer() {
        let v = service();
        let a = v.away_open_feed(true, true, "p1", "agent").unwrap();
        let b = v.away_open_feed(true, true, "p2", "agent").unwrap();
        let phone = v.open_feed("a-paired-phone", Some("agent")).unwrap();
        assert_eq!(v.away_end_all(), 2);
        assert!(a.token.is_cancelled() && b.token.is_cancelled());
        assert!(!phone.token.is_cancelled(), "a paired phone is not an Away view");
        // Turned on again, a pairing that was not disconnected may come back.
        assert!(v.away_open_feed(true, true, "p1", "agent").is_ok());
    }

    #[test]
    fn the_device_id_carries_the_prefix_the_registry_sweeps_by() {
        assert_eq!(away_device_id("abc"), "away:abc");
    }
}
