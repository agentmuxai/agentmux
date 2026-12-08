// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What a person you share an agent's Audit with may read (docs/specs/SPEC_PEOPLE_2026_12_07.md §3.2, PR 4).
//!
//! The one check is [`Store::people_may`] (`audit_agents`, `read`): this module adds no second one. A person sees
//! only the agents shared with them, only their own rows, only from the last seven days, and only a short line per
//! row. The rest of the Audit is not theirs, however the request is worded:
//!
//! - **Which agents.** The agents named by the person's live `audit_agents` shares, each confirmed by `people_may`.
//!   An unknown person, no share, a revoked share and an agent that is not shared all get the same refusal.
//! - **Which rows.** Rows whose own agent is a shared one. A row of another agent that merely names a shared one (an
//!   action on it, a message to it) is not theirs. Kinds: starts and ends, actions, registrations, tool calls and
//!   turn ends. Never messages (`jekt`) or `thought`.
//! - **What of a row.** An id, a time, a kind, the agent, a one-line summary and an outcome. Never the prompt or
//!   answer, the provenance, the links (a pane, a history, a task), who a message was to or from, a cost, a reason,
//!   or an error text. An action reads `<agent> <what> (failed)` with no target. A tool call is its tool's name:
//!   what it ran or touched is not shown.
//! - **How far.** Seven days, 200 rows a page, paged by time. No text search (it would find what is not shown).
//!
//! A read by a person is written to the sharer's own Audit (a no-content `action` row), so the sharer can see who
//! looked. The owner's preview of what a person sees writes none.

use serde::{Deserialize, Serialize};

use super::audit_query::{same_agent, KIND_ACTION, KIND_AGENT_END, KIND_AGENT_START, KIND_REGISTRY, KIND_TOOL, KIND_TURN};
use super::rpc_types::{AuditEntry, AuditQueryReq, AuditQueryResult};
use super::storage::store::Store;

/// How far back a person can read.
pub const WINDOW_MS: u64 = 7 * 24 * 60 * 60 * 1000;
/// The most rows in one page.
pub const MAX_ROWS: usize = 200;
/// Rows a page holds when the request names no limit.
pub const DEFAULT_ROWS: usize = 50;
/// The kinds of row a person may be shown.
pub const SHARED_KINDS: [&str; 6] = [KIND_AGENT_START, KIND_AGENT_END, KIND_ACTION, KIND_REGISTRY, KIND_TOOL, KIND_TURN];
/// What is written to the sharer's Audit when a person reads.
pub const ACCESS_ACTION: &str = "audit.shared.read";

const SUMMARY_MAX: usize = 200;
const OUTCOME_MAX: usize = 60;
const TOOL_MAX: usize = 40;

/// One row, as a person it is shared with sees it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct SharedAuditRow {
    pub id: String,
    #[ts(type = "number")]
    pub ts_ms: u64,
    pub kind: String,
    pub agent_id: String,
    pub summary: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub outcome: Option<String>,
}

/// An agent shared with the person.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct SharedAuditAgent {
    pub uid: String,
    pub agent_id: String,
}

/// A page of what is shared, newest first.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct SharedAuditPage {
    pub rows: Vec<SharedAuditRow>,
    /// The agents this page covers.
    pub agents: Vec<SharedAuditAgent>,
    /// Pass back as `until_ms` for the next page; absent at the end of the window.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional, type = "number")]
    pub next_until_ms: Option<u64>,
    /// The oldest time a person can read (seven days back).
    #[ts(type = "number")]
    pub since_ms: u64,
}

/// What a person asks for. Nothing here widens what they may see.
#[derive(Debug, Clone, Default, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct SharedAuditReq {
    /// Only this shared agent, by uid. Must be one shared with them.
    #[serde(default)]
    #[ts(optional)]
    pub agent_uid: Option<String>,
    /// Only these kinds (a subset of [`SHARED_KINDS`]). None: all of them.
    #[serde(default)]
    #[ts(optional)]
    pub kinds: Option<Vec<String>>,
    /// Rows up to this time (the last page's `next_until_ms`).
    #[serde(default)]
    #[ts(optional, type = "number")]
    pub until_ms: Option<u64>,
    /// At most this many (default 50, at most 200).
    #[serde(default)]
    #[ts(optional)]
    pub limit: Option<u32>,
}

