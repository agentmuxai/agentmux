// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Which finished task is worth a review (spec §3.2): only work that taught something. Decided from counts AgentMux
//! already keeps and the task's own events, with no model, so most finished tasks cost nothing.

/// The thresholds, each a setting.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Thresholds {
    pub tool_calls: u64,
    pub ci_rounds: u32,
    /// Used only where the harness reports no tool calls.
    pub duration_ms: i64,
}

impl Default for Thresholds {
    fn default() -> Self {
        Self { tool_calls: 12, ci_rounds: 2, duration_ms: 20 * 60 * 1000 }
    }
}

/// What is known of a finished task. An unknown count is `None`, never 0.
#[derive(Debug, Clone, Copy, Default)]
pub struct Finished<'a> {
    pub has_history: bool,
    pub cancelled: bool,
    pub reviewed_before: bool,
    /// Whether the agent held it for most of its calls.
    pub held_most: bool,
    pub tool_calls: Option<u64>,
    pub duration_ms: Option<i64>,
    pub sent_back: bool,
    pub ci_rounds: u32,
    pub blocked_then_unblocked: bool,
    pub claims: u32,
    pub from_wishlist: bool,
    /// The task's own title and payload.
    pub text: &'a str,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Gate {
    Review(&'static str),
    Skip(&'static str),
}

/// Whether the task's text names a procedure.
fn names_a_procedure(text: &str) -> bool {
    let low = text.to_lowercase();
    low.contains("how to") || low.contains("checklist") || low.contains("step by step") || low.contains("- [ ]")
}

pub fn gate(task: &Finished, limits: Thresholds) -> Gate {
    let never = [
        (task.cancelled, "cancelled"),
        (task.reviewed_before, "already reviewed"),
        (!task.has_history, "no history to read"),
        (!task.held_most, "another agent did most of it"),
    ];
    if let Some((_, why)) = never.iter().find(|(hit, _)| *hit) {
        return Gate::Skip(why);
    }
    let taught = [
        (task.tool_calls.is_some_and(|n| n >= limits.tool_calls), "a method, not a lookup"),
        (task.sent_back, "sent back"),
        (task.ci_rounds >= limits.ci_rounds, "fixed after a failed round"),
        (task.blocked_then_unblocked, "blocked, then unblocked"),
        (task.claims > 1, "claimed more than once"),
        (task.from_wishlist || names_a_procedure(task.text), "names a procedure"),
        (task.tool_calls.is_none() && task.duration_ms.is_some_and(|d| d >= limits.duration_ms), "a long task, calls not measured"),
    ];
    match taught.iter().find(|(hit, _)| *hit) {
        Some((_, why)) => Gate::Review(why),
        None => Gate::Skip("nothing suggests a lesson"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn task() -> Finished<'static> {
        Finished { has_history: true, held_most: true, claims: 1, tool_calls: Some(3), text: "Fix a typo", ..Finished::default() }
    }

    fn run(task: Finished) -> Gate {
        gate(&task, Thresholds::default())
    }

    #[test]
    fn a_quick_plain_task_costs_nothing() {
        assert_eq!(run(task()), Gate::Skip("nothing suggests a lesson"));
    }

    #[test]
    fn any_one_sign_of_a_lesson_is_enough() {
        for t in [
            Finished { tool_calls: Some(12), ..task() },
            Finished { sent_back: true, ..task() },
            Finished { ci_rounds: 2, ..task() },
            Finished { blocked_then_unblocked: true, ..task() },
            Finished { claims: 2, ..task() },
            Finished { from_wishlist: true, ..task() },
            Finished { text: "Write down How To cut a build", ..task() },
        ] {
            assert!(matches!(run(t), Gate::Review(_)), "{t:?}");
        }
    }

    #[test]
    fn some_tasks_are_never_reviewed() {
        let eager = Finished { tool_calls: Some(99), sent_back: true, ..task() };
        for t in [
            Finished { cancelled: true, ..eager },
            Finished { reviewed_before: true, ..eager },
            Finished { has_history: false, ..eager },
            Finished { held_most: false, ..eager },
        ] {
            assert!(matches!(run(t), Gate::Skip(_)), "{t:?}");
        }
    }

    #[test]
    fn duration_stands_in_only_when_calls_are_not_measured() {
        let hour = Some(60 * 60 * 1000);
        assert!(matches!(run(Finished { tool_calls: None, duration_ms: hour, ..task() }), Gate::Review(_)));
        assert!(matches!(run(Finished { duration_ms: hour, ..task() }), Gate::Skip(_)), "3 calls are measured");
        assert!(matches!(run(Finished { tool_calls: None, duration_ms: None, ..task() }), Gate::Skip(_)));
    }
}
