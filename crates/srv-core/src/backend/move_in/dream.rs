// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Dreaming for Move in (SPEC_MOVE_IN_MIGRATION_2026_12_11.md §10, §14 step 6).
//!
//! Move in does not add a second memory pipeline: each created agent gets its domain's imported sessions chosen as the
//! input scope of a Dreams pass (the Dreams v2 runner, `dream_run`). This module holds the pure part: which stored
//! sessions belong to a job, the trusted text a pass may read (person and agent text only; tool output never), the
//! estimate shown before a pass, and the record kept beside the plan.
//!
//! A private domain never goes to a cloud route. This build has no local model route, so a private domain's pass is
//! refused with that reason by the runner before any call is made (§10.2, §11; Decisions 3).

use std::collections::HashMap;
use std::path::Path;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::backend::memory::dream_proposal::{label, Source};
use crate::backend::storage::filestore::FileStore;
use crate::backend::transcript::provider_end::{FsZone, Zone};

use super::create::{CreatedAgent, ReadyState};
use super::domains::{normalise, DomainState, SessionRef};
use super::ingest::CheckpointBook;

/// The dreaming record's format. A reader that finds another one refuses it rather than guessing.
pub const DREAMING_VERSION: u32 = 1;

/// The bytes one token takes in the estimate, in tenths (3.0), the rate a route starts at before it is measured.
pub const ESTIMATE_BYTES_PER_TOKEN_TENTHS: u64 = 30;
/// The share of a pass's input cap session text may take, matching `dream_prompt::Caps::default`.
pub const SESSION_SHARE_PCT: u64 = 33;
/// The most an answer a pass is estimated to write, in tokens.
pub const MAX_OUTPUT_TOKENS: u64 = 12_000;
/// What the estimate assumes for a minimal answer's output, in tokens.
pub const MIN_OUTPUT_TOKENS: u64 = 200;

/// One imported session a job may read, as the store holds it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StoredSession {
    pub tool: String,
    /// The session id the source tool wrote: what a citation names.
    pub session_id: String,
    /// The Move in zone in the history store (`move-in:<tool>`).
    pub zone: String,
    /// The stored file name (`import/<sid>/<hash8>/transcript.jsonl`).
    pub name: String,
    /// The stored file's length. A session that grew keeps its name, so this is what shows it. 0 in a scope
    /// written before it was recorded.
    #[serde(default)]
    pub bytes: u64,
}

/// Whether the sessions an earlier pass read (`read`) hold the same text as they do `now`. A length of 0 in
/// `read` was never recorded, so it can't show a change.
pub fn same_text(read: &[StoredSession], now: &[StoredSession]) -> bool {
    read.len() == now.len()
        && read.iter().zip(now).all(|(a, b)| {
            (&a.tool, &a.session_id, &a.zone, &a.name) == (&b.tool, &b.session_id, &b.zone, &b.name)
                && (a.bytes == 0 || a.bytes == b.bytes)
        })
}

/// What a pass is scoped to: one created agent's domain's sessions. Stored in the dream's `scope` field, so the
/// runner reads the same input the estimate described.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Scope {
    pub plan_id: String,
    pub proposed_id: String,
    pub domain_id: String,
    pub agent_id: String,
    pub private: bool,
    pub sessions: Vec<StoredSession>,
    /// Cursor into the scope's trusted sources (oldest first): when set, a pass reads only the sources older
    /// than this one (named `session:line`). The last applied pass read this source and everything newer, so
    /// the next pass works off what was omitted instead of reading the newest text again (§10.3). Absent
    /// (a scope written before the cursor existed, or none applied yet) reads the whole scope.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub before_source: Option<String>,
}

/// A route's price, in dollars per million tokens.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Price {
    pub input_per_million: f64,
    pub output_per_million: f64,
}

/// What a pass is estimated to read and cost, shown before any model call (§12).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Estimate {
    /// The domain's sessions.
    pub sessions: usize,
    /// How many of them are in the imported store.
    pub sessions_found: usize,
    /// Trusted messages found in those sessions.
    pub messages: usize,
    pub trusted_bytes: u64,
    pub tokens: u64,
    /// How many passes the trusted text takes at the session share of the input cap.
    pub passes: u64,
    /// Estimated cost range when the route has a price; `None` for a plan or a local route (no dollar figure).
    pub cost_low_usd: Option<f64>,
    pub cost_high_usd: Option<f64>,
}

/// One job: a created agent whose memory a pass may write.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Job {
    pub proposed_id: String,
    pub domain_id: String,
    pub agent_name: String,
    /// The created agent's definition id (what a dream's `agent_id` names).
    pub agent_id: String,
    pub workspace: String,
    pub private: bool,
    pub sessions: Vec<StoredSession>,
    /// Domain sessions not yet in the imported store, which cannot be read by a pass.
    pub missing_sessions: usize,
    /// Every session the agent has was left out: marked private or skipped, or not one the map can clear.
    #[serde(default)]
    pub all_left_out: bool,
    pub estimate: Estimate,
    /// Every pass queued or run for this job, oldest first. Undo needs all of them: an applied pass may be
    /// followed by another, and reverting only the latest would leave earlier passes' changes in place (#50157).
    #[serde(default)]
    pub dream_ids: Vec<String>,
    /// The latest pass, as records written before the list existed hold it (`dreamId`). Read for compatibility
    /// and never written again: `pass_ids` folds it in ahead of the list.
    #[serde(default, rename = "dreamId", skip_serializing)]
    pub legacy_dream_id: Option<String>,
    pub updated_ms: i64,
    /// Undo removed this job's agent: the job is here only so its passes can still be undone.
    #[serde(default)]
    pub agent_removed: bool,
}

impl Job {
    /// Every pass id this job must account for, oldest first: a pre-list record's single latest id ahead of
    /// the recorded list (the two never coexist in a written record; the fold only guards hand-edited ones).
    pub fn pass_ids(&self) -> Vec<String> {
        let mut ids: Vec<String> = Vec::new();
        if let Some(legacy) = &self.legacy_dream_id {
            ids.push(legacy.clone());
        }
        for id in &self.dream_ids {
            if !ids.contains(id) {
                ids.push(id.clone());
            }
        }
        ids
    }

    /// The most recent pass queued or run for this job, when any: what the panel decides about.
    pub fn latest_dream_id(&self) -> Option<String> {
        self.pass_ids().last().cloned()
    }

