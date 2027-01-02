// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A countdown that goes ahead when the person says nothing: a use of a Vault
//! entry, a shutdown, a sensitive action's veto window, a notice with "Stop it".
//!
//! Silence is a yes only while srv is there to hear a no. It decides a short
//! margin after the 0:00 the person sees, so an answer pressed at the last
//! moment arrives. And if srv finds it stood still past that (the computer
//! slept, the process was suspended), a new countdown starts first, so an answer
//! that is waiting unread is taken.
//!
//! The deadline is a wall clock time: a timer can pause while the computer
//! sleeps, and can't say how long that was.

use std::future::Future;
use std::time::Duration;

use agentmux_common::time::now_ms_u64;

/// How long past the end of a countdown silence decides.
pub const MARGIN: Duration = Duration::from_secs(2);
/// Later than this past when silence was to decide, and srv stood still.
pub const LATE: Duration = Duration::from_millis(1500);
/// The new countdown after srv stood still, and how long the person's activity holds one.
pub const HOLD: Duration = Duration::from_secs(15);
/// The longest one sleep of a countdown. A timer may not count the time the computer slept, so the wall clock is
/// looked at again this often.
pub const LOOK_EVERY: Duration = Duration::from_millis(500);

/// What a countdown is to do, looked at `now`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Look {
    /// Silence has nothing to decide before this time.
    Wait(u64),
    /// srv stood still past the time: nobody has had the chance to say no.
    StoodStill,
    /// Silence decides now.
    Over,
}

/// Looks at a countdown the person sees end at `deadline_ms`.
pub fn look(deadline_ms: u64, margin: Duration, now: u64) -> Look {
    let due = deadline_ms.saturating_add(ms(margin));
    if now < due {
        Look::Wait(due)
    } else if now - due > ms(LATE) {
        Look::StoodStill
    } else {
        Look::Over
    }
}

/// The margin of a countdown `window` long: [`MARGIN`], and never more than the window itself.
pub fn margin_for(window: Duration) -> Duration {
    MARGIN.min(window)
}

fn ms(d: Duration) -> u64 {
    u64::try_from(d.as_millis()).unwrap_or(u64::MAX)
}

/// Waits out a countdown the person sees end at `deadline_ms`, unless `answered` first. Each time srv finds it stood
/// still, the countdown is [`HOLD`] from then, and `moved` is told the new deadline so it can be shown.
pub async fn wait_out(mut deadline_ms: u64, margin: Duration, answered: impl Future<Output = ()>, mut moved: impl FnMut(u64)) {
    tokio::pin!(answered);
    loop {
        let now = now_ms_u64();
        match look(deadline_ms, margin, now) {
            Look::Wait(until) => tokio::select! {
                _ = &mut answered => return,
                _ = tokio::time::sleep(Duration::from_millis(until - now).min(LOOK_EVERY)) => {}
            },
            Look::StoodStill => {
                deadline_ms = now.saturating_add(ms(HOLD));
                moved(deadline_ms);
            }
            Look::Over => return,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn silence_decides_a_margin_after_the_deadline_and_not_when_srv_stood_still() {
        assert_eq!(look(30_000, MARGIN, 0), Look::Wait(32_000));
        assert_eq!(look(30_000, MARGIN, 31_999), Look::Wait(32_000), "not in the margin");
        assert_eq!(look(30_000, MARGIN, 32_000), Look::Over);
        assert_eq!(look(30_000, MARGIN, 33_500), Look::Over, "a timer a little late");
        assert_eq!(look(30_000, MARGIN, 33_501), Look::StoodStill);
    }

    #[test]
    fn a_short_window_has_a_short_margin() {
        assert_eq!(margin_for(Duration::from_secs(10)), MARGIN);
        assert_eq!(margin_for(Duration::from_millis(40)), Duration::from_millis(40));
    }

    #[tokio::test]
    async fn an_answer_ends_the_wait_at_once() {
        let mut moved = Vec::new();
        wait_out(now_ms_u64() + 600_000, MARGIN, std::future::ready(()), |to| moved.push(to)).await;
        assert!(moved.is_empty());
    }

    #[tokio::test]
    async fn a_countdown_found_long_past_starts_again_and_says_so() {
        let answered = std::sync::Arc::new(tokio::sync::Notify::new());
        let (mut moved, started, tell) = (Vec::new(), now_ms_u64(), answered.clone());
        wait_out(started - 60_000, MARGIN, answered.notified(), |to| {
            moved.push(to);
            tell.notify_one();
        })
        .await;
        assert_eq!(moved.len(), 1);
        assert!(moved[0] >= started + ms(HOLD));
    }
}
