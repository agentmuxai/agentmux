// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Domains (§8): the person's work grouped by where it happened.
//!
//! The primary signal is free and right most of the time: the working folder each parsed session ran in. Folders
//! become candidate domains, the largest few stay apart and the rest join a general domain, and every domain
//! carries its evidence (which sessions, which folders, the date range, and how sure the grouping is) so the
//! person can merge, split, rename, mark private or skip before anything is created.
//!
//! The grouping is deterministic: the same plan gives the same domains, ids included. Edits are kept in the
//! plan's `domains.json` and applied to that state, never by re-clustering behind the person's back.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::inventory::{Inventory, RowState};

/// The most domains kept apart; the rest join the general one. A UI rule, not a hard limit (§8.1).
pub const MAX_DOMAINS: usize = 6;

/// The state's format version. A reader that finds another one refuses it.
pub const DOMAINS_VERSION: u32 = 1;

/// How sure the grouping is (§8.1): one folder is clear; several folders merged is mixed; no folder at all is
/// weak.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Confidence {
    Clear,
    Mixed,
    Weak,
}

/// One session in a domain, by what names it in the store.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionRef {
    pub tool: String,
    pub session_id: String,
    pub path: String,
    pub cwd: Option<String>,
    pub started_ms: Option<i64>,
    pub ended_ms: Option<i64>,
    pub messages: usize,
}

/// One group of the person's work.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Domain {
    /// Stable for the plan: `d-<hash8>` of the primary folder, or `general`.
    pub id: String,
    /// What the panel shows; the person can rename it.
    pub name: String,
    /// The folder the domain is built on, or `general`.
    pub key: String,
    pub folders: Vec<String>,
    pub sessions: Vec<SessionRef>,
    pub first_ms: Option<i64>,
    pub last_ms: Option<i64>,
    pub confidence: Confidence,
    /// A private domain never reaches a model pass or Global Memory (§11).
    pub private: bool,
    /// Skipped: shown, but nothing is created for it.
    pub skipped: bool,
}

/// The plan's domains, with the person's edits already applied.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DomainState {
    pub version: u32,
    pub plan_id: String,
    pub updated_ms: i64,
    pub domains: Vec<Domain>,
    #[serde(default)]
    pub privacy: super::privacy::Marks,
}

impl DomainState {
    /// The domain a session is in, if any.
    pub fn domain_of(&self, tool: &str, session_id: &str) -> Option<&Domain> {
        self.domains
            .iter()
            .find(|d| d.sessions.iter().any(|s| s.tool == tool && s.session_id == session_id))
    }

    /// The folders of private domains. Privacy covers everything inside each.
    pub fn private_folders(&self) -> Vec<String> {
        self.domains
            .iter()
            .filter(|d| d.private)
            .flat_map(|d| &d.sessions)
            .filter_map(|s| s.cwd.as_deref().map(normalise))
            .filter(|f| !f.is_empty())
            .collect()
    }

    /// Recompute a domain's evidence from its sessions: count, folders, dates and confidence.
    pub fn settle(&mut self) {
        for domain in &mut self.domains {
            domain.folders = {
                let mut folders: Vec<String> = domain
                    .sessions
                    .iter()
                    .filter_map(|s| s.cwd.as_deref().map(normalise))
                    .filter(|f| !f.is_empty())
                    .collect();
                folders.sort();
                folders.dedup();
                folders
            };
            domain.first_ms = domain.sessions.iter().filter_map(|s| s.started_ms).min();
            domain.last_ms = domain.sessions.iter().filter_map(|s| s.ended_ms).max();
            domain.confidence = match (domain.folders.len(), domain.key.as_str()) {
                (0, _) => Confidence::Weak,
                (1, _) => Confidence::Clear,
                _ => Confidence::Mixed,
            };
        }
    }
}