    /// Record a newly queued pass, keeping every earlier one so undo can revert them all.
    pub fn record_pass(&mut self, id: String) {
        self.dream_ids = self.pass_ids();
        self.legacy_dream_id = None;
        self.dream_ids.push(id);
    }
}

/// The dreaming record kept beside the plan (`dreaming.json`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct State {
    pub version: u32,
    pub plan_id: String,
    pub updated_ms: i64,
    pub jobs: Vec<Job>,
}

impl State {
    pub fn new(plan_id: &str, now_ms: i64) -> Self {
        State { version: DREAMING_VERSION, plan_id: plan_id.to_string(), updated_ms: now_ms, jobs: Vec::new() }
    }
}

/// One trusted message of an imported session, with its line in the stored canonical file.
#[derive(Debug, Clone, PartialEq)]
pub struct TrustedLine {
    pub session_id: String,
    pub line: usize,
    pub at_ms: Option<i64>,
    pub label: &'static str,
    pub text: String,
}

/// The trusted text read for a scope, and what could not be read.
#[derive(Debug, Clone, Default)]
pub struct TrustedText {
    pub sources: Vec<Source>,
    pub messages: usize,
    pub bytes: u64,
    pub sessions_found: usize,
    pub problems: Vec<String>,
}

/// The scope a job runs under.
pub fn scope_of(plan_id: &str, job: &Job) -> Scope {
    Scope {
        plan_id: plan_id.to_string(),
        proposed_id: job.proposed_id.clone(),
        domain_id: job.domain_id.clone(),
        agent_id: job.agent_id.clone(),
        private: job.private,
        sessions: job.sessions.clone(),
        before_source: None,
    }
}

/// The stored sessions of a domain that the import checkpoint names, and how many domain sessions were not found.
/// Each session is matched by its tool and the source id the parser wrote; a checkpoint from before that field
/// fell back to the safe id it stored.
pub fn stored_sessions(sessions: &[SessionRef], checkpoint: &CheckpointBook) -> (Vec<StoredSession>, usize) {
    let mut seen: Vec<(String, String)> = Vec::new();
    let mut out = Vec::new();
    for session in sessions {
        let entry = checkpoint.entries.iter().rev().find(|entry| {
            entry.tool == session.tool
                && if entry.source_session_id.is_empty() {
                    entry.session_id == session.session_id
                } else {
                    entry.source_session_id == session.session_id || entry.session_id == session.session_id
                }
        });
        let Some(entry) = entry else { continue };
        let key = (session.tool.clone(), session.session_id.clone());
        if seen.contains(&key) {
            continue;
        }
        seen.push(key);
        out.push(StoredSession {
            tool: session.tool.clone(),
            session_id: session.session_id.clone(),
            zone: entry.zone.clone(),
            name: entry.name.clone(),
            bytes: entry.bytes,
        });
    }
    let missing = sessions.len().saturating_sub(out.len());
    (out, missing)
}

/// The trusted text of one stored canonical session: the person's own messages and the agent's text blocks only.
/// Tool calls, tool results and system lines are never returned, so they can never reach a dream prompt (§10.2).
pub fn trusted_lines(session_id: &str, text: &str) -> Vec<TrustedLine> {
    let mut out = Vec::new();
    for (index, raw) in text.lines().enumerate() {
        let Ok(record) = serde_json::from_str::<Value>(raw) else { continue };
        let kind = record.get("type").and_then(Value::as_str).unwrap_or("");
        let (label, content) = match kind {
            "user" if from_an_old_import(&record) => continue,
            "user" => (label::PERSON, user_text(&record)),
            "assistant" => (label::AGENT, assistant_text(&record)),
            _ => continue,
        };
        let Some(body) = content else { continue };
        let body = body.trim();
        if body.is_empty() {
            continue;
        }
        out.push(TrustedLine {
            session_id: session_id.to_string(),
            line: index + 1,
            at_ms: timestamp_ms(&record),
            label,
            text: body.to_string(),
        });
    }
    out
}

/// A line a Claude Code import wrote before it kept tool results apart: its `user` lines can hold file contents or a
/// fetched page, so none is read as the person's words. Importing the session again writes the right form.
fn from_an_old_import(record: &Value) -> bool {
    let source = record.pointer("/amx/source");
    let tool = source.and_then(|s| s.get("tool")).and_then(Value::as_str);
    let version = source.and_then(|s| s.get("version")).and_then(Value::as_u64);
    match (tool, version) {
        (Some(tool), Some(version)) => !super::canonical::user_lines_are_the_persons(tool, version),
        _ => false,
    }
}

/// A user line's text: only a plain string message. A canonical `user` line holding an array is a tool result, which
/// is untrusted text and is left out.
fn user_text(record: &Value) -> Option<String> {
    record.pointer("/message/content")?.as_str().map(str::to_string)
}

/// An assistant line's own text blocks, never its tool calls.
fn assistant_text(record: &Value) -> Option<String> {
    let content = record.pointer("/message/content")?;
    if let Some(text) = content.as_str() {
        return Some(text.to_string());
    }
    let blocks = content.as_array()?;
    let parts: Vec<&str> = blocks
        .iter()
        .filter(|block| block.get("type").and_then(Value::as_str) == Some("text"))
        .filter_map(|block| block.get("text").and_then(Value::as_str))
        .filter(|text| !text.trim().is_empty())
        .collect();
    if parts.is_empty() {
        None
    } else {
        Some(parts.join("\n"))
    }
}

fn timestamp_ms(record: &Value) -> Option<i64> {
    let raw = record.get("timestamp")?.as_str()?;
    chrono::DateTime::parse_from_rfc3339(raw).ok().map(|at| at.timestamp_millis())
}

