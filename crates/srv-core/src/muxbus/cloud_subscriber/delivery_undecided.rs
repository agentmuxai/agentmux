// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A claimed message that can't be checked, because a record it is checked against can't be read: it goes back to the relay for a
//! later pull, and for no longer than [`STAYS_UNREADABLE`]. Then it is delivered as one nobody proved, with a line saying it may be a
//! second copy.

use std::sync::Mutex;
use std::time::{Duration, Instant};

use super::PendingInj;
use crate::muxbus::delivery_status::notes::parse_created_at;
use crate::muxbus::relay_watch::RELAY_HOLD_MS;
use crate::muxbus::wan_verify::WanVerdict;

/// How long messages wait for the records to be readable again.
pub(super) const STAYS_UNREADABLE: Duration = Duration::from_secs(5 * 60);

/// A message the relay would drop within this time is not given back: a later pull might not get it.
const LAST_CHANCE_MS: i64 = 5 * 60 * 1000;

/// What stands in front of a message delivered without the check.
pub(super) const MAY_BE_A_COPY: &str = "(AgentMux couldn't check who sent this or whether it came before: it may be a second copy) ";

/// How long the records have been unreadable, over all messages.
pub(super) struct Outage {
    since: Option<Instant>,
    last: Option<Instant>,
    /// It has lasted [`STAYS_UNREADABLE`], and the log says so.
    said: bool,
}

/// What is done with a message.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Decided {
    /// Its checks could be made, or could not for a reason that waiting does not change.
    AsChecked,
    /// It goes back to the relay.
    Waits,
    /// It is delivered without the check.
    Unchecked,
}

impl Outage {
    pub(super) const fn new() -> Self {
        Self { since: None, last: None, said: false }
    }

    /// Whether the records have stayed unreadable, with this failed read at `now`. Failed reads far apart, with nothing known of the time
    /// between them, are not one long outage; once it has lasted, only a read that works ends it.
    fn lasts(&mut self, now: Instant) -> bool {
        if !self.said && self.last.is_some_and(|last| now.duration_since(last) > STAYS_UNREADABLE) {
            self.since = None;
        }
        self.last = Some(now);
        now.duration_since(*self.since.get_or_insert(now)) >= STAYS_UNREADABLE
    }

    /// What is done with the message `verdict` is about. `ends_in_ms`: how long the relay still keeps it, when that is known.
    pub(super) fn decide(&mut self, verdict: &WanVerdict, ends_in_ms: Option<i64>, now: Instant) -> Decided {
        if !verdict.must_wait() {
            if verdict.records_were_read() {
                *self = Self::new();
            }
            return Decided::AsChecked;
        }
        if self.lasts(now) {
            if !std::mem::replace(&mut self.said, true) {
                tracing::warn!(
                    reason = verdict.reason.unwrap_or_default(),
                    detail = verdict.detail.as_deref().unwrap_or_default(),
                    "cloud_subscriber: the records relay messages are checked against stay unreadable; until they can be read, messages are delivered as not proven"
                );
            }
            return Decided::Unchecked;
        }
        if ends_in_ms.is_some_and(|left| left <= LAST_CHANCE_MS) {
            return Decided::Unchecked;
        }
        Decided::Waits
    }
}

/// How long the relay still keeps `inj`, claimed at `claimed_at`: until its own limit or the sender's, whichever is first. `None` when
/// neither can be read.
pub(super) fn ends_in_ms(inj: &PendingInj, claimed_at: &str) -> Option<i64> {
    let claimed = parse_created_at(claimed_at)?;
    let hold = i64::try_from(RELAY_HOLD_MS).unwrap_or(i64::MAX);
    let relay = inj.created_at.as_deref().and_then(parse_created_at).map(|at| at.saturating_add(hold));
    let sender = inj.expires_at.as_deref().and_then(parse_created_at);
    relay.into_iter().chain(sender).min().map(|end| end - claimed)
}

/// [`Outage::decide`] for this process.
pub(super) fn decide(inj: &PendingInj, claimed_at: &str, verdict: &WanVerdict) -> Decided {
    static OUTAGE: Mutex<Outage> = Mutex::new(Outage::new());
    let mut outage = OUTAGE.lock().unwrap_or_else(|e| e.into_inner());
    outage.decide(verdict, ends_in_ms(inj, claimed_at), Instant::now())
}

#[cfg(test)]
#[path = "delivery_undecided_tests.rs"]
mod tests;