/// Build the domains of a plan's dry run. `now_ms` is the state's stamp.
pub fn build(inventory: &Inventory, now_ms: i64) -> DomainState {
    // The parsed sessions, by the folder they ran in. A duplicate is the same work and is not counted twice.
    let mut buckets: BTreeMap<String, Vec<SessionRef>> = BTreeMap::new();
    let mut general: Vec<SessionRef> = Vec::new();
    for row in inventory.sessions.iter().filter(|r| r.state == RowState::Parsed) {
        let reference = SessionRef {
            tool: row.tool.clone(),
            session_id: row.session_id.clone(),
            path: row.path.clone(),
            cwd: row.cwd.clone(),
            started_ms: row.started_ms,
            ended_ms: row.ended_ms,
            messages: row.messages,
        };
        match row.cwd.as_deref().map(normalise) {
            Some(key) if !key.is_empty() => buckets.entry(key).or_default().push(reference),
            _ => general.push(reference),
        }
    }
    // Deterministic: the largest domains first, ties by folder.
    let mut buckets: Vec<(String, Vec<SessionRef>)> = buckets.into_iter().collect();
    buckets.sort_by(|a, b| b.1.len().cmp(&a.1.len()).then_with(|| a.0.cmp(&b.0)));
    let mut domains = Vec::new();
    for (index, (key, sessions)) in buckets.into_iter().enumerate() {
        if index < MAX_DOMAINS {
            domains.push(domain_of(key, sessions, false));
        } else {
            general.extend(sessions);
        }
    }
    if !general.is_empty() || domains.is_empty() {
        domains.push(domain_of("general".to_string(), general, true));
    }
    let mut state = DomainState { version: DOMAINS_VERSION, plan_id: inventory.plan_id.clone(), updated_ms: now_ms, domains, privacy: Default::default() };
    state.settle();
    state
}

/// One domain from a folder and its sessions. `general` is the leftovers bucket, always named as such.
fn domain_of(key: String, sessions: Vec<SessionRef>, general: bool) -> Domain {
    let name = if general { "General".to_string() } else { display_name(&key) };
    Domain {
        id: if general { "general".to_string() } else { format!("d-{}", short_hash(&key)) },
        name,
        key,
        folders: Vec::new(),
        sessions,
        first_ms: None,
        last_ms: None,
        confidence: Confidence::Clear,
        private: false,
        skipped: false,
    }
}

/// A folder as the panel reads it: its last segment, with `-` and `_` read as spaces and the first letter
/// capitalised. A folder that is only a drive or a slash keeps its own name.
fn display_name(key: &str) -> String {
    let trimmed = key.trim_end_matches('/');
    let last = trimmed.rsplit('/').next().unwrap_or(trimmed);
    let words = last.replace(['-', '_'], " ");
    let words = words.trim();
    if words.is_empty() {
        return "Work".to_string();
    }
    let mut chars = words.chars();
    match chars.next() {
        Some(first) => format!("{}{}", first.to_uppercase(), chars.as_str()),
        None => "Work".to_string(),
    }
}

/// A working folder as one key: separators unified to `/`, a trailing separator dropped, and on Windows the
/// whole path lowercased, because a Windows path is case-insensitive: `C:\Work\Site` and `c:/work/site` are
/// one folder. The panel's name comes from the last segment and is capitalised whatever its case.
pub fn normalise(cwd: &str) -> String {
    let mut key = cwd.trim().replace('\\', "/");
    while key.len() > 1 && key.ends_with('/') {
        key.pop();
    }
    if cfg!(windows) || key.as_bytes().get(1) == Some(&b':') {
        key = key.to_lowercase();
    }
    key
}

fn short_hash(text: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(text.as_bytes());
    format!("{:x}", hasher.finalize()).chars().take(8).collect()
}

/// An edit the person makes to the map (§8.2). Every one is applied to the plan's state and saved.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "lowercase")]
pub enum Edit {
    Rename { id: String, name: String },
    Private { id: String, value: bool },
    Skip { id: String, value: bool },
    /// Merge `from` into `into`: sessions and folders move, `from` goes.
    Merge { from: String, into: String },
    /// Move one session to another domain.
    Move { tool: String, session_id: String, to: String },
    /// Take some sessions out of `id` into a new domain named `name`.
    Split { id: String, name: String, sessions: Vec<SessionRef> },
    /// Add a domain of the person's own, with no sessions yet.
    Add { name: String },
}