/// Read the trusted text of a scope's imported sessions from the history store, oldest line first. A session that
/// cannot be read is listed in `problems` and does not stop the others.
pub fn read_trusted(fs: &FileStore, scope: &Scope) -> TrustedText {
    let mut found: Vec<(i64, usize, TrustedLine)> = Vec::new();
    let mut out = TrustedText::default();
    let mut seq = 0usize;
    for session in &scope.sessions {
        let store = FsZone { fs, zone: session.zone.as_str() };
        match store.read_all(&session.name) {
            Ok(bytes) if bytes.is_empty() => {
                out.problems.push(format!("{} is not in the imported store", session.session_id));
            }
            Ok(bytes) => {
                out.sessions_found += 1;
                let text = String::from_utf8_lossy(&bytes);
                for line in trusted_lines(&session.session_id, text.as_ref()) {
                    found.push((line.at_ms.unwrap_or(0), seq, line));
                    seq += 1;
                }
            }
            Err(e) => out.problems.push(format!("{} could not be read: {e}", session.session_id)),
        }
    }
    found.sort_by_key(|(at, seq, _)| (*at, *seq));
    for (_, _, line) in found {
        out.bytes += line.text.len() as u64;
        out.messages += 1;
        out.sources.push(Source {
            label: line.label,
            name: format!("{}:{}", line.session_id, line.line),
            text: line.text,
        });
    }
    out
}

/// The cursor an applied pass leaves for the next one, from its recorded read set and caps lines: the oldest
/// session source it read (read-set rows are the memory files first, then the sessions kept, oldest first),
/// and whether it read its whole window — no `session omitted` line — so nothing older remains unread. A
/// source the prompt cut counts as read: its newest end was read, and including it whole again would cut it
/// the same way instead of advancing (§10.3). Derived at queue time from the job's latest *applied* pass, so
/// a rejected or failed pass's text is dreamed from again.
pub fn cursor_after_pass(read_rows: &[Value], caps_hit: &[String]) -> (Option<String>, bool) {
    let cursor = read_rows
        .iter()
        .find(|row| matches!(row.get("kind").and_then(Value::as_str), Some(label::PERSON | label::AGENT)))
        .and_then(|row| row.get("name").and_then(Value::as_str))
        .map(str::to_string);
    let omitted = caps_hit.iter().any(|hit| hit.starts_with("session omitted:"));
    let exhausted = cursor.is_some() && !omitted;
    (cursor, exhausted)
}

/// The window a pass with cursor `before` reads: the sources older than `before`, oldest first. Without a
/// cursor — or when the cursor source is no longer in the list — the whole scope is read, as before.
pub fn before_window(sources: Vec<Source>, before: Option<&str>) -> Vec<Source> {
    let Some(before) = before else { return sources };
    match sources.iter().position(|s| s.name == before) {
        Some(index) => sources.into_iter().take(index).collect(),
        None => sources,
    }
}

/// Tokens at a rate in tenths of a byte.
fn tokens_at(bytes: u64, rate_tenths: u64) -> u64 {
    (bytes * 10).div_ceil(rate_tenths.max(1))
}

/// The estimate for a pass over `trusted`: trusted tokens, passes at the session share of the cap, and a cost range
/// when the route has a price. A local or plan route has no dollar figure (§12.1).
pub fn estimate(trusted: &TrustedText, sessions_total: usize, price: Option<Price>, max_input_tokens: u64) -> Estimate {
    let tokens = tokens_at(trusted.bytes, ESTIMATE_BYTES_PER_TOKEN_TENTHS);
    let budget = (max_input_tokens.max(1) * SESSION_SHARE_PCT / 100).max(1);
    let passes = if tokens == 0 { 0 } else { tokens.div_ceil(budget) };
    let (cost_low_usd, cost_high_usd) = match price {
        Some(p) if tokens > 0 => {
            let input = tokens as f64 * p.input_per_million / 1_000_000.0;
            let low = input + passes as f64 * MIN_OUTPUT_TOKENS as f64 * p.output_per_million / 1_000_000.0;
            let high = input + passes as f64 * MAX_OUTPUT_TOKENS as f64 * p.output_per_million / 1_000_000.0;
            (Some(low), Some(high))
        }
        Some(_) => (Some(0.0), Some(0.0)),
        None => (None, None),
    };
    Estimate {
        sessions: sessions_total,
        sessions_found: trusted.sessions_found,
        messages: trusted.messages,
        trusted_bytes: trusted.bytes,
        tokens,
        passes,
        cost_low_usd,
        cost_high_usd,
    }
}

/// Build the jobs for the plan's created agents, keeping an existing job's pass history. Privacy comes from the
/// domain map so a private domain is never given a cloud price or queued for a cloud pass.
pub fn build_state(
    plan_id: &str,
    ready: &ReadyState,
    domains: Option<&DomainState>,
    checkpoint: &CheckpointBook,
    fs: &FileStore,
    price: Option<Price>,
    max_input_tokens: u64,
    now_ms: i64,
    existing: Option<&State>,
) -> State {
    let private_of: HashMap<&str, bool> = domains
        .map(|state| state.domains.iter().map(|d| (d.id.as_str(), d.private)).collect())
        .unwrap_or_default();
    let marked = domains.map(Marked::of);
    let mut jobs: Vec<Job> = ready
        .agents
        .iter()
        .map(|agent| {
            let private = private_of.get(agent.domain_id.as_str()).copied().unwrap_or(false);
            // A private job is never sent; any other takes only what the map now leaves open.
            let open = match &marked {
                Some(marked) if !private => CreatedAgent { sessions: marked.leave_open(&agent.sessions), ..agent.clone() },
                _ => agent.clone(),
            };
            let all_left_out = open.sessions.is_empty() && !agent.sessions.is_empty();
            let agent = open;
            let before = existing.and_then(|state| state.jobs.iter().find(|job| job.proposed_id == agent.proposed_id));
            let previous = before.map(|job| job.pass_ids()).unwrap_or_default();
            let price = if private { None } else { price };
            let mut job = Job { all_left_out, ..job_for(plan_id, &agent, private, checkpoint, fs, price, max_input_tokens, now_ms, previous) };
            // Everything marked after a pass was queued: the row keeps what that pass was to read, not the nothing
            // a next one would.
            if let Some(before) = before.filter(|before| all_left_out && !before.pass_ids().is_empty()) {
                job.estimate = before.estimate.clone();
                job.missing_sessions = before.missing_sessions;
            }
            job
        })
        .collect();
    if let Some(state) = existing {
        jobs.extend(without_removed(state, ready).jobs.into_iter().filter(|job| job.agent_removed));
    }
    State { version: DREAMING_VERSION, plan_id: plan_id.to_string(), updated_ms: now_ms, jobs }
}