/// Why nothing is given.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refused {
    /// The person has nothing of this shared: not one of your people, no share, a revoked one, or an agent that is
    /// not among theirs. One answer for all of them, so a refusal does not say which.
    NotShared,
    /// A kind a person is never shown.
    Kind(String),
    /// The Audit could not be read.
    Failed(String),
}

impl std::fmt::Display for Refused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Refused::NotShared => write!(f, "NOT_SHARED: nothing of this is shared with you"),
            Refused::Kind(k) => write!(f, "NOT_SHARED: '{k}' rows are not shared"),
            Refused::Failed(e) => write!(f, "{e}"),
        }
    }
}

/// The agents the person may read: each named by a live share and confirmed by [`Store::people_may`], with the
/// slug the Audit knows it by. A share whose agent has no slug (no longer exists) is left out.
pub fn shared_agents(store: &Store, person_id: &str, slug_of_uid: &dyn Fn(&str) -> Option<String>) -> Vec<SharedAuditAgent> {
    let Ok(shares) = store.people_shares(person_id) else { return Vec::new() };
    let mut out: Vec<SharedAuditAgent> = Vec::new();
    for share in shares.iter().filter(|s| s.kind == "audit_agents") {
        if !store.people_may(person_id, "audit_agents", &share.r#ref, "read") {
            continue;
        }
        let Some(slug) = slug_of_uid(&share.r#ref).filter(|s| !s.trim().is_empty()) else { continue };
        if !out.iter().any(|a| a.uid == share.r#ref || same_agent(&a.agent_id, &slug)) {
            out.push(SharedAuditAgent { uid: share.r#ref.clone(), agent_id: slug });
        }
    }
    out
}

/// A page of what is shared with `person_id`. `run` answers an `audit.query`; `on_read` (given for a person's own
/// read, not for the owner's preview) is told each agent whose rows were given, to write the access row.
pub fn shared_audit_page(
    store: &Store,
    person_id: &str,
    req: &SharedAuditReq,
    now_ms: u64,
    slug_of_uid: &dyn Fn(&str) -> Option<String>,
    run: &dyn Fn(&AuditQueryReq) -> Result<AuditQueryResult, String>,
    on_read: Option<&dyn Fn(&str, &SharedAuditAgent)>,
) -> Result<SharedAuditPage, Refused> {
    let mut agents = shared_agents(store, person_id, slug_of_uid);
    if let Some(uid) = req.agent_uid.as_deref() {
        agents.retain(|a| a.uid == uid);
    }
    if agents.is_empty() {
        return Err(Refused::NotShared);
    }
    let kinds: Vec<String> = match req.kinds.as_deref() {
        Some(k) if !k.is_empty() => {
            let kinds: Vec<String> = k.iter().map(|k| k.trim().to_lowercase()).collect();
            if let Some(bad) = kinds.iter().find(|k| !SHARED_KINDS.contains(&k.as_str())) {
                return Err(Refused::Kind(bad.clone()));
            }
            kinds
        }
        _ => SHARED_KINDS.iter().map(|k| k.to_string()).collect(),
    };
    let since = now_ms.saturating_sub(WINDOW_MS);
    let until = req.until_ms.map_or(now_ms, |u| u.min(now_ms));
    let limit = req.limit.map_or(DEFAULT_ROWS, |l| l as usize).clamp(1, MAX_ROWS);

    let mut rows: Vec<SharedAuditRow> = Vec::new();
    // Where an agent's query stopped short of the window: the page is whole only above the newest of these.
    let mut cut: Option<u64> = None;
    for agent in &agents {
        let asked = AuditQueryReq {
            agent_id: Some(agent.agent_id.clone()),
            kinds: Some(kinds.clone()),
            since_ms: Some(since),
            until_ms: Some(until),
            limit: Some(MAX_ROWS as u32),
            ..Default::default()
        };
        let page = run(&asked).map_err(Refused::Failed)?;
        if page.next_cursor.is_some() {
            if let Some(oldest) = page.entries.iter().map(|e| e.ts_ms).min() {
                cut = Some(cut.map_or(oldest, |c| c.max(oldest)));
            }
        }
        rows.extend(page.entries.iter().filter_map(|e| project(e, &agent.agent_id, &kinds)));
    }
    let next_until_ms = fit_page(&mut rows, cut, limit).filter(|n| *n >= since);
    if let Some(on_read) = on_read {
        for agent in &agents {
            on_read(person_id, agent);
        }
    }
    Ok(SharedAuditPage { rows, agents, next_until_ms, since_ms: since })
}

/// Sorts `rows` newest first and cuts them to a page, and answers where the next page starts: the `until_ms` (inclusive)
/// that reaches everything this page leaves out, or none when it left nothing out.
///
/// Rows share a millisecond (the calls of one turn, several agents acting at once), so a page never ends inside a
/// millisecond: a row tied with the last one kept is kept too (a page can run a little over `limit`), and rows at the
/// time an agent's own query stopped (`cut`, where its 200 may end part way through a tie) are left to the next page,
/// which starts at `cut` itself. The one case it cannot keep whole: one agent with more rows than a query holds in a
/// single millisecond. There the page takes what the query gave and moves on, so it always makes progress.
fn fit_page(rows: &mut Vec<SharedAuditRow>, cut: Option<u64>, limit: usize) -> Option<u64> {
    rows.sort_by(|a, b| (b.ts_ms, &b.id).cmp(&(a.ts_ms, &a.id)));
    rows.dedup_by(|a, b| a.id == b.id);
    let mut next = None;
    if let Some(c) = cut {
        if rows.iter().any(|r| r.ts_ms > c) {
            rows.retain(|r| r.ts_ms > c);
            next = Some(c);
        } else {
            rows.retain(|r| r.ts_ms >= c);
            next = c.checked_sub(1);
        }
    }
    if rows.len() > limit {
        let last = rows[limit - 1].ts_ms;
        let end = rows.iter().position(|r| r.ts_ms < last).unwrap_or(rows.len());
        if end < rows.len() {
            rows.truncate(end);
            next = last.checked_sub(1);
        }
    }
    next
}

/// The first line of `text`, cut to `max` characters.
fn one_line(text: &str, max: usize) -> String {
    let line = text.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("");
    if line.chars().count() <= max {
        line.to_string()
    } else {
        format!("{}…", line.chars().take(max).collect::<String>().trim_end())
    }
}

/// The row a person sees for `e`, or none when it is not one of `slug`'s own rows of a shared kind.
fn project(e: &AuditEntry, slug: &str, kinds: &[String]) -> Option<SharedAuditRow> {
    if !kinds.contains(&e.kind) || !SHARED_KINDS.contains(&e.kind.as_str()) {
        return None;
    }
    // A row is the agent's own when it is the agent the row is about. An action by another agent on this one, or a
    // message to it, names it at another end and is not its row.
    if !e.agent_id.as_deref().is_some_and(|a| same_agent(a, slug)) {
        return None;
    }
    let outcome = e.outcome.as_deref().map(|o| one_line(o, OUTCOME_MAX)).filter(|o| !o.is_empty());
    let summary = match e.kind.as_str() {
        // What was done, never to what or why it failed.
        KIND_ACTION => {
            let failed = e.summary.contains("(failed");
            format!("{slug} {}{}", outcome.as_deref().unwrap_or("acted"), if failed { " (failed)" } else { "" })
        }
        // Which tool, not what it ran or touched.
        KIND_TOOL => one_line(e.summary.split_whitespace().next().unwrap_or("tool"), TOOL_MAX),
        _ => one_line(&e.summary, SUMMARY_MAX),
    };
    Some(SharedAuditRow { id: e.id.clone(), ts_ms: e.ts_ms, kind: e.kind.clone(), agent_id: slug.to_string(), summary, outcome })
}

#[cfg(test)]
#[path = "people_audit_tests.rs"]
mod tests;
