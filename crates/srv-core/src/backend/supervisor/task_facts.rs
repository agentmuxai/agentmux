// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What the Kanban says about the agent a Supervisor judges
//! (`SPEC_SWARM_SUPERVISOR_EVERY_HARNESS_AND_MUXAPI_2026_12_13.md` section 7): the tasks it holds and their pull requests,
//! which tell the judge what "done" is and when an idle agent is only waiting; and the default mode of a worker that holds
//! one (`supervisor:autoworkers`).

use crate::backend::obj::Block;
use crate::backend::storage::store::Store;

use super::{settings, SupervisorMode, META_MODE};
use crate::backend::storage::work_card_prs::WorkCardPr;

/// The most tasks the judge is shown, and the most characters of a task's brief.
const TASKS_MAX: usize = 3;
const BRIEF_CHARS: usize = 400;
/// How old a report of a pull request's checks may be and still be told to the judge: an older one may no longer be so.
const CHECKS_FRESH_MS: i64 = 60 * 60 * 1000;

/// The seat roles that get Steady while they hold a task: leaders, the super agent, analysts and testers do not.
const AUTO_ROLES: [&str; 2] = ["worker", "specialist"];

/// One pull request of a held task, as the Kanban has it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PrFact {
    pub url: String,
    /// `open`, `merged` or `closed`.
    pub state: String,
    /// `none`, `approved` or `changes_requested`.
    pub review: String,
    /// `none`, `pending`, `passing` or `failing`.
    pub checks: String,
    /// Who has to act next (`person`, `author`, `reviewer`, `ci`, `queue`, `none` or `unknown`).
    pub waits_on: String,
}

/// A Kanban task the agent holds.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HeldTask {
    /// How it is written (`#12`, or `board#12`).
    pub reference: String,
    pub title: String,
    /// The start of its brief, on one line: what done means.
    pub brief: String,
    pub prs: Vec<PrFact>,
}

/// The agent's UID, from its registration (a bounded lock, so it never waits on a spawn that holds the registry).
pub(super) fn uid_of(block_id: &str) -> Option<String> {
    let reg = crate::backend::reactive::get_global_handler().try_get_agent_by_block(block_id)?;
    reg.uid.clone().filter(|u| !u.is_empty())
}

/// What of a stored pull request the judge is told. Once it is merged or closed, nothing else about it counts. Checks
/// reported too long ago are left out, with who they made it wait on.
fn fact_of(pr: WorkCardPr, now_ms: i64) -> PrFact {
    let none = || "none".to_string();
    if pr.state != "open" {
        return PrFact { url: pr.url, state: pr.state, review: none(), checks: none(), waits_on: none() };
    }
    let stale = !matches!(pr.checks.as_str(), "" | "none") && now_ms.saturating_sub(pr.checks_at) > CHECKS_FRESH_MS;
    let (checks, waits_on) = if stale { (none(), none()) } else { (pr.checks, pr.waits_on) };
    PrFact { url: pr.url, state: pr.state, review: pr.review, checks, waits_on }
}

/// The tasks the agent in `block` holds, from the work queue, with their pull requests when `with_prs`. Blocking reads.
fn held_of(block: &Block, with_prs: bool) -> Vec<HeldTask> {
    let Some(agent) = crate::backend::obj::block_meta_agent_id(&block.meta).map(str::trim).filter(|s| !s.is_empty()) else {
        return Vec::new();
    };
    let Some(work) = crate::backend::work_store_handle::get() else { return Vec::new() };
    let uid = uid_of(&block.oid).unwrap_or_default();
    crate::backend::continuity_facts::held_tasks(&work, agent, &uid)
        .into_iter()
        .map(|(reference, item)| {
            let prs = if with_prs {
                work.work_card_prs(&item.id)
                    .unwrap_or_default()
                    .into_iter()
                    .map(|p| fact_of(p, agentmux_common::time::now_ms_u64() as i64))
                    .collect()
            } else {
                Vec::new()
            };
            HeldTask { reference, title: item.title, brief: one_line(&item.payload, BRIEF_CHARS), prs }
        })
        .collect()
}

/// The tasks the agent in `block` holds, with their pull requests: what the judge is told. Blocking reads.
pub fn held_tasks(block: &Block) -> Vec<HeldTask> {
    held_of(block, true)
}

/// `text` on one line, at most `max` characters.
fn one_line(text: &str, max: usize) -> String {
    let flat = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if flat.chars().count() <= max {
        return flat;
    }
    let mut out: String = flat.chars().take(max.saturating_sub(1)).collect();
    out.push('…');
    out
}

/// How the pull request reads to the judge: its state, and what each check of it says.
fn pr_line(pr: &PrFact) -> String {
    let mut parts = vec![pr.state.clone()];
    for (what, value) in [("review", &pr.review), ("checks", &pr.checks)] {
        if !value.is_empty() && value != "none" {
            parts.push(format!("{what} {value}"));
        }
    }
    if !pr.waits_on.is_empty() && pr.waits_on != "none" && pr.waits_on != "unknown" {
        parts.push(format!("waiting on {}", pr.waits_on));
    }
    format!("  Pull request {}: {}", pr.url, parts.join(", "))
}

/// The tasks as the judge reads them under `kanban_tasks`; empty when there are none.
pub fn prompt_text(tasks: &[HeldTask]) -> String {
    let mut lines = Vec::new();
    for task in tasks.iter().take(TASKS_MAX) {
        lines.push(format!("- {} {}", task.reference, task.title));
        if !task.brief.is_empty() {
            lines.push(format!("  Brief: {}", task.brief));
        }
        lines.extend(task.prs.iter().map(pr_line));
    }
    lines.join("\n")
}