/// Apply an edit to the state, or say why it cannot be applied. The caller saves the state after a success.
pub fn apply(state: &mut DomainState, edit: &Edit) -> Result<(), String> {
    match edit {
        Edit::Rename { id, name } => {
            let name = name.trim();
            if name.is_empty() {
                return Err("a domain needs a name".to_string());
            }
            if name.chars().count() > 64 {
                return Err("a domain name is at most 64 characters".to_string());
            }
            let domain = find(state, id)?;
            domain.name = name.to_string();
        }
        Edit::Private { id, value } => find(state, id)?.private = *value,
        Edit::Skip { id, value } => find(state, id)?.skipped = *value,
        Edit::Merge { from, into } => {
            if from == into {
                return Err("a domain cannot merge into itself".to_string());
            }
            let source = find(state, from)?.clone();
            let target = find(state, into)?;
            target.sessions.extend(source.sessions);
            target.folders.extend(source.folders);
            target.private |= source.private;
            target.skipped |= source.skipped;
            state.domains.retain(|d| &d.id != from);
        }
        Edit::Move { tool, session_id, to } => {
            let from = state
                .domain_of(tool, session_id)
                .map(|d| d.id.clone())
                .ok_or_else(|| format!("no domain holds {tool} {session_id}"))?;
            if &from == to {
                return Ok(());
            }
            if !state.domains.iter().any(|d| &d.id == to) {
                return Err(format!("no domain called {to}"));
            }
            let position = state.domains.iter().position(|d| d.id == from).unwrap_or(0);
            let index = state.domains[position]
                .sessions
                .iter()
                .position(|s| s.tool == *tool && s.session_id == *session_id)
                .ok_or_else(|| "the session is not in that domain".to_string())?;
            let session = state.domains[position].sessions.remove(index);
            let target = state.domains.iter_mut().find(|d| &d.id == to).ok_or_else(|| format!("no domain called {to}"))?;
            target.sessions.push(session);
        }
        Edit::Split { id, name, sessions } => {
            let name = name.trim();
            if name.is_empty() || name.chars().count() > 64 {
                return Err("a split needs a name of at most 64 characters".to_string());
            }
            // A split keeps the source's flags: the new domain holds the same work, so it is private or skipped
            // exactly as the source was.
            let (source_private, source_skipped) = {
                let source = find(state, id)?;
                (source.private, source.skipped)
            };
            let mut taken = Vec::new();
            for wanted in sessions {
                let index = state.domains.iter().position(|d| d.id == *id).unwrap_or(0);
                let at = state.domains[index]
                    .sessions
                    .iter()
                    .position(|s| s.tool == wanted.tool && s.session_id == wanted.session_id)
                    .ok_or_else(|| format!("{} {} is not in that domain", wanted.tool, wanted.session_id))?;
                taken.push(state.domains[index].sessions.remove(at));
            }
            if taken.is_empty() {
                return Err("a split takes at least one session".to_string());
            }
            let id = next_id(state, &format!("{name}-{}", state.domains.len()));
            state.domains.push(domain_of(id.clone(), taken, false));
            let last = state.domains.len() - 1;
            state.domains[last].id = id;
            state.domains[last].name = name.to_string();
            state.domains[last].key = "split".to_string();
            state.domains[last].private = source_private;
            state.domains[last].skipped = source_skipped;
        }
        Edit::Add { name } => {
            let name = name.trim();
            if name.is_empty() || name.chars().count() > 64 {
                return Err("a domain needs a name of at most 64 characters".to_string());
            }
            let id = next_id(state, &format!("{name}-{}", state.domains.len()));
            let mut domain = domain_of(id.clone(), Vec::new(), false);
            domain.id = id;
            domain.name = name.to_string();
            domain.key = "added".to_string();
            state.domains.push(domain);
        }
    }
    state.settle();
    Ok(())
}

/// An id no domain has yet: the hash of the seed, then a counter when a merge has made that seed repeat.
fn next_id(state: &DomainState, seed: &str) -> String {
    let base = format!("d-{}", short_hash(seed));
    if !state.domains.iter().any(|d| d.id == base) {
        return base;
    }
    let mut counter = 2;
    loop {
        let candidate = format!("{base}-{counter}");
        if !state.domains.iter().any(|d| d.id == candidate) {
            return candidate;
        }
        counter += 1;
    }
}