/// The work a domain map marks private or skipped. The person can mark it at any time, so it is read from the map
/// as it is when asked. A session the map holds goes by its domain. One it does not hold goes by its folder:
/// inside a private folder it is marked; in a folder that has its own row, it goes by that row; in a folder
/// without one, by whether it is inside a skipped folder.
struct Marked<'a> {
    held: HashMap<(&'a str, &'a str), bool>,
    private: Vec<String>,
    /// Each folder the map has work in: whether any domain holding it is private or skipped.
    own: HashMap<String, bool>,
}

impl<'a> Marked<'a> {
    fn of(map: &'a DomainState) -> Self {
        let mut marked = Marked { held: HashMap::new(), private: map.private_folders(), own: HashMap::new() };
        for domain in &map.domains {
            let closed = domain.private || domain.skipped;
            for session in &domain.sessions {
                // In two domains, a marked one wins whichever comes first.
                *marked.held.entry((session.tool.as_str(), session.session_id.as_str())).or_insert(false) |= closed;
                if let Some(folder) = session.cwd.as_deref().map(normalise).filter(|f| !f.is_empty()) {
                    *marked.own.entry(folder).or_insert(false) |= closed;
                }
            }
        }
        marked
    }

    /// Whether this work is marked. `None` where that cannot be told: the map does not hold the session and its
    /// folder is not known. Folders are compared by whole path parts.
    fn covers(&self, tool: &str, session_id: &str, cwd: Option<&str>) -> Option<bool> {
        if let Some(closed) = self.held.get(&(tool, session_id)) {
            return Some(*closed);
        }
        let folder = cwd.map(normalise).filter(|f| !f.is_empty())?;
        let at = Path::new(&folder);
        if self.private.iter().any(|private| at.starts_with(private)) {
            return Some(true);
        }
        if let Some(closed) = self.own.get(&folder) {
            return Some(*closed);
        }
        Some(self.own.iter().any(|(above, closed)| *closed && at.starts_with(above)))
    }

    fn leave_open(&self, sessions: &[SessionRef]) -> Vec<SessionRef> {
        let open = |s: &&SessionRef| self.covers(&s.tool, &s.session_id, s.cwd.as_deref()) == Some(false);
        sessions.iter().filter(open).cloned().collect()
    }
}

/// Whether sending a pass under `scope` would send work marked private or skipped. Asked at the moment of sending,
/// of the plan's records as they are then, not of the job the pass was queued with. Where that cannot be told (no
/// map, or a session the map does not hold and whose folder is unknown) it is an error.
pub fn sends_marked_work(data_dir: &Path, scope: &Scope) -> Result<bool, String> {
    let Some(map) = super::plan::read_domains(data_dir, &scope.plan_id)? else {
        return Err("the plan's domain map is missing".to_string());
    };
    let ready = super::plan::read_ready(data_dir, &scope.plan_id)?;
    let made = ready.as_ref().and_then(|ready| ready.agents.iter().find(|agent| agent.proposed_id == scope.proposed_id));
    let marked = Marked::of(&map);
    let answers: Vec<Option<bool>> = scope
        .sessions
        .iter()
        .map(|session| {
            let same = |s: &&SessionRef| s.tool == session.tool && s.session_id == session.session_id;
            let cwd = made.and_then(|agent| agent.sessions.iter().find(same)).and_then(|s| s.cwd.as_deref());
            marked.covers(&session.tool, &session.session_id, cwd)
        })
        .collect();
    if answers.contains(&Some(true)) {
        return Ok(true);
    }
    if answers.contains(&None) {
        return Err("a session is not in the plan's domain map and its folder is unknown".to_string());
    }
    Ok(false)
}

/// `existing` after Undo removed the agents in `ready.removed`: a removed agent's job stays only when it ran a
/// pass, marked so that no pass is started or applied for an agent that is gone.
pub fn without_removed(existing: &State, ready: &ReadyState) -> State {
    let jobs = existing
        .jobs
        .iter()
        .filter_map(|job| {
            if !ready.removed.iter().any(|agent| agent.proposed_id == job.proposed_id) {
                return Some(job.clone());
            }
            (!job.pass_ids().is_empty()).then(|| Job { agent_removed: true, ..job.clone() })
        })
        .collect();
    State { jobs, ..existing.clone() }
}

