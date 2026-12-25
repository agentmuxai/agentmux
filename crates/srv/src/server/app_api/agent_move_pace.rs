// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! How fast a move sends its chunks. A computer remembers each request it was sent for a few minutes and takes no new one
//! while it remembers as many as it can, so a large archive sent without a pause would stop its own move and every other
//! request to that computer. A move keeps to its share and waits for the oldest to be forgotten.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use crate::server::remote_ops::receive::{MAX_NONCES, NONCE_TTL_SECS};

/// How long the destination remembers a request, and a little more for the two clocks.
const REMEMBERED: Duration = Duration::from_secs(NONCE_TTL_SECS as u64 + 5);
/// A move's share: a computer takes two moves at once, and a fifth stays free for everything else.
const SHARE: usize = MAX_NONCES * 2 / 5;

#[derive(Default)]
pub(super) struct ChunkPace {
    sent: VecDeque<Instant>,
}

impl ChunkPace {
    /// How long to wait before the next request, asked at `now`. Zero while the move is within its share.
    pub(super) fn wait(&mut self, now: Instant) -> Duration {
        while self.sent.front().is_some_and(|at| now.duration_since(*at) >= REMEMBERED) {
            self.sent.pop_front();
        }
        match self.sent.front() {
            Some(oldest) if self.sent.len() >= SHARE => REMEMBERED - now.duration_since(*oldest),
            _ => Duration::ZERO,
        }
    }

    /// A request was sent at `now`, whatever came of it.
    pub(super) fn sent(&mut self, now: Instant) {
        self.sent.push_back(now);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_small_move_never_waits_and_a_large_one_waits_for_the_oldest_to_be_forgotten() {
        let start = Instant::now();
        let mut pace = ChunkPace::default();
        for i in 0..SHARE as u64 {
            let now = start + Duration::from_millis(i);
            assert_eq!(pace.wait(now), Duration::ZERO, "request {i}");
            pace.sent(now);
        }
        let now = start + Duration::from_secs(10);
        assert_eq!(pace.wait(now), REMEMBERED - Duration::from_secs(10));
        // Once the first is forgotten there is room for one, and then for one more a moment later.
        let now = start + REMEMBERED;
        assert_eq!(pace.wait(now), Duration::ZERO);
        pace.sent(now);
        assert_eq!(pace.wait(now), Duration::from_millis(1));
    }

    #[test]
    fn two_moves_at_once_leave_the_destination_room_for_other_requests() {
        assert!(SHARE * 2 < MAX_NONCES);
        assert!(REMEMBERED > Duration::from_secs(NONCE_TTL_SECS as u64));
    }
}