fn find<'a>(state: &'a mut DomainState, id: &str) -> Result<&'a mut Domain, String> {
    state.domains.iter_mut().find(|d| d.id == id).ok_or_else(|| format!("no domain called {id}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::move_in::inventory::{Problem, SessionRow, Summary, ToolInventory};
    use crate::backend::move_in::stores::Tool;

    fn row(tool: &str, sid: &str, cwd: Option<&str>, at: i64) -> SessionRow {
        SessionRow {
            tool: tool.into(),
            session_id: sid.into(),
            path: format!("/h/{sid}.jsonl"),
            cwd: cwd.map(str::to_string),
            started_ms: Some(at),
            ended_ms: Some(at + 1000),
            messages: 3,
            bytes: 10,
            state: RowState::Parsed,
            content_hash: Some(format!("h{sid}")),
            reason: None,
        }
    }

    fn inventory(rows: Vec<SessionRow>) -> Inventory {
        Inventory {
            plan_id: "p1".into(),
            created_ms: 1,
            os: "linux".into(),
            consent: Default::default(),
            tools: vec![ToolInventory {
                tool: Tool::ClaudeCode,
                label: "Claude Code".into(),
                capability: "full".into(),
                limit_note: "".into(),
                found: true,
                paths: vec!["/h".into()],
                sessions: rows.len(),
                parsed: rows.len(),
                skipped: 0,
                bytes: 10,
                started_ms: None,
                ended_ms: None,
                projects: vec![],
            }],
            sessions: rows,
            problems: Vec::<Problem>::new(),
            summary: Summary::default(),
        }
    }

    #[test]
    fn sessions_group_by_their_folder_with_evidence() {
        let inv = inventory(vec![
            row("claude_code", "s1", Some("/work/site"), 10),
            row("codex", "s2", Some("/work/site/"), 20),
            row("claude_code", "s3", Some("/work/api"), 30),
            row("claude_code", "s4", None, 40),
            row("claude_code", "dup", Some("/work/api"), 50),
        ]);
        // The duplicate row is not parsed, so it is the same work and is left out.
        let mut inv = inv;
        inv.sessions[4].state = RowState::Skipped;
        let state = build(&inv, 1_700_000_000_000);
        assert_eq!(state.version, DOMAINS_VERSION);
        let site = state.domains.iter().find(|d| d.key == "/work/site").unwrap();
        assert_eq!((site.sessions.len(), site.name.as_str(), site.confidence), (2, "Site", Confidence::Clear));
        assert_eq!((site.first_ms, site.last_ms), (Some(10), Some(1_020)));
        assert_eq!(site.folders, vec!["/work/site".to_string()]);
        let api = state.domains.iter().find(|d| d.key == "/work/api").unwrap();
        assert_eq!(api.sessions.len(), 1);
        let general = state.domains.iter().find(|d| d.id == "general").unwrap();
        assert_eq!(general.sessions.len(), 1, "the path-less session");
        assert_eq!(general.confidence, Confidence::Weak);
    }

    #[test]
    fn the_largest_domains_stay_apart_and_the_rest_join_the_general_one() {
        let mut rows = Vec::new();
        for index in 0..(MAX_DOMAINS + 3) {
            rows.push(row("claude_code", &format!("s{index}"), Some(&format!("/w/repo{index}")), index as i64));
        }
        let state = build(&inventory(rows), 1);
        // Six kept apart, the rest (3 folders with one session each) in general.
        assert_eq!(state.domains.len(), MAX_DOMAINS + 1);
        let general = state.domains.iter().find(|d| d.id == "general").unwrap();
        assert_eq!(general.sessions.len(), 3);
        assert_eq!(general.folders.len(), 3);
        assert_eq!(general.confidence, Confidence::Mixed);
    }

    #[test]
    fn the_same_plan_gives_the_same_domains() {
        let rows = vec![row("claude_code", "s1", Some("/w/a"), 1), row("codex", "s2", Some("/w/b"), 2)];
        let first = build(&inventory(rows.clone()), 1);
        let second = build(&inventory(rows), 1);
        assert_eq!(first, second);
        assert!(first.domains.iter().all(|d| d.id == "general" || d.id.starts_with("d-")));
    }

    #[test]
    fn a_windows_folder_is_one_folder_however_it_is_spelled() {
        // On every host, a drive-letter path is case-insensitive: the two spellings make one key.
        assert_eq!(normalise("C:\\Work\\Site\\"), normalise("c:/work/site"));
        assert_eq!(normalise("C:\\Work\\Site\\"), "c:/work/site");
        assert_eq!(normalise("/work/site///"), "/work/site");
    }

    #[test]
    fn an_edit_changes_the_state_and_evidence_is_recomputed() {
        let mut state = build(&inventory(vec![row("claude_code", "s1", Some("/w/a"), 1), row("claude_code", "s2", Some("/w/b"), 2)]), 1);
        let a = state.domains.iter().find(|d| d.key == "/w/a").unwrap().id.clone();
        let b = state.domains.iter().find(|d| d.key == "/w/b").unwrap().id.clone();

        apply(&mut state, &Edit::Rename { id: a.clone(), name: "Website".into() }).unwrap();
        assert_eq!(state.domains.iter().find(|d| d.id == a).unwrap().name, "Website");
        apply(&mut state, &Edit::Private { id: a.clone(), value: true }).unwrap();
        assert!(state.domains.iter().find(|d| d.id == a).unwrap().private);

        apply(&mut state, &Edit::Merge { from: b.clone(), into: a.clone() }).unwrap();
        assert_eq!(state.domains.iter().filter(|d| d.id == b).count(), 0);
        let merged = state.domains.iter().find(|d| d.id == a).unwrap();
        assert_eq!(merged.sessions.len(), 2);
        assert_eq!(merged.confidence, Confidence::Mixed, "two folders");
        assert!(merged.folders.contains(&"/w/b".to_string()));

        // Moving one session back out splits the evidence again.
        apply(&mut state, &Edit::Add { name: "API".into() }).unwrap();
        let api = state.domains.iter().find(|d| d.name == "API").unwrap().id.clone();
        apply(&mut state, &Edit::Move { tool: "claude_code".into(), session_id: "s2".into(), to: api.clone() }).unwrap();
        assert_eq!(state.domains.iter().find(|d| d.id == api).unwrap().sessions.len(), 1);
        assert_eq!(state.domains.iter().find(|d| d.id == a).unwrap().sessions.len(), 1);
    }

    #[test]
    fn a_split_needs_a_name_and_sessions_and_a_rename_is_bounded() {
        let mut state = build(&inventory(vec![row("claude_code", "s1", Some("/w/a"), 1)]), 1);
        let a = state.domains[0].id.clone();
        assert!(apply(&mut state, &Edit::Rename { id: a.clone(), name: "  ".into() }).is_err());
        assert!(apply(&mut state, &Edit::Rename { id: a.clone(), name: "x".repeat(65) }).is_err());
        let sessions = state.domains[0].sessions[0].clone();
        apply(&mut state, &Edit::Split { id: a.clone(), name: "Part".into(), sessions: vec![sessions] }).unwrap();
        let part = state.domains.iter().find(|d| d.name == "Part").unwrap();
        assert_eq!(part.sessions.len(), 1);
        assert!(apply(&mut state, &Edit::Merge { from: "general".into(), into: "general".into() }).is_err());
    }

    #[test]
    fn a_new_domain_never_reuses_an_id() {
        let mut state = build(&inventory(vec![row("claude_code", "s1", Some("/w/a"), 1), row("claude_code", "s2", Some("/w/b"), 2)]), 1);
        apply(&mut state, &Edit::Add { name: "X".into() }).unwrap();
        let first = state.domains.iter().find(|d| d.name == "X").unwrap().id.clone();
        let a = state.domains.iter().find(|d| d.key == "/w/a").unwrap().id.clone();
        let b = state.domains.iter().find(|d| d.key == "/w/b").unwrap().id.clone();
        apply(&mut state, &Edit::Merge { from: a, into: b }).unwrap();
        // The add/merge/add sequence the review described: the length is the same as before the first add.
        apply(&mut state, &Edit::Add { name: "X".into() }).unwrap();
        let ids: Vec<String> = state.domains.iter().filter(|d| d.name == "X").map(|d| d.id.clone()).collect();
        assert_eq!(ids.len(), 2, "{ids:?}");
        assert_ne!(ids[0], ids[1], "two domains with one id");
        assert!(state.domains.iter().any(|d| d.id == first));
    }

    #[test]
    fn a_split_keeps_the_sources_private_and_skipped_flags() {
        let mut state = build(&inventory(vec![row("claude_code", "s1", Some("/w/a"), 1)]), 1);
        let source = state.domains[0].id.clone();
        apply(&mut state, &Edit::Private { id: source.clone(), value: true }).unwrap();
        apply(&mut state, &Edit::Skip { id: source.clone(), value: true }).unwrap();
        let sessions = state.domains[0].sessions[0].clone();
        apply(&mut state, &Edit::Split { id: source, name: "Part".into(), sessions: vec![sessions] }).unwrap();
        let part = state.domains.iter().find(|d| d.name == "Part").unwrap();
        assert!(part.private && part.skipped, "a split of a private, skipped domain keeps both flags");
    }

    #[test]
    fn a_missing_domain_is_an_error_not_a_panic() {
        let mut state = build(&inventory(vec![]), 1);
        assert!(apply(&mut state, &Edit::Rename { id: "nope".into(), name: "x".into() }).is_err());
    }
}