/// Whether the agent's seat makes it a worker for `supervisor:autoworkers`: a worker or a specialist, spawned or seated.
fn is_task_worker(mstore: &Store, block_id: &str) -> bool {
    let Some(uid) = uid_of(block_id) else { return false };
    crate::backend::agent_seat::effective_seat_by_id(mstore, &uid).is_some_and(|seat| AUTO_ROLES.contains(&seat.role.as_str()))
}

/// The mode in force for `block`, and whether it is the default rather than something set. A mode that someone set (Off
/// included) is the pane's mode. With none set, a worker or a specialist that holds a Kanban task is in Steady while it holds
/// it, when `supervisor:autoworkers` is on; every other agent, the leaders and the person's own among them, is Off. Blocking
/// reads, and none at all for a pane with a mode set.
pub fn mode_in_force(mstore: &Store, block: &Block) -> (SupervisorMode, bool) {
    if block.meta.contains_key(META_MODE) {
        return (SupervisorMode::from_meta(&block.meta), false);
    }
    if !settings::SupervisorSettings::current().autoworkers || !is_task_worker(mstore, &block.oid) || held_of(block, false).is_empty() {
        return (SupervisorMode::Off, false);
    }
    (SupervisorMode::Steady, true)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pr(state: &str, review: &str, checks: &str, waits_on: &str) -> PrFact {
        PrFact { url: "https://github.com/o/r/pull/7".into(), state: state.into(), review: review.into(), checks: checks.into(), waits_on: waits_on.into() }
    }

    fn task(reference: &str, title: &str, brief: &str, prs: Vec<PrFact>) -> HeldTask {
        // Briefs are one line by the time they are held, as `held_of` makes them.
        HeldTask { reference: reference.into(), title: title.into(), brief: one_line(brief, BRIEF_CHARS), prs }
    }

    #[test]
    fn a_settled_pull_request_says_only_that_it_is_settled_and_old_checks_are_left_out() {
        let now = 10 * CHECKS_FRESH_MS;
        let stored = |state: &str, checks_at: i64| WorkCardPr {
            url: "https://github.com/o/r/pull/7".into(),
            state: state.into(),
            review: "approved".into(),
            checks: "failing".into(),
            waits_on: "author".into(),
            checks_at,
            ..Default::default()
        };
        for settled in ["merged", "closed"] {
            assert_eq!(fact_of(stored(settled, now), now), pr(settled, "none", "none", "none"));
        }
        assert_eq!(fact_of(stored("open", now - CHECKS_FRESH_MS), now), pr("open", "approved", "failing", "author"));
        assert_eq!(fact_of(stored("open", now - CHECKS_FRESH_MS - 1), now), pr("open", "approved", "none", "none"));
    }

    #[test]
    fn no_task_is_no_text() {
        assert_eq!(prompt_text(&[]), "");
    }

    #[test]
    fn the_judge_reads_the_task_its_brief_and_where_its_pull_request_stands() {
        let text = prompt_text(&[task("#12", "Fix the loop", "Make the retry stop.\n  Add a test.", vec![pr("open", "none", "pending", "ci")])]);
        assert_eq!(
            text,
            "- #12 Fix the loop\n  Brief: Make the retry stop. Add a test.\n  Pull request https://github.com/o/r/pull/7: open, checks pending, waiting on ci"
        );
    }

    #[test]
    fn a_pull_request_that_says_nothing_new_adds_only_its_state() {
        let text = prompt_text(&[task("#1", "t", "", vec![pr("merged", "none", "", "none")])]);
        assert_eq!(text, "- #1 t\n  Pull request https://github.com/o/r/pull/7: merged");
        let unknown = prompt_text(&[task("#1", "t", "", vec![pr("open", "approved", "passing", "unknown")])]);
        assert!(unknown.ends_with("open, review approved, checks passing"), "{unknown}");
    }

    #[test]
    fn only_the_first_tasks_are_shown_and_a_long_brief_is_cut() {
        let tasks: Vec<HeldTask> = (1..=5).map(|n| task(&format!("#{n}"), "t", &"word ".repeat(200), Vec::new())).collect();
        let text = prompt_text(&tasks);
        assert_eq!(text.matches("\n- ").count() + 1, TASKS_MAX);
        let brief = one_line(&"word ".repeat(200), BRIEF_CHARS);
        assert_eq!(brief.chars().count(), BRIEF_CHARS);
        assert!(brief.ends_with('…'));
    }

    #[test]
    fn a_mode_that_was_set_is_the_mode_whatever_the_seat() {
        let store = Store::open_in_memory().unwrap();
        let pane = |mode: &str| {
            let mut block = Block::default();
            block.meta.insert(META_MODE.to_string(), serde_json::json!(mode));
            block
        };
        assert_eq!(mode_in_force(&store, &pane("drive")), (SupervisorMode::Drive, false));
        assert_eq!(mode_in_force(&store, &pane("off")), (SupervisorMode::Off, false), "off set by someone is not a default to override");
    }

    #[test]
    fn with_nothing_set_a_pane_that_is_no_worker_holding_a_task_is_off() {
        let store = Store::open_in_memory().unwrap();
        // No agent instance behind the pane: no seat, so the person's own agent.
        assert_eq!(mode_in_force(&store, &Block::default()), (SupervisorMode::Off, false));
        let off = settings::SupervisorSettings { autoworkers: false, ..Default::default() };
        settings::set_settings_for_test(off);
        assert_eq!(mode_in_force(&store, &Block::default()), (SupervisorMode::Off, false));
        settings::set_settings_for_test(settings::SupervisorSettings::default());
    }
}
