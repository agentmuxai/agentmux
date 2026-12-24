// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! How long a pane's load has left before the load watchdog (`callbacks`) gives up on it. Time a sign-in question
//! waits for the person is not load time.

use std::time::{Duration, Instant};

/// Whether a navigation sent with `method` has a time limit. A form post has none: its server may take long over work it
/// does only once, and an error page over it would offer a Retry that no longer carries the form.
pub(crate) fn has_limit(method: &str) -> bool {
    method.eq_ignore_ascii_case("GET") || method.eq_ignore_ascii_case("HEAD")
}

/// What is left at `now` of the `timeout` of a load that began at `armed_at`; `None` when it has had its time.
/// `question` is what `auth::waiting` says of the pane: whether one is open, and when the last one ended. While one
/// is open the watchdog looks again a whole `timeout` later; once the last one ended, the load has a whole
/// `timeout` from then.
pub(crate) fn time_left(
    now: Instant,
    armed_at: Instant,
    timeout: Duration,
    question: (bool, Option<Instant>),
) -> Option<Duration> {
    let (open, ended) = question;
    if open {
        return Some(timeout);
    }
    let since = ended.map_or(armed_at, |ended| ended.max(armed_at));
    timeout.checked_sub(now.saturating_duration_since(since)).filter(|left| !left.is_zero())
}

#[cfg(test)]
mod tests {
    use super::*;

    const TIMEOUT: Duration = Duration::from_secs(20);

    fn at(start: Instant, secs: u64) -> Instant {
        start + Duration::from_secs(secs)
    }

    #[test]
    fn only_a_page_fetch_has_a_limit() {
        assert!(has_limit("GET") && has_limit("get") && has_limit("HEAD"));
        assert!(!has_limit("POST") && !has_limit("PUT") && !has_limit(""));
    }

    #[test]
    fn a_load_that_asks_nothing_has_its_time_once() {
        let t = Instant::now();
        assert_eq!(time_left(at(t, 20), t, TIMEOUT, (false, None)), None);
    }

    #[test]
    fn an_open_question_keeps_the_load_waiting() {
        let t = Instant::now();
        assert_eq!(time_left(at(t, 20), t, TIMEOUT, (true, None)), Some(TIMEOUT));
        assert_eq!(time_left(at(t, 300), t, TIMEOUT, (true, Some(at(t, 5)))), Some(TIMEOUT), "a second question");
    }

    #[test]
    fn an_answered_question_gives_the_load_a_fresh_timeout() {
        let t = Instant::now();
        assert_eq!(time_left(at(t, 60), t, TIMEOUT, (false, Some(at(t, 50)))), Some(Duration::from_secs(10)));
        assert_eq!(time_left(at(t, 20), t, TIMEOUT, (false, Some(at(t, 8)))), Some(Duration::from_secs(8)));
        assert_eq!(time_left(at(t, 70), t, TIMEOUT, (false, Some(at(t, 50)))), None, "it hung after the answer");
    }

    #[test]
    fn a_question_of_an_earlier_load_adds_nothing() {
        let t = Instant::now();
        assert_eq!(time_left(at(t, 120), at(t, 100), TIMEOUT, (false, Some(at(t, 50)))), None);
    }
}
