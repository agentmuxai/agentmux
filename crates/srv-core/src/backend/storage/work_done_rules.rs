// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What a card's "done means" points stand at (SPEC_KANBAN_DONE_MEANS_2026_12_22.md §3, §5): from the points, their marks and
//! the card's pull requests, whether a hand-in goes ahead, waits or is refused. Pure: the store is [`super::work_done`].
//!
//! A point is a gate that belongs to one task: its verdict is a gate mark under [`gate_id`], and there is no second store of
//! verdicts.

use serde::{Deserialize, Serialize};

use super::work_card_prs::WorkCardPr;
use super::work_factory_gates::{mark_state, GateMark};

/// The most points one card carries, and the longest one.
pub const MAX_POINTS: usize = 5;
pub const MAX_POINT_CHARS: usize = 200;

/// Who says a point is met.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PointKind {
    /// The holder, with a line or a link.
    Evidence,
    /// AgentMux: the card's pull request is merged.
    Merged,
    /// AgentMux: the checks on the card's pull request's current commit pass.
    Checks,
}

impl PointKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Evidence => "evidence",
            Self::Merged => "merged",
            Self::Checks => "checks",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "evidence" => Some(Self::Evidence),
            "merged" => Some(Self::Merged),
            "checks" => Some(Self::Checks),
            _ => None,
        }
    }

    /// What a checked point reads as; an evidence point reads as its own words.
    pub fn words(self) -> &'static str {
        match self {
            Self::Evidence => "",
            Self::Merged => "Pull request merged",
            Self::Checks => "Checks pass",
        }
    }
}

/// One point of a card. `id` stays when the points are reordered, and is new when a point's words change.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Point {
    pub id: i64,
    pub kind: PointKind,
    pub text: String,
}

/// The gate a point's mark is kept under.
pub fn gate_id(point: i64) -> String {
    format!("done-{point}")
}

/// What one point stands at.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Standing {
    Met,
    /// An evidence point nobody has said anything about.
    Unanswered,
    /// Marked failed, or its checks fail.
    Failed,
    /// A checked point that is not true yet.
    Waiting,
}

/// A point with where it stands.
pub fn standing(point: &Point, marks: &[GateMark], prs: &[WorkCardPr]) -> Standing {
    let gate = gate_id(point.id);
    let mark = marks.iter().find(|m| m.gate == gate);
    // A reviewer can fail any point, a checked one too.
    if mark.is_some_and(|m| m.state == mark_state::FAILED) {
        return Standing::Failed;
    }
    match point.kind {
        PointKind::Evidence => match mark {
            Some(m) if m.state == mark_state::PASSED => Standing::Met,
            _ => Standing::Unanswered,
        },
        PointKind::Merged => merged(prs),
        PointKind::Checks => checks(prs),
    }
}

/// The pull requests that count: only a link strong enough to close a task, and not a closed one, since work is often landed
/// inside another.
fn live(prs: &[WorkCardPr]) -> Vec<&WorkCardPr> {
    prs.iter().filter(|p| p.may_close() && p.state != "closed").collect()
}

fn merged(prs: &[WorkCardPr]) -> Standing {
    let live = live(prs);
    if !live.is_empty() && live.iter().all(|p| p.state == "merged") {
        Standing::Met
    } else {
        Standing::Waiting
    }
}

/// Fails only on a failure on the current commit; cancelled, skipped, pending and older results are still waiting. A merged
/// pull request with no failure on it passed what its repository asked of it.
fn checks(prs: &[WorkCardPr]) -> Standing {
    let live = live(prs);
    if live.iter().any(|p| p.checks == "failing") {
        Standing::Failed
    } else if !live.is_empty() && live.iter().all(|p| p.checks == "passing" || p.state == "merged") {
        Standing::Met
    } else {
        Standing::Waiting
    }
}

/// What a hand-in comes to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HandIn {
    /// Every point met: as a card without points.
    Proceed,
    /// Every evidence point met, a checked one not yet true: into review with a waiting mark.
    Wait,
    /// Nothing changes; the words say which points and why.
    Refuse(String),
}

/// What handing in comes to, once the evidence given now is marked.
pub fn hand_in(points: &[Point], marks: &[GateMark], prs: &[WorkCardPr]) -> HandIn {
    let mut missing = Vec::new();
    let mut waiting = false;
    for (n, point) in points.iter().enumerate() {
        let number = n + 1;
        match standing(point, marks, prs) {
            Standing::Met => {}
            Standing::Unanswered => missing.push(format!("point {number} has no evidence ({})", words(point))),
            Standing::Failed => missing.push(format!("point {number} is not met ({})", words(point))),
            // It would wait forever.
            Standing::Waiting if !prs.iter().any(WorkCardPr::may_close) => missing.push(format!("point {number} needs a linked pull request ({})", words(point))),
            Standing::Waiting => waiting = true,
        }
    }
    if !missing.is_empty() {
        return HandIn::Refuse(format!(
            "This task says what done means, and not all of it is met: {}. Finish it, or ask or release the task; say how each point was met in `done`.",
            missing.join("; ")
        ));
    }
    if waiting {
        HandIn::Wait
    } else {
        HandIn::Proceed
    }
}

/// `text` as a sentence of its own: it starts with a capital.
pub fn as_sentence(text: &str) -> String {
    let mut chars = text.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

/// A point's words, for a person or an agent.
pub fn words(point: &Point) -> &str {
    if point.kind == PointKind::Evidence {
        &point.text
    } else {
        point.kind.words()
    }
}

/// The points a caller wrote as `done_when`: a string is an evidence point, `{"check": "merged"}` or `{"check": "checks"}`
/// a checked one. Ids are not given here.
pub fn parse_points(given: &[serde_json::Value]) -> Result<Vec<(PointKind, String)>, String> {
    if given.len() > MAX_POINTS {
        return Err(format!("done_when takes at most {MAX_POINTS} points"));
    }
    given
        .iter()
        .map(|v| {
            if let Some(text) = v.as_str() {
                let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
                if text.is_empty() {
                    return Err("a done_when point is empty".to_string());
                }
                if text.chars().count() > MAX_POINT_CHARS {
                    return Err(format!("a done_when point is over {MAX_POINT_CHARS} characters"));
                }
                return Ok((PointKind::Evidence, text));
            }
            match v.get("check").and_then(|c| c.as_str()).and_then(PointKind::parse) {
                Some(kind) if kind != PointKind::Evidence => Ok((kind, String::new())),
                _ => Err("a done_when point is a sentence, {\"check\": \"merged\"} or {\"check\": \"checks\"}".to_string()),
            }
        })
        .collect()
}

/// The point numbers a reason names: "point 3", "points 1 and 2", "points 1, 2".
pub fn points_named(reason: &str) -> Vec<usize> {
    let lower = reason.to_lowercase();
    let words: Vec<&str> = lower.split(|c: char| !c.is_ascii_alphanumeric()).filter(|w| !w.is_empty()).collect();
    let mut out = Vec::new();
    let mut listing = false;
    for word in words {
        if word == "point" || word == "points" {
            listing = true;
        } else if listing && word != "and" {
            match word.parse::<usize>() {
                Ok(n) if (1..=MAX_POINTS).contains(&n) => out.push(n),
                _ => listing = false,
            }
        }
    }
    out.sort_unstable();
    out.dedup();
    out
}

#[cfg(test)]
#[path = "work_done_rules_tests.rs"]
mod tests;