/// One job for a created agent, with its estimate read from the imported store.
#[allow(clippy::too_many_arguments)]
fn job_for(
    plan_id: &str,
    agent: &CreatedAgent,
    private: bool,
    checkpoint: &CheckpointBook,
    fs: &FileStore,
    price: Option<Price>,
    max_input_tokens: u64,
    now_ms: i64,
    dream_ids: Vec<String>,
) -> Job {
    let (sessions, missing_sessions) = stored_sessions(&agent.sessions, checkpoint);
    let scope = Scope {
        plan_id: plan_id.to_string(),
        proposed_id: agent.proposed_id.clone(),
        domain_id: agent.domain_id.clone(),
        agent_id: agent.definition_id.clone(),
        private,
        sessions: sessions.clone(),
        before_source: None,
    };
    let trusted = read_trusted(fs, &scope);
    let estimate = estimate(&trusted, agent.sessions.len(), price, max_input_tokens);
    Job {
        proposed_id: agent.proposed_id.clone(),
        domain_id: agent.domain_id.clone(),
        agent_name: agent.name.clone(),
        agent_id: agent.definition_id.clone(),
        workspace: agent.workspace.clone(),
        private,
        sessions,
        missing_sessions,
        all_left_out: false,
        estimate,
        dream_ids,
        legacy_dream_id: None,
        updated_ms: now_ms,
        agent_removed: false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::move_in::ingest::Entry;

    const SESSION: &str = concat!(
        r#"{"type":"user","session_id":"s1","message":{"role":"user","content":"Always use pnpm for installs."},"timestamp":"2026-12-01T10:00:00.000Z"}"#,
        "\n",
        r#"{"type":"assistant","session_id":"s1","message":{"role":"assistant","content":[{"type":"text","text":"Noted."},{"type":"tool_use","id":"t1","name":"Bash"}]},"timestamp":"2026-12-01T10:00:01.000Z"}"#,
        "\n",
        r#"{"type":"user","session_id":"s1","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"t1","content":"UNTRUSTED TOOL OUTPUT"}]},"timestamp":"2026-12-01T10:00:02.000Z"}"#,
        "\n",
        r#"{"type":"system","session_id":"s1","message":{"role":"system","content":"system note"}}"#,
        "\n"
    );

    fn domain_session(id: &str, tool: &str) -> SessionRef {
        SessionRef {
            tool: tool.into(),
            session_id: id.into(),
            path: format!("/h/{id}.jsonl"),
            cwd: Some("/w/site".into()),
            started_ms: Some(1),
            ended_ms: Some(2),
            messages: 3,
        }
    }

    fn checkpoint_of(tool: &str, source: &str, name: &str) -> CheckpointBook {
        CheckpointBook {
            version: 1,
            plan_id: "p1".into(),
            entries: vec![Entry {
                tool: tool.into(),
                session_id: source.into(),
                content_hash: "abcd1234".into(),
                zone: format!("move-in:{tool}"),
                name: name.into(),
                bytes: 1,
                source_session_id: source.into(),
                source_hash: String::new(),
            }],
            replaced: Vec::new(),
        }
    }

    #[test]
    fn trusted_text_keeps_person_and_agent_text_and_no_tool_output() {
        let lines = trusted_lines("s1", SESSION);
        assert_eq!(lines.iter().map(|l| (l.line, l.label, l.text.as_str())).collect::<Vec<_>>(), vec![
            (1, "person", "Always use pnpm for installs."),
            (2, "agent", "Noted."),
        ]);
        assert!(lines.iter().all(|l| !l.text.contains("UNTRUSTED")), "tool output is not trusted text");
        assert!(lines.iter().all(|l| !l.text.contains("system note")));
    }

    #[test]
    fn a_session_imported_twice_is_read_from_its_newest_copy_only() {
        let mut checkpoint = checkpoint_of("claude_code", "s1", "import/s1/old00000/transcript.jsonl");
        let mut newer = checkpoint.entries[0].clone();
        newer.name = "import/s1/new00000/transcript.jsonl".into();
        checkpoint.entries.push(newer);
        let (stored, missing) = stored_sessions(&[domain_session("s1", "claude_code")], &checkpoint);
        assert_eq!(missing, 0);
        assert_eq!(stored.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(), vec!["import/s1/new00000/transcript.jsonl"]);
    }

    #[test]
    fn user_lines_of_an_old_claude_code_import_are_not_trusted_but_a_new_one_is() {
        let line = |version: u32, who: &str| {
            format!(
                r#"{{"type":"user","session_id":"s1","amx":{{"source":{{"tool":"{who}","version":{version}}}}},"message":{{"role":"user","content":"file.txt contents"}}}}"#
            )
        };
        assert!(trusted_lines("s1", &line(1, "claude_code")).is_empty(), "an old Claude Code import's user line is not the person's");
        assert_eq!(trusted_lines("s1", &line(2, "claude_code")).len(), 1);
        assert_eq!(trusted_lines("s1", &line(1, "codex")).len(), 1, "another tool's version 1 is its own form");
    }

    #[test]
    fn a_citation_names_the_session_and_the_line_in_the_stored_file() {
        let fs = FileStore::open_in_memory().unwrap();
        let zone = "move-in:claude_code";
        let name = "import/s1/abcd1234/transcript.jsonl";
        let store = FsZone { fs: &fs, zone };
        store.append(name, SESSION.as_bytes()).unwrap();
        let scope = Scope {
            plan_id: "p1".into(),
            proposed_id: "a-1".into(),
            domain_id: "d-1".into(),
            agent_id: "def-1".into(),
            private: false,
            sessions: vec![StoredSession { tool: "claude_code".into(), session_id: "s1".into(), zone: zone.into(), name: name.into(), bytes: 0 }],
            before_source: None,
        };
        let trusted = read_trusted(&fs, &scope);
        assert_eq!(trusted.sessions_found, 1);
        assert_eq!((trusted.messages, trusted.sources.len()), (2, 2));
        assert_eq!(trusted.sources[0].name, "s1:1", "the citation resolves to session and line");
        assert_eq!(trusted.sources[1].name, "s1:2");
        assert!(trusted.problems.is_empty());
    }

    #[test]
    fn a_session_that_grew_under_the_same_name_is_new_text() {
        let sessions = vec![domain_session("s1", "claude_code")];
        let mut checkpoint = checkpoint_of("claude_code", "s1", "import/s1/abcd1234/transcript.jsonl");
        let (read, _) = stored_sessions(&sessions, &checkpoint);
        assert!(same_text(&read, &stored_sessions(&sessions, &checkpoint).0));
        // Import appends a grown session's tail to the file it has.
        checkpoint.entries[0].bytes += 100;
        let (now, _) = stored_sessions(&sessions, &checkpoint);
        assert!(!same_text(&read, &now), "the appended text has not been read");
        // A pass from before lengths were recorded is not taken as changed.
        let mut old = read;
        old[0].bytes = 0;
        assert!(same_text(&old, &now));
    }

    #[test]
    fn a_session_missing_from_the_store_is_counted_and_not_read() {
        let fs = FileStore::open_in_memory().unwrap();
        let sessions = vec![domain_session("s1", "claude_code"), domain_session("s2", "codex")];
        let checkpoint = checkpoint_of("claude_code", "s1", "import/s1/abcd1234/transcript.jsonl");
        let (stored, missing) = stored_sessions(&sessions, &checkpoint);
        assert_eq!(stored.len(), 1);
        assert_eq!(missing, 1, "s2 was never imported");
        let scope = Scope {
            plan_id: "p1".into(),
            proposed_id: "a-1".into(),
            domain_id: "d-1".into(),
            agent_id: "def-1".into(),
            private: false,
            sessions: stored,
            before_source: None,
        };
        let trusted = read_trusted(&fs, &scope);
        assert_eq!((trusted.messages, trusted.sessions_found), (0, 0));
        assert_eq!(trusted.problems.len(), 1, "a store file that is gone is listed, not hidden");
    }

    #[test]
    fn the_estimate_counts_tokens_passes_and_a_price_range() {
        let trusted = TrustedText {
            messages: 2,
            bytes: 66_000,
            sessions_found: 1,
            sources: vec![],
            problems: vec![],
        };
        let price = Price { input_per_million: 1.0, output_per_million: 5.0 };
        let e = estimate(&trusted, 2, Some(price), 120_000);
        assert_eq!(e.tokens, 22_000, "66,000 bytes at 3.0 bytes a token");
        assert_eq!(e.passes, 1, "fits the 33% session share of 120k tokens");
        assert!(e.cost_low_usd.unwrap() > 0.0 && e.cost_high_usd.unwrap() > e.cost_low_usd.unwrap());
        let free = estimate(&trusted, 2, None, 120_000);
        assert_eq!((free.cost_low_usd, free.cost_high_usd), (None, None), "a plan or local route has no dollar figure");
        assert_eq!(free.tokens, e.tokens);
        let empty = estimate(&TrustedText::default(), 0, Some(price), 120_000);
        assert_eq!((empty.tokens, empty.passes, empty.cost_low_usd), (0, 0, Some(0.0)));
    }

    /// The plan's one created agent, of `d-1`, holding `session`.
    fn sample_ready(session: SessionRef) -> ReadyState {
        let created = CreatedAgent {
            proposed_id: "a-1".into(),
            domain_id: "d-1".into(),
            domain_name: "Site".into(),
            definition_id: "def-1".into(),
            slug: "webby".into(),
            name: "Webby".into(),
            provider: "claude".into(),
            workspace: "/w/site".into(),
            workspace_created: false,
            instance_stub_id: None,
            sessions: vec![session],
            created_ms: 5,
        };
        ReadyState { version: 1, plan_id: "p1".into(), created_ms: 5, undone_ms: None, agents: vec![created], removed: Vec::new() }
    }

    fn sample_build(fs: &FileStore, domains: Option<&DomainState>, existing: Option<&State>) -> State {
        let ready = sample_ready(domain_session("s1", "claude_code"));
        let checkpoint = checkpoint_of("claude_code", "s1", "import/s1/abcd1234/transcript.jsonl");
        build_state(
            "p1",
            &ready,
            domains,
            &checkpoint,
            fs,
            Some(Price { input_per_million: 1.0, output_per_million: 5.0 }),
            120_000,
            9,
            existing,
        )
    }

    fn store_session(fs: &FileStore) {
        let zone = "move-in:claude_code";
        FsZone { fs, zone }.append("import/s1/abcd1234/transcript.jsonl", SESSION.as_bytes()).unwrap();
    }

    #[test]
    fn a_build_keeps_an_existing_dream_id_and_reads_the_stored_file() {
        let fs = FileStore::open_in_memory().unwrap();
        store_session(&fs);
        let existing = State {
            version: DREAMING_VERSION,
            plan_id: "p1".into(),
            updated_ms: 1,
            jobs: vec![Job {
                proposed_id: "a-1".into(),
                domain_id: "d-1".into(),
                agent_name: "Webby".into(),
                agent_id: "def-1".into(),
                workspace: "/w/site".into(),
                private: false,
                sessions: vec![],
                missing_sessions: 0,
                all_left_out: false,
                estimate: Estimate::default(),
                dream_ids: vec!["dream-0".into(), "dream-1".into()],
                legacy_dream_id: None,
                updated_ms: 1,
                agent_removed: false,
            }],
        };
        // Undo removed the agent but could not finish: the job with passes stays, for the retry to take back.
        let gone = |existing: &State| {
            let mut ready = ReadyState { version: 1, plan_id: "p1".into(), created_ms: 5, undone_ms: None, agents: Vec::new(), removed: Vec::new() };
            ready.removed.push(CreatedAgent {
                proposed_id: "a-1".into(),
                domain_id: "d-1".into(),
                domain_name: "Site".into(),
                definition_id: "def-1".into(),
                slug: "webby".into(),
                name: "Webby".into(),
                provider: "claude".into(),
                workspace: "/w/site".into(),
                workspace_created: false,
                instance_stub_id: None,
                sessions: Vec::new(),
                created_ms: 5,
            });
            let checkpoint = checkpoint_of("claude_code", "s1", "import/s1/abcd1234/transcript.jsonl");
            build_state("p1", &ready, None, &checkpoint, &fs, None, 120_000, 9, Some(existing))
        };
        let kept = gone(&existing);
        assert_eq!(kept.jobs.len(), 1);
        assert_eq!(kept.jobs[0].dream_ids, existing.jobs[0].dream_ids);
        assert!(kept.jobs[0].agent_removed);
        let mut no_passes = existing.clone();
        no_passes.jobs[0].dream_ids.clear();
        assert!(gone(&no_passes).jobs.is_empty(), "a removed agent with no pass has nothing left to undo");

        let state = sample_build(&fs, None, Some(&existing));
        assert_eq!(state.jobs.len(), 1);
        assert_eq!(state.jobs[0].dream_ids, vec!["dream-0".to_string(), "dream-1".to_string()], "the whole pass history survives a rebuild");
        assert_eq!(state.jobs[0].latest_dream_id().as_deref(), Some("dream-1"));
        assert_eq!(state.jobs[0].estimate.sessions_found, 1, "the stored file is read");
    }

    #[test]
    fn a_pre_list_record_reads_its_latest_id_and_a_new_pass_appends_after_it() {
        // A dreaming.json written before the pass list existed: one `dreamId`, no `dreamIds`.
        let text = serde_json::json!({
            "proposedId": "a-1", "domainId": "d-1", "agentName": "Webby", "agentId": "def-1",
            "workspace": "/w/site", "private": false, "sessions": [], "missingSessions": 0,
            "estimate": {
                "sessions": 0, "sessionsFound": 0, "messages": 0, "trustedBytes": 0,
                "tokens": 0, "passes": 0, "costLowUsd": null, "costHighUsd": null,
            },
            "dreamId": "dream-0",
            "updatedMs": 1,
        })
        .to_string();
        let mut job: Job = serde_json::from_str(&text).unwrap();
        assert_eq!(job.pass_ids(), vec!["dream-0".to_string()], "the recorded pass still counts for undo");
        assert_eq!(job.latest_dream_id().as_deref(), Some("dream-0"));
        job.record_pass("dream-1".into());
        assert_eq!(job.pass_ids(), vec!["dream-0".to_string(), "dream-1".to_string()]);
        assert_eq!(job.legacy_dream_id, None);
        let written = serde_json::to_string(&job).unwrap();
        assert!(written.contains("\"dreamIds\":[\"dream-0\",\"dream-1\"]"), "written with the list: {written}");
        assert!(!written.contains("\"dreamId\":"), "the pre-list field is not written again: {written}");
    }

    #[test]
    fn a_private_domain_job_is_marked_private_and_unpriced() {
        use crate::backend::move_in::domains::{Confidence, Domain};
        let fs = FileStore::open_in_memory().unwrap();
        store_session(&fs);
        let domains = DomainState {
            version: 1,
            plan_id: "p1".into(),
            updated_ms: 1,
            privacy: Default::default(),
            domains: vec![Domain {
                id: "d-1".into(),
                name: "Site".into(),
                key: "/w/site".into(),
                folders: vec!["/w/site".into()],
                sessions: vec![domain_session("s1", "claude_code")],
                first_ms: Some(1),
                last_ms: Some(2),
                confidence: Confidence::Clear,
                private: true,
                skipped: false,
            }],
        };
        let state = sample_build(&fs, Some(&domains), None);
        assert_eq!(state.jobs.len(), 1);
        assert!(state.jobs[0].private);
        assert_eq!(state.jobs[0].estimate.sessions_found, 1);
        assert_eq!((state.jobs[0].estimate.cost_low_usd, state.jobs[0].estimate.cost_high_usd), (None, None));
    }

    #[test]
    fn work_marked_private_or_skipped_is_left_out_of_a_new_job() {
        use crate::backend::move_in::domains::{Confidence, Domain};
        let fs = FileStore::open_in_memory().unwrap();
        store_session(&fs);
        let domain = |id: &str, sessions: Vec<SessionRef>, private: bool, skipped: bool| Domain {
            id: id.into(),
            name: "Site".into(),
            key: "/w/site".into(),
            folders: vec!["/w/site".into()],
            sessions,
            first_ms: Some(1),
            last_ms: Some(2),
            confidence: Confidence::Clear,
            private,
            skipped,
        };
        // The agent is of d-1 and holds s1.
        let read = |domains: Vec<Domain>| {
            let map = DomainState { version: 1, plan_id: "p1".into(), updated_ms: 1, domains, privacy: Default::default() };
            let job = sample_build(&fs, Some(&map), None).jobs.remove(0);
            (job.sessions.len(), job.estimate.sessions_found, job.all_left_out)
        };
        let s1 = || vec![domain_session("s1", "claude_code")];
        let none = (0, 0, true);
        assert_eq!(read(vec![domain("d-1", s1(), false, false)]), (1, 1, false));
        assert_eq!(read(vec![domain("d-1", Vec::new(), false, false), domain("d-2", s1(), true, false)]), none);
        assert_eq!(read(vec![domain("d-1", s1(), false, true)]), none);
        assert_eq!(read(vec![domain("d-2", s1(), true, false)]), none);
        // In an open domain and a private one, in either order.
        assert_eq!(read(vec![domain("d-1", s1(), false, false), domain("d-2", s1(), true, false)]), none);
        assert_eq!(read(vec![domain("d-2", s1(), true, false), domain("d-1", s1(), false, false)]), none);
        // A session the map does not hold, from a folder a private domain has.
        assert_eq!(read(vec![domain("d-2", vec![domain_session("s0", "claude_code")], true, false)]), none);
    }

    #[test]
    fn work_marked_after_a_pass_keeps_the_counts_of_what_that_pass_read() {
        let fs = FileStore::open_in_memory().unwrap();
        store_session(&fs);
        let map = |skipped: bool| DomainState {
            version: 1,
            plan_id: "p1".into(),
            updated_ms: 1,
            domains: vec![domain_at("s1", "/w/site", false, skipped)],
            privacy: Default::default(),
        };
        let mut open = sample_build(&fs, Some(&map(false)), None);
        open.jobs[0].record_pass("dream-0".into());
        let marked = sample_build(&fs, Some(&map(true)), Some(&open));
        assert!(marked.jobs[0].sessions.is_empty() && marked.jobs[0].all_left_out, "nothing is left to send");
        assert_eq!(marked.jobs[0].estimate, open.jobs[0].estimate);
        // The next refresh keeps them too.
        assert_eq!(sample_build(&fs, Some(&map(true)), Some(&marked)).jobs[0].estimate, open.jobs[0].estimate);
    }

    /// What a pass makes of a session the map does not hold, run in `cwd`, while a private domain has `/w/site`: how
    /// many sessions a new job takes, and what asking at the moment of sending answers.
    fn not_in_the_map(cwd: Option<&str>) -> (usize, Result<bool, String>) {
        off_map(vec![domain_at("s0", "/w/site", true, false)], cwd)
    }

    /// A domain whose one session ran in `folder`.
    fn domain_at(session_id: &str, folder: &str, private: bool, skipped: bool) -> crate::backend::move_in::domains::Domain {
        use crate::backend::move_in::domains::{Confidence, Domain};
        let mut session = domain_session(session_id, "claude_code");
        session.cwd = Some(folder.to_string());
        Domain {
            id: format!("d-{session_id}"),
            name: "Site".into(),
            key: folder.into(),
            folders: vec![folder.into()],
            sessions: vec![session],
            first_ms: Some(1),
            last_ms: Some(2),
            confidence: Confidence::Clear,
            private,
            skipped,
        }
    }

    /// How many of an agent's sessions a new job takes and whether its queued pass would send marked work, for a
    /// session the map of `domains` does not hold.
    fn off_map(domains: Vec<crate::backend::move_in::domains::Domain>, cwd: Option<&str>) -> (usize, Result<bool, String>) {
        use crate::backend::move_in::plan::{write_domains, write_ready};
        let fs = FileStore::open_in_memory().unwrap();
        store_session(&fs);
        let data = tempfile::tempdir().unwrap();
        let map = DomainState { version: 1, plan_id: "p1".into(), updated_ms: 1, domains, privacy: Default::default() };
        let mut session = domain_session("s1", "claude_code");
        session.cwd = cwd.map(str::to_string);
        let ready = sample_ready(session);
        write_domains(data.path(), &map).unwrap();
        write_ready(data.path(), &ready).unwrap();
        let checkpoint = checkpoint_of("claude_code", "s1", "import/s1/abcd1234/transcript.jsonl");
        let mut job = build_state("p1", &ready, Some(&map), &checkpoint, &fs, None, 120_000, 9, None).jobs.remove(0);
        let taken = job.sessions.len();
        // The scope of a pass queued before the mark: it still names the session.
        job.sessions = sample_build(&fs, None, None).jobs.remove(0).sessions;
        let scope = Scope {
            plan_id: "p1".into(),
            proposed_id: job.proposed_id,
            domain_id: job.domain_id,
            agent_id: job.agent_id,
            private: false,
            sessions: job.sessions,
            before_source: None,
        };
        (taken, sends_marked_work(data.path(), &scope))
    }

    #[test]
    fn a_session_off_the_map_with_no_known_folder_is_not_sent() {
        assert_eq!(not_in_the_map(Some("/w/other")), (1, Ok(false)));
        let (taken, asked) = not_in_the_map(None);
        assert_eq!(taken, 0);
        assert!(asked.as_ref().is_err_and(|why| why.contains("folder is unknown")), "{asked:?}");
    }

    #[test]
    fn a_session_off_the_map_from_inside_a_marked_folder_is_not_sent() {
        assert_eq!(not_in_the_map(Some("/w/site/sub")), (0, Ok(true)));
        assert_eq!(not_in_the_map(Some("/w/site2")), (1, Ok(false)));
    }

    #[test]
    fn a_new_session_in_a_folder_with_its_own_open_row_goes_by_that_row_inside_a_skipped_one() {
        let rows = || vec![domain_at("s0", "/w", false, true), domain_at("s9", "/w/open", false, false)];
        assert_eq!(off_map(rows(), Some("/w/open")), (1, Ok(false)));
        // No row of its own: the skipped folder above decides.
        assert_eq!(off_map(rows(), Some("/w/other")), (0, Ok(true)));
        assert_eq!(off_map(rows(), Some("/w/open/sub")), (0, Ok(true)));
        // One folder in an open and a skipped row stays skipped.
        let tie = vec![domain_at("s0", "/w/open", false, true), domain_at("s9", "/w/open", false, false)];
        assert_eq!(off_map(tie, Some("/w/open")), (0, Ok(true)));
    }

    #[test]
    fn a_private_folder_covers_an_open_row_inside_it() {
        let rows = vec![domain_at("s0", "/w", true, false), domain_at("s9", "/w/open", false, false)];
        assert_eq!(off_map(rows, Some("/w/open")), (0, Ok(true)));
    }

    fn source(name: &str, text: &str) -> Source {
        Source { label: label::PERSON, name: name.into(), text: text.into() }
    }

    fn read_row(kind: &str, name: &str) -> Value {
        serde_json::json!({ "kind": kind, "name": name, "bytes": 1 })
    }

    #[test]
    fn the_cursor_is_the_oldest_session_source_the_last_pass_read() {
        // Read-set rows: the memory files first, then the sessions the pass kept, oldest first.
        let rows = vec![
            read_row("memory", "notes.md"),
            read_row("person", "s:4"),
            read_row("agent", "s:5"),
            read_row("person", "s:6"),
        ];
        let (cursor, exhausted) = cursor_after_pass(&rows, &["session omitted: s:3".to_string()]);
        assert_eq!(cursor.as_deref(), Some("s:4"));
        assert!(!exhausted, "an omitted source is still unread");
        // No omission: the pass read its whole window (a cut source counts as read, its newest end was read).
        let (cursor, exhausted) = cursor_after_pass(&rows, &["session cut: s:4 (oldest part left out)".to_string()]);
        assert_eq!(cursor.as_deref(), Some("s:4"));
        assert!(exhausted, "nothing older remains unread");
        // A pass that read no session text leaves no cursor.
        let (cursor, exhausted) = cursor_after_pass(&[read_row("memory", "notes.md")], &[]);
        assert_eq!(cursor, None);
        assert!(!exhausted);
        // The window a cursor leaves: the sources older than it, oldest first; none or a gone cursor reads all.
        let sources: Vec<Source> = (1..=6).map(|n| source(&format!("s:{n}"), "text")).collect();
        let window = before_window(sources.clone(), Some("s:4"));
        assert_eq!(window.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(), vec!["s:1", "s:2", "s:3"]);
        assert!(before_window(sources.clone(), Some("s:1")).is_empty(), "a cursor at the oldest source leaves an empty window");
        assert_eq!(before_window(sources.clone(), None).len(), 6);
        assert_eq!(before_window(sources, Some("gone:1")).len(), 6);
    }

    #[test]
    fn a_second_pass_reads_the_older_text_the_first_pass_omitted() {
        use crate::backend::memory::dream_prompt::{build, Caps, Input};
        // More trusted text than one pass's session share can carry: eight long messages, oldest first.
        let long = "x".repeat(4_000);
        let sources: Vec<Source> = (1..=8).map(|n| source(&format!("s:{n}"), &long)).collect();
        let caps = Caps { max_input_tokens: 6_000, session_share_pct: 100, ..Caps::default() };

        let first_input = Input { dream_id: "d-test", memory_kind: "personal", files: &[], sessions: &sources, protected: &[], lessons: false, offers: &[], targets: &[], routing: false };
        let first = build(&first_input, &caps).expect("the first pass builds");
        let first_names: Vec<&str> = first.sources.iter().map(|s| s.name.as_str()).collect();
        assert!(!first_names.is_empty() && first_names.len() < sources.len(), "the first pass omits some sources: {first_names:?}");
        assert!(first.caps_hit.iter().any(|hit| hit.starts_with("session omitted")), "{:?}", first.caps_hit);

        // The cursor is the oldest source the first pass read; the second pass reads only what is older.
        let rows: Vec<Value> = first.sources.iter().map(|s| serde_json::json!({ "kind": s.label, "name": s.name })).collect();
        let (cursor, exhausted) = cursor_after_pass(&rows, &first.caps_hit);
        let cursor = cursor.expect("the first pass read a source");
        assert!(!exhausted, "the first pass omitted older sources, so the history is not exhausted");
        let window = before_window(sources.clone(), Some(&cursor));
        assert!(!window.is_empty(), "older sources remain for the second pass");
        let second_input = Input { dream_id: "d-test", memory_kind: "personal", files: &[], sessions: &window, protected: &[], lessons: false, offers: &[], targets: &[], routing: false };
        let second = build(&second_input, &caps).expect("the second pass builds");
        let second_names: Vec<&str> = second.sources.iter().map(|s| s.name.as_str()).collect();
        assert!(!second_names.is_empty(), "the second pass reads the older text");
        assert!(
            second_names.iter().all(|name| !first_names.contains(name)),
            "the second pass must not re-read the newest text: first {first_names:?}, second {second_names:?}"
        );
        assert!(
            second_names.iter().all(|name| window.iter().any(|s| s.name == *name)),
            "the second pass reads only the omitted window"
        );
    }
}
