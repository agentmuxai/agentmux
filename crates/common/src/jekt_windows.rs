// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The windows of time a Jekt message is fresh within: how old a signature may be, how far a clock may differ, how long a message
//! is held and how long a copy of a signed message is remembered. Every check of a message's age reads its window from here, so a
//! window has one value and one name wherever it is read.
//!
//! Each constant says which message it is for. `within` is the one test of a time against a window.

/// A host-tier signature (an agent's own HMAC from this computer), and a cross-channel forward (a call from another AgentMux of
/// this computer): a same-machine call, so the tight window. Anti-replay: it bounds how long a captured signature verifies.
pub const JEKT_SIG_MAX_AGE_SECS: i64 = 300;

/// `channel_sig`: the host-tier window.
pub const CHANNEL_SIG_MAX_AGE_SECS: i64 = JEKT_SIG_MAX_AGE_SECS;

/// A review notice's signature (`reagent_ts_secs`): it travels over the network, so wider than the same-machine window.
pub const REAGENT_SIG_MAX_AGE_SECS: i64 = 600;

/// `lan_sig`, and the window a Jekt v2 envelope from the LAN is opened under: the network window.
pub const LAN_SIG_MAX_AGE_SECS: i64 = REAGENT_SIG_MAX_AGE_SECS;

/// How old a carried WAN signature (`wan_ts_secs`) may be: the relay's own 1800 s delivery TTL plus 300 s of slack. A shorter
/// window would refuse a message the relay is still legitimately holding.
pub const WAN_SIG_MAX_AGE_SECS: i64 = 1800 + 300;

/// How far in the future a carried WAN signature's time may be: the clock difference between sender and receiver.
pub const WAN_SIG_MAX_FUTURE_SKEW_SECS: i64 = 300;

/// How far a typed quote's time may differ from the receiver's clock.
pub const QUOTE_SKEW_SECS: i64 = 300;

/// How far the relay's clock and a signer's may differ when the relay's accept time is read.
pub const RELAY_CLOCK_SKEW_SECS: i64 = 60;

/// The longest a sender holds a review notice for a host that is off (a sender's hold must not exceed it).
pub const REAGENT_HOLD_SECS: i64 = 6 * 60 * 60;

/// The longest a signed review notice may have been held, from signing to delivery: the hold plus the time a notice may take to
/// be accepted. A signature older than this is never a notice still inside its own hold, and a delivered copy is remembered for it.
pub const SIG_MAX_HOLD_SECS: i64 = REAGENT_HOLD_SECS + REAGENT_SIG_MAX_AGE_SECS;

/// How far from now a LAN request envelope's time may be.
pub const LAN_ENVELOPE_MAX_SKEW_SECS: i64 = 300;

/// How long a signed message's copy is remembered: longer than every window above that guards one (host and channel 300 s,
/// LAN and review notice 600 s, either way), so a signature cannot outlive its entry.
pub const REPLAY_MEMORY_SECS: i64 = 2 * REAGENT_SIG_MAX_AGE_SECS + 60;

/// How long a message is held for an agent that cannot take it.
pub const HELD_TTL_MS: i64 = 24 * 60 * 60 * 1000;

/// A hold shorter than [`HELD_TTL_MS`], in the words of a held answer (`up to ...`).
pub fn held_window_words(secs: u64) -> String {
    match secs {
        1 => "1 second".to_string(),
        s if s < 120 => format!("{s} seconds"),
        s if s < 2 * 3600 => format!("{} minutes", s.div_ceil(60)),
        s => {
            // Whole minutes, as below two hours: rounding up to the hour would promise time the message has not got.
            let minutes = s.div_ceil(60);
            let past = match minutes % 60 {
                0 => String::new(),
                1 => " 1 minute".to_string(),
                m => format!(" {m} minutes"),
            };
            format!("{} hours{past}", minutes / 60)
        }
    }
}

/// How long a message delivered from the network is remembered, so a copy a sender's own hold or outbox brings later is not
/// delivered again: the longest a sender keeps one ([`HELD_TTL_MS`]) and an hour more for a slow last attempt.
pub const DELIVERED_MEMORY_SECS: i64 = HELD_TTL_MS / 1000 + 60 * 60;

