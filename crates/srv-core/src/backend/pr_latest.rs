// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! "Is this review or CI notice already out of date?": what the newest notices say about each pull request, so a
//! notice that was overtaken before this host handed it on (the PR merged, or a newer commit was pushed) is not
//! delivered as a turn of its own.
//!
//! Only what `backend::pr_flow` accepted is read: a notice whose signature verified and is fresh, whose `flow`
//! object names the PR of its signed first line. Times are the relay's own `created_at` of each notice, so the
//! order is the order the notices were made in, whatever order they arrive and are handled in. The state is in
//! memory only and bounded; a restart forgets it, and a notice is then delivered as it always was.
//!
//! Only a notice that carries nothing the agent has to act on is ever set aside: an `approved` review, or a CI
//! result. A review that asks for changes or leaves comments is delivered even after a merge or a new commit.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use super::pr_flow::{Accepted, PrRef};

/// How many pull requests are remembered; the one touched longest ago goes first.
const KEPT: usize = 256;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Latest {
    /// When (relay time, ms) the newest merge or close notice of the PR was made.
    ended_ms: Option<i64>,
    /// The newest commit a review or CI notice named, and when that notice was made.
    head: Option<(i64, String)>,
    /// When this entry was last updated, for evicting the oldest.
    touched_ms: i64,
}

/// The newest known state of each pull request.
#[derive(Debug, Default)]
pub struct PrLatest {
    by_pr: HashMap<PrRef, Latest>,
}

fn pr_of(event: &Accepted) -> PrRef {
    match event {
        Accepted::Review(e) => e.pr,
        Accepted::Checks(e) => e.pr,
        Accepted::Merge(e) => e.pr,
    }
}

fn head_of(event: &Accepted) -> Option<&str> {
    match event {
        Accepted::Review(e) => e.head.as_deref(),
        Accepted::Checks(e) => e.head.as_deref(),
        Accepted::Merge(_) => None,
    }
}

/// Whether the agent has nothing to do with `event` once it is stale: an approval, or a CI result.
fn is_setting_aside_safe(event: &Accepted) -> bool {
    match event {
        Accepted::Review(e) => e.state == "approved",
        Accepted::Checks(_) => true,
        Accepted::Merge(_) => false,
    }
}

impl PrLatest {
    /// Learns what the events of one notice, made at `created_ms`, say about their pull requests.
    pub fn observe(&mut self, events: &[Accepted], created_ms: i64) {
        for event in events {
            let latest = self.by_pr.entry(pr_of(event)).or_default();
            latest.touched_ms = latest.touched_ms.max(created_ms);
            match (event, head_of(event)) {
                (Accepted::Merge(_), _) => latest.ended_ms = latest.ended_ms.max(Some(created_ms)),
                (_, Some(head)) if latest.head.as_ref().is_none_or(|(at, _)| created_ms > *at) => {
                    latest.head = Some((created_ms, head.to_string()));
                }
                _ => {}
            }
        }
        while self.by_pr.len() > KEPT {
            let Some(oldest) = self.by_pr.iter().min_by_key(|(_, l)| l.touched_ms).map(|(pr, _)| *pr) else { break };
            self.by_pr.remove(&oldest);
        }
    }

    /// Whether a notice made at `created_ms` with these events is out of date and safe to set aside: it has
    /// events, every one is an approval or a CI result, and for each the PR ended, or a different commit was
    /// named, by a notice made after it.
    pub fn overtaken(&self, events: &[Accepted], created_ms: i64) -> bool {
        !events.is_empty() && events.iter().all(|event| is_setting_aside_safe(event) && self.event_overtaken(event, created_ms))
    }

    fn event_overtaken(&self, event: &Accepted, created_ms: i64) -> bool {
        let Some(latest) = self.by_pr.get(&pr_of(event)) else { return false };
        let ended = latest.ended_ms.is_some_and(|at| at > created_ms);
        let newer_head = match (&latest.head, head_of(event)) {
            (Some((at, newest)), Some(mine)) => *at > created_ms && newest != mine,
            _ => false,
        };
        ended || newer_head
    }
}

static LATEST: OnceLock<Mutex<PrLatest>> = OnceLock::new();

fn latest() -> std::sync::MutexGuard<'static, PrLatest> {
    LATEST.get_or_init(Mutex::default).lock().unwrap_or_else(|e| e.into_inner())
}

/// [`PrLatest::observe`] on the process's own state.
pub fn observe(events: &[Accepted], created_ms: i64) {
    latest().observe(events, created_ms);
}

/// [`PrLatest::overtaken`] on the process's own state.
pub fn overtaken(events: &[Accepted], created_ms: i64) -> bool {
    latest().overtaken(events, created_ms)
}

#[cfg(test)]
#[path = "pr_latest_tests.rs"]
mod tests;