/// How long a LAN request envelope's copy is remembered: it may be up to the skew ahead of this clock and is good until that long
/// after its time, so kept for both, and a little more.
pub const LAN_ENVELOPE_MEMORY_SECS: i64 = 2 * LAN_ENVELOPE_MAX_SKEW_SECS + 60;

/// Whether `ts_secs` is no further than `window_secs` from `now_secs`, on either side.
pub fn within_skew(ts_secs: i64, now_secs: i64, window_secs: i64) -> bool {
    (now_secs - ts_secs).abs() <= window_secs
}

/// [`within_skew`] for a signature's claimed time: a time of zero or less is a malformed or missing claim, never a genuine
/// signature, and is never fresh.
pub fn within(ts_secs: i64, now_secs: i64, window_secs: i64) -> bool {
    ts_secs > 0 && within_skew(ts_secs, now_secs, window_secs)
}

/// Whether a carried WAN time is inside its window: no older than [`WAN_SIG_MAX_AGE_SECS`] and no further ahead than
/// [`WAN_SIG_MAX_FUTURE_SKEW_SECS`], both inclusive.
pub fn wan_within(wan_ts_secs: i64, now_secs: i64) -> bool {
    now_secs.saturating_sub(wan_ts_secs) <= WAN_SIG_MAX_AGE_SECS && wan_ts_secs.saturating_sub(now_secs) <= WAN_SIG_MAX_FUTURE_SKEW_SECS
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_window_has_the_value_it_had() {
        assert_eq!(
            (JEKT_SIG_MAX_AGE_SECS, CHANNEL_SIG_MAX_AGE_SECS, REAGENT_SIG_MAX_AGE_SECS, LAN_SIG_MAX_AGE_SECS),
            (300, 300, 600, 600)
        );
        assert_eq!((WAN_SIG_MAX_AGE_SECS, WAN_SIG_MAX_FUTURE_SKEW_SECS, QUOTE_SKEW_SECS, RELAY_CLOCK_SKEW_SECS), (2100, 300, 300, 60));
        assert_eq!((REAGENT_HOLD_SECS, SIG_MAX_HOLD_SECS, LAN_ENVELOPE_MAX_SKEW_SECS), (21_600, 22_200, 300));
        assert_eq!((REPLAY_MEMORY_SECS, LAN_ENVELOPE_MEMORY_SECS, HELD_TTL_MS), (1_260, 660, 86_400_000));
        assert_eq!(DELIVERED_MEMORY_SECS, 90_000);
    }

    #[test]
    fn a_time_is_fresh_on_either_side_up_to_the_window() {
        let now = 1_000_000;
        for window in [JEKT_SIG_MAX_AGE_SECS, REAGENT_SIG_MAX_AGE_SECS] {
            // The rule every caller wrote inline: a positive time, no further from now than the window.
            let earlier = |ts: i64| ts > 0 && (now - ts).abs() <= window;
            for ts in [-1, 0, 1, now - window - 1, now - window, now - 1, now, now + 1, now + window, now + window + 1] {
                assert_eq!(within(ts, now, window), earlier(ts), "{ts} in {window}");
            }
        }
    }

    #[test]
    fn a_skew_check_asks_nothing_of_the_sign_of_the_time() {
        let now = 1_000;
        for ts in [-5_000, -300, 0, 1, 700, 1_300, 1_301] {
            assert_eq!(within_skew(ts, now, 300), (now - ts).abs() <= 300, "{ts}");
        }
    }

    #[test]
    fn a_held_window_never_rounds_up_to_the_next_hour() {
        for (secs, words) in [
            (1, "1 second"),
            (90, "90 seconds"),
            (7_199, "120 minutes"),
            (7_200, "2 hours"),
            (7_260, "2 hours 1 minute"),
            (9_000, "2 hours 30 minutes"),
            (86_399, "24 hours"),
        ] {
            assert_eq!(held_window_words(secs), words, "{secs}");
        }
    }

    #[test]
    fn a_wan_time_is_fresh_as_the_wan_check_was() {
        let now: i64 = 1_000_000;
        // The rule the WAN check wrote inline: both bounds inclusive, and no overflow at the ends.
        let earlier = |ts: i64| now.saturating_sub(ts) <= 2100 && ts.saturating_sub(now) <= 300;
        for ts in [i64::MIN, i64::MAX, 0, now - 2101, now - 2100, now, now + 300, now + 301] {
            assert_eq!(wan_within(ts, now), earlier(ts), "{ts}");
        }
    }
}
