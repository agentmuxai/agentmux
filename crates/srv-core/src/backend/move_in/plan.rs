// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Where a dry run keeps what it found, so the next step and the person can read it back (§6.4, §13).
//!
//! One plan is one folder under the AgentMux data directory: `move-in/<plan-id>/`. It holds the plan
//! itself as NDJSON (a header line, one line per session, a summary line) for the steps that read it, the
//! inventory the panel showed, and nothing else. A later run writes a new plan folder and points
//! `last.json` at it; no plan is ever edited in place, and the pointer is what "the last dry run" means.
//! The files are written through a temporary name and a rename, so a crash leaves no half a plan that
//! reads as one.

use std::io::Write;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::inventory::Inventory;

/// The folder under the data directory that holds every plan.
pub const PLAN_ROOT: &str = "move-in";
/// The pointer to the plan a later step reads.
pub const LAST_JSON: &str = "last.json";
/// The plan itself, one JSON object per line.
pub const PLAN_NDJSON: &str = "plan.ndjson";
/// The inventory the panel showed, as it was returned.
pub const INVENTORY_JSON: &str = "inventory.json";
/// The report of the plan's import, when one has run.
pub const INGEST_REPORT: &str = "ingest-report.json";
/// The plan's domain map and the person's edits to it.
pub const DOMAINS_JSON: &str = "domains.json";
/// The plan's proposed team and the person's choices.
pub const TEAM_JSON: &str = "team.json";
/// What the ready step made for the plan: the agents and folders undo removes (§14.1, §16).
pub const READY_JSON: &str = "ready.json";
/// The dreaming jobs for the plan's created agents: each agent's scope, its estimate, and every pass it ran (§10).
pub const DREAMING_JSON: &str = "dreaming.json";
/// The approved agents the last create could not make, and why.
pub const FAILURES_JSON: &str = "create_failures.json";
/// The decisions the person gave the MuxAPI actions for this plan: who asked, what they allowed, and how the
/// person answered (§15).
pub const APPROVALS_JSON: &str = "approvals.json";

/// The approval log's format version.
pub const APPROVALS_VERSION: u32 = 1;

/// One person's answer to a MuxAPI action, kept with the plan it was given for.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Approval {
    /// The action: `inventory`, `run` or `undo` (the actions that ask the person).
    pub action: String,
    /// When the person answered.
    pub at_ms: i64,
    /// The agent that asked, as the srv recorded it (its name and slug).
    pub requested_by: String,
    /// The person's answer (`approved` or `refused`), or how an approved step ended (`completed`, `partly_done`
    /// when some approved agents were not made, or `failed`).
    pub outcome: String,
    /// How the answer was given: `user_turn`, `now`, `deadline`, `headless`, `setting`, `existing_consent`,
    /// `stopped` or `gone`.
    pub via: String,
    /// What the person approved: the consent choices, or what the steps did.
    #[serde(default)]
    pub detail: serde_json::Value,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ApprovalLog {
    pub version: u32,
    #[serde(default)]
    pub approvals: Vec<Approval>,
}

/// The approvals recorded against `plan_id`; a plan with none has an empty log.
pub fn read_approvals(data_dir: &Path, plan_id: &str) -> Result<Vec<Approval>, String> {
    let path = plan_dir(data_dir, plan_id).join(APPROVALS_JSON);
    let text = match std::fs::read_to_string(&path) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(format!("the approvals could not be read: {e}")),
    };
    let log: ApprovalLog = serde_json::from_str(&text).map_err(|e| format!("the approvals could not be read: {e}"))?;
    if log.version != APPROVALS_VERSION {
        return Err(format!(
            "the approvals were written by another version ({}); this build reads {APPROVALS_VERSION}",
            log.version
        ));
    }
    Ok(log.approvals)
}

/// Append one approval to the plan's log. Read, append and write as one step so two actions cannot lose one
/// another's record.
pub fn append_approval(data_dir: &Path, plan_id: &str, approval: &Approval) -> std::io::Result<()> {
    static APPROVALS: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _guard = APPROVALS.lock().unwrap_or_else(|e| e.into_inner());
    let mut approvals = read_approvals(data_dir, plan_id).map_err(std::io::Error::other)?;
    approvals.push(approval.clone());
    let dir = plan_dir(data_dir, plan_id);
    std::fs::create_dir_all(&dir)?;
    let log = ApprovalLog { version: APPROVALS_VERSION, approvals };
    write_atomic(&dir.join(APPROVALS_JSON), serde_json::to_string_pretty(&log)?.as_bytes())
}

/// The plan format's version. A reader that finds another one refuses it rather than guessing.
pub const PLAN_VERSION: u32 = 1;

/// The first line of a plan: which plan, when, on which system, and what the person consented to.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlanHeader {
    pub kind: String,
    pub version: u32,
    pub plan_id: String,
    pub created_ms: i64,
    pub os: String,
    pub consent: Consent,
}

/// What the person allowed in the panel. A later step reads it rather than asking again, and undo names
/// what was created under it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Consent {
    /// A model may label domains and write memory drafts. Off unless the person turned it on.
    pub model: bool,
    /// The store ids the person left checked.
    pub tools: Vec<String>,
    /// Folders the person added, beyond the known stores (repositories, a downloads folder).
    pub extra_folders: Vec<String>,
    /// Paths or globs never read.
    pub exclusions: Vec<String>,
}

/// One line of a plan: a session the dry run found, or the closing summary.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum PlanLine {
    /// A session, read or refused, with what the inventory knows about it.
    Session(PlanSession),
    /// What the plan holds, in one line.
    Summary(PlanSummary),
}

/// A session's line in the plan.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlanSession {
    pub tool: String,
    pub session_id: String,
    pub path: String,
    pub cwd: Option<String>,
    pub started_ms: Option<i64>,
    pub ended_ms: Option<i64>,
    pub messages: usize,
    pub bytes: u64,
    /// `parsed`, `skipped` (a duplicate) or `failed` (with its reason).
    pub state: String,
    pub content_hash: Option<String>,
    pub reason: Option<String>,
}

/// The plan's closing line.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlanSummary {
    pub sessions: usize,
    pub bytes: u64,
    pub duplicates: usize,
    pub failed: usize,
}

/// Where the plan a dry run wrote is, and the pointer a reader follows.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PlanPaths {
    pub dir: String,
    pub plan: String,
    pub inventory: String,
}

/// A plan folder's id: sortable (a later plan sorts after) and unique to the millisecond.
pub fn new_plan_id(now_ms: i64) -> String {
    format!("{now_ms}-{}", std::process::id())
}

/// The folder a plan id lives in.
pub fn plan_dir(data_dir: &Path, plan_id: &str) -> PathBuf {
    data_dir.join(PLAN_ROOT).join(plan_id)
}

/// Every line of `inventory` as the plan writes it.
pub fn lines_of(inventory: &Inventory) -> Vec<PlanLine> {
    let mut lines: Vec<PlanLine> = inventory
        .sessions
        .iter()
        .map(|s| {
            PlanLine::Session(PlanSession {
                tool: s.tool.clone(),
                session_id: s.session_id.clone(),
                path: s.path.clone(),
                cwd: s.cwd.clone(),
                started_ms: s.started_ms,
                ended_ms: s.ended_ms,
                messages: s.messages,
                bytes: s.bytes,
                state: s.state.name().to_string(),
                content_hash: s.content_hash.clone(),
                reason: s.reason.clone(),
            })
        })
        .collect();
    lines.push(PlanLine::Summary(PlanSummary {
        sessions: inventory.summary.sessions,
        bytes: inventory.summary.bytes,
        duplicates: inventory.summary.duplicates,
        failed: inventory.summary.failed,
    }));
    lines
}

/// Write `inventory` as a plan under `data_dir/<PLAN_ROOT>/<plan-id>/` and point `last.json` at it.
/// The files are written beside their names and renamed into place, so a reader never sees half of one.
pub fn write(data_dir: &Path, inventory: &Inventory) -> std::io::Result<PlanPaths> {
    let dir = plan_dir(data_dir, &inventory.plan_id);
    std::fs::create_dir_all(&dir)?;
    let mut body = String::new();
    body.push_str(&serde_json::to_string(&PlanHeader {
        kind: "plan".to_string(),
        version: PLAN_VERSION,
        plan_id: inventory.plan_id.clone(),
        created_ms: inventory.created_ms,
        os: inventory.os.clone(),
        consent: inventory.consent.clone(),
    })?);
    body.push('\n');
    for line in lines_of(inventory) {
        body.push_str(&serde_json::to_string(&line)?);
        body.push('\n');
    }
    let plan = dir.join(PLAN_NDJSON);
    write_atomic(&plan, body.as_bytes())?;
    let inventory_json = dir.join(INVENTORY_JSON);
    write_atomic(&inventory_json, serde_json::to_string_pretty(inventory)?.as_bytes())?;
    let last = data_dir.join(PLAN_ROOT).join(LAST_JSON);
    write_atomic(
        &last,
        serde_json::to_string(&serde_json::json!({
            "planId": inventory.plan_id,
            "createdMs": inventory.created_ms,
        }))?
        .as_bytes(),
    )?;
    Ok(PlanPaths {
        dir: dir.to_string_lossy().into_owned(),
        plan: plan.to_string_lossy().into_owned(),
        inventory: inventory_json.to_string_lossy().into_owned(),
    })
}

/// The id of the most recent plan, when there is one.
pub fn last_plan_id(data_dir: &Path) -> Option<String> {
    let text = std::fs::read_to_string(data_dir.join(PLAN_ROOT).join(LAST_JSON)).ok()?;
    let v: serde_json::Value = serde_json::from_str(&text).ok()?;
    v.get("planId")?.as_str().map(str::to_string)
}

/// The inventory of the most recent plan, read back.
pub fn read_last(data_dir: &Path) -> Option<Inventory> {
    let id = last_plan_id(data_dir)?;
    read(data_dir, &id)
}

/// Whether an id is one this build wrote: a single plan-folder name, never a path.
pub fn valid_plan_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 120
        && !id.contains('/')
        && !id.contains('\\')
        && !id.contains(':')
        && !id.contains("..")
        && id != "."
}

/// The inventory of one plan, read back from its folder.
pub fn read(data_dir: &Path, plan_id: &str) -> Option<Inventory> {
    let text = std::fs::read_to_string(plan_dir(data_dir, plan_id).join(INVENTORY_JSON)).ok()?;
    serde_json::from_str(&text).ok()
}

/// Write an import's report beside its plan, so the panel can show what a finished run did.
pub fn write_ingest_report(data_dir: &Path, plan_id: &str, report: &super::ingest::Report) -> std::io::Result<()> {
    let dir = plan_dir(data_dir, plan_id);
    std::fs::create_dir_all(&dir)?;
    write_atomic(&dir.join(INGEST_REPORT), serde_json::to_string_pretty(report)?.as_bytes())
}

/// Write the plan's domain map beside it.
pub fn write_domains(data_dir: &Path, state: &super::domains::DomainState) -> std::io::Result<()> {
    let dir = plan_dir(data_dir, &state.plan_id);
    std::fs::create_dir_all(&dir)?;
    write_atomic(&dir.join(DOMAINS_JSON), serde_json::to_string_pretty(state)?.as_bytes())
}

/// The plan's domain map, when one was built.
pub fn read_domains(data_dir: &Path, plan_id: &str) -> Result<Option<super::domains::DomainState>, String> {
    let path = plan_dir(data_dir, plan_id).join(DOMAINS_JSON);
    let text = match std::fs::read_to_string(&path) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("the map could not be read: {e}")),
    };
    let state: super::domains::DomainState =
        serde_json::from_str(&text).map_err(|e| format!("the map could not be read: {e}"))?;
    if state.version != super::domains::DOMAINS_VERSION {
        return Err(format!("the map was written by another version ({}); this build reads {}", state.version, super::domains::DOMAINS_VERSION));
    }
    Ok(Some(state))
}

/// Write the plan's team proposal beside it.
pub fn write_team(data_dir: &Path, state: &super::team::TeamState) -> std::io::Result<()> {
    let dir = plan_dir(data_dir, &state.plan_id);
    std::fs::create_dir_all(&dir)?;
    write_atomic(&dir.join(TEAM_JSON), serde_json::to_string_pretty(state)?.as_bytes())
}

/// The plan's team proposal, when one was built.
pub fn read_team(data_dir: &Path, plan_id: &str) -> Result<Option<super::team::TeamState>, String> {
    let path = plan_dir(data_dir, plan_id).join(TEAM_JSON);
    let text = match std::fs::read_to_string(&path) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("the team proposal could not be read: {e}")),
    };
    let state: super::team::TeamState =
        serde_json::from_str(&text).map_err(|e| format!("the team proposal could not be read: {e}"))?;
    if state.version != super::team::TEAM_VERSION {
        return Err(format!(
            "the team proposal was written by another version ({}); this build reads {}",
            state.version,
            super::team::TEAM_VERSION
        ));
    }
    Ok(Some(state))
}

/// The import report of a plan, when one ran.
pub fn read_ingest_report(data_dir: &Path, plan_id: &str) -> Option<super::ingest::Report> {
    let text = std::fs::read_to_string(plan_dir(data_dir, plan_id).join(INGEST_REPORT)).ok()?;
    serde_json::from_str(&text).ok()
}

/// Write the ready step's record beside the plan.
pub fn write_ready(data_dir: &Path, state: &super::create::ReadyState) -> std::io::Result<()> {
    let dir = plan_dir(data_dir, &state.plan_id);
    std::fs::create_dir_all(&dir)?;
    write_atomic(&dir.join(READY_JSON), serde_json::to_string_pretty(state)?.as_bytes())
}

/// The ready step's record, when one was written. A record from another version is refused rather than read
/// over, so undo never removes what it cannot name.
pub fn read_ready(data_dir: &Path, plan_id: &str) -> Result<Option<super::create::ReadyState>, String> {
    let path = plan_dir(data_dir, plan_id).join(READY_JSON);
    let text = match std::fs::read_to_string(&path) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("the ready record could not be read: {e}")),
    };
    let state: super::create::ReadyState = serde_json::from_str(&text).map_err(|e| format!("the ready record could not be read: {e}"))?;
    if state.version != super::create::READY_VERSION {
        return Err(format!(
            "the ready record was written by another version ({}); this build reads {}",
            state.version,
            super::create::READY_VERSION
        ));
    }
    Ok(Some(state))
}

/// Keep which approved agents the last create could not make, so a later status, also after a restart, names
/// them. An empty list replaces an earlier one.
pub fn write_create_failures(data_dir: &Path, plan_id: &str, failures: &[super::create::CreateFailure]) -> std::io::Result<()> {
    let dir = plan_dir(data_dir, plan_id);
    std::fs::create_dir_all(&dir)?;
    write_atomic(&dir.join(FAILURES_JSON), serde_json::to_string_pretty(failures)?.as_bytes())
}

/// What the last create could not make: none when no create ran or it cannot be read.
pub fn read_create_failures(data_dir: &Path, plan_id: &str) -> Vec<super::create::CreateFailure> {
    let text = std::fs::read_to_string(plan_dir(data_dir, plan_id).join(FAILURES_JSON)).ok();
    text.and_then(|text| serde_json::from_str(&text).ok()).unwrap_or_default()
}

/// Write the dreaming record beside the plan.
pub fn write_dreaming(data_dir: &Path, state: &super::dream::State) -> std::io::Result<()> {
    let dir = plan_dir(data_dir, &state.plan_id);
    std::fs::create_dir_all(&dir)?;
    write_atomic(&dir.join(DREAMING_JSON), serde_json::to_string_pretty(state)?.as_bytes())
}

/// The plan's dreaming record, when one was written. A record from another version is refused rather than read over.
pub fn read_dreaming(data_dir: &Path, plan_id: &str) -> Result<Option<super::dream::State>, String> {
    let path = plan_dir(data_dir, plan_id).join(DREAMING_JSON);
    let text = match std::fs::read_to_string(&path) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("the dreaming record could not be read: {e}")),
    };
    let state: super::dream::State =
        serde_json::from_str(&text).map_err(|e| format!("the dreaming record could not be read: {e}"))?;
    if state.version != super::dream::DREAMING_VERSION {
        return Err(format!(
            "the dreaming record was written by another version ({}); this build reads {}",
            state.version,
            super::dream::DREAMING_VERSION
        ));
    }
    Ok(Some(state))
}

/// Write `bytes` to `path` through `<path>.part`, renamed the moment it is complete.
pub(super) fn write_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    write_atomic_with(path, bytes, false)
}

/// [`write_atomic`] for a file that holds secrets: on Unix the part file is made readable by its owner alone before its
/// first byte is written (so no other user reads it while it is written, or from a part file a failed write leaves), a
/// failure to make it so is the write's failure, and a part file a failed write leaves is removed.
pub(super) fn write_atomic_private(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    write_atomic_with(path, bytes, true)
}

/// The part file, created for writing; for `private` one that only its owner can read.
fn create_part(part: &Path, private: bool) -> std::io::Result<std::fs::File> {
    #[cfg(unix)]
    if private {
        use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
        let file = std::fs::OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(part)?;
        // A part file that was already there keeps the mode it had when it is opened: set it before anything is written.
        file.set_permissions(std::fs::Permissions::from_mode(0o600))?;
        return Ok(file);
    }
    let _ = private;
    std::fs::File::create(part)
}

fn write_atomic_with(path: &Path, bytes: &[u8], private: bool) -> std::io::Result<()> {
    // One temporary per call: two runs finishing together must not write the same part file.
    use std::sync::atomic::{AtomicU64, Ordering};
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let part = path.with_extension(format!(
        "{}.{}.{}.part",
        path.extension().and_then(|e| e.to_str()).unwrap_or(""),
        std::process::id(),
        SEQ.fetch_add(1, Ordering::Relaxed)
    ));
    let written = create_part(&part, private).and_then(|mut f| {
        f.write_all(bytes)?;
        f.sync_all()
    });
    if let Err(e) = written {
        if private {
            let _ = std::fs::remove_file(&part);
        }
        return Err(e);
    }
    let renamed = std::fs::rename(&part, path);
    if renamed.is_err() && private {
        let _ = std::fs::remove_file(&part);
    }
    renamed
}

/// A plan whose agents are still there.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EarlierPlan {
    pub plan_id: String,
    pub created_ms: i64,
    pub agents: usize,
}

/// The plans other than `except` with agents no Undo has taken away, newest first: a later dry run moves the
/// pane on, and these are how it is brought back to one.
pub fn plans_with_agents(data_dir: &Path, except: &str) -> Vec<EarlierPlan> {
    let Ok(entries) = std::fs::read_dir(data_dir.join(PLAN_ROOT)) else { return Vec::new() };
    let mut found: Vec<EarlierPlan> = entries
        .flatten()
        .filter_map(|entry| entry.file_name().to_str().map(str::to_string))
        .filter(|id| id != except && valid_plan_id(id))
        .filter_map(|id| {
            let ready = read_ready(data_dir, &id).ok().flatten()?;
            // `removed` alone is an Undo that could not finish: the plan stays listed so it can be finished.
            (ready.undone_ms.is_none() && !(ready.agents.is_empty() && ready.removed.is_empty()))
                .then(|| EarlierPlan { plan_id: id, created_ms: ready.created_ms, agents: ready.agents.len() })
        })
        .collect();
    found.sort_by(|a, b| b.created_ms.cmp(&a.created_ms).then_with(|| b.plan_id.cmp(&a.plan_id)));
    found
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::move_in::inventory::{Problem, RowState, SessionRow, Summary, ToolInventory};
    use crate::backend::move_in::stores::Tool;

    #[test]
    fn earlier_plans_are_those_whose_agents_are_still_there() {
        use crate::backend::move_in::create::{CreatedAgent, ReadyState};
        let dir = tempfile::tempdir().unwrap();
        let data = dir.path();
        let agent = CreatedAgent {
            proposed_id: "a-1".into(),
            domain_id: "d".into(),
            domain_name: "Site".into(),
            definition_id: "def-1".into(),
            slug: "webby".into(),
            name: "Webby".into(),
            provider: "claude".into(),
            workspace: String::new(),
            workspace_created: false,
            instance_stub_id: None,
            sessions: Vec::new(),
            created_ms: 1,
        };
        let ready = |plan_id: &str, created_ms: i64, undone_ms: Option<i64>, agents: Vec<CreatedAgent>| ReadyState {
            version: 1,
            plan_id: plan_id.into(),
            created_ms,
            undone_ms,
            agents,
            removed: Vec::new(),
        };
        for state in [
            ready("old", 1, None, vec![agent.clone()]),
            ready("undone", 2, Some(3), vec![agent.clone()]),
            ready("empty", 4, None, Vec::new()),
            ready("current", 5, None, vec![agent.clone()]),
        ] {
            super::write_ready(data, &state).unwrap();
        }

        // Every agent gone, but the Undo did not finish.
        let mut unfinished = ready("unfinished", 0, None, Vec::new());
        unfinished.removed.push(agent.clone());
        super::write_ready(data, &unfinished).unwrap();

        let found = super::plans_with_agents(data, "current");

        assert_eq!(
            found,
            [
                super::EarlierPlan { plan_id: "old".into(), created_ms: 1, agents: 1 },
                super::EarlierPlan { plan_id: "unfinished".into(), created_ms: 0, agents: 0 },
            ]
        );
    }

    /// A private part file is the owner's alone from the moment it exists, whatever the umask makes of a plain create, and
    /// the file it is renamed to keeps that.
    #[cfg(unix)]
    #[test]
    fn a_file_of_secrets_is_private_from_its_first_byte() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        let part = dir.path().join("fresh.part");
        drop(create_part(&part, true).unwrap());
        assert_eq!(mode(&part), 0o600, "no byte is written before it is private");
        // A part file that was already there, readable by others, is made private before it is written to.
        let stale = dir.path().join("stale.part");
        std::fs::write(&stale, b"old").unwrap();
        std::fs::set_permissions(&stale, std::fs::Permissions::from_mode(0o644)).unwrap();
        drop(create_part(&stale, true).unwrap());
        assert_eq!(mode(&stale), 0o600);
        let out = dir.path().join("secrets.json");
        write_atomic_private(&out, b"{}").unwrap();
        assert_eq!(mode(&out), 0o600);
        assert_eq!(std::fs::read(&out).unwrap(), b"{}");
        assert!(std::fs::read_dir(dir.path()).unwrap().all(|e| !e.unwrap().file_name().to_string_lossy().ends_with(".json.part")), "no part file is left");
    }

    #[test]
    fn a_failed_private_write_leaves_no_part_file_and_says_so() {
        let dir = tempfile::tempdir().unwrap();
        // The target's folder is not there: the part file cannot be made, and the error is the write's.
        let missing = dir.path().join("nope").join("secrets.json");
        assert!(write_atomic_private(&missing, b"{}").is_err());
        // A target that is a folder cannot be renamed over: the write fails, and the secrets stay in no part file.
        let blocked = dir.path().join("secrets.json");
        std::fs::create_dir(&blocked).unwrap();
        std::fs::write(blocked.join("x"), b"x").unwrap();
        assert!(write_atomic_private(&blocked, b"{}").is_err());
        assert!(std::fs::read_dir(dir.path()).unwrap().all(|e| !e.unwrap().file_name().to_string_lossy().ends_with(".part")), "no part file is left");
    }

    fn sample() -> Inventory {
        Inventory {
            plan_id: "p1".into(),
            created_ms: 1_700_000_000_000,
            os: "linux".into(),
            consent: Consent { model: false, tools: vec!["claude_code".into()], extra_folders: Vec::new(), exclusions: Vec::new() },
            tools: vec![ToolInventory {
                tool: Tool::ClaudeCode,
                label: "Claude Code".into(),
                capability: "full".into(),
                limit_note: "".into(),
                found: true,
                paths: vec!["/h/.claude/projects".into()],
                sessions: 1,
                parsed: 1,
                skipped: 0,
                bytes: 12,
                started_ms: Some(10),
                ended_ms: Some(20),
                projects: vec!["/w/site".into()],
            }],
            sessions: vec![SessionRow {
                tool: "claude_code".into(),
                session_id: "s1".into(),
                path: "/h/.claude/projects/x/s1.jsonl".into(),
                cwd: Some("/w/site".into()),
                started_ms: Some(10),
                ended_ms: Some(20),
                messages: 3,
                bytes: 12,
                state: RowState::Parsed,
                content_hash: Some("abcdef01".into()),
                reason: None,
            }],
            problems: vec![Problem { tool: "codex".into(), path: "/h/.codex/x.zst".into(), reason: "truncated".into(), report: None }],
            summary: Summary { sessions: 1, parsed: 1, duplicates: 0, failed: 0, bytes: 12, projects: 1 },
        }
    }

    #[test]
    fn a_plan_round_trips_and_points_at_itself() {
        let dir = tempfile::tempdir().unwrap();
        let inv = sample();
        let paths = write(dir.path(), &inv).unwrap();
        assert!(std::path::Path::new(&paths.plan).exists());
        assert_eq!(last_plan_id(dir.path()).as_deref(), Some("p1"));
        assert_eq!(read_last(dir.path()).unwrap(), inv);
        assert_eq!(read(dir.path(), "nope"), None);
    }

    #[test]
    fn the_ndjson_is_a_header_lines_and_a_summary() {
        let dir = tempfile::tempdir().unwrap();
        let inv = sample();
        write(dir.path(), &inv).unwrap();
        let text = std::fs::read_to_string(plan_dir(dir.path(), "p1").join(PLAN_NDJSON)).unwrap();
        let lines: Vec<serde_json::Value> = text.lines().map(|l| serde_json::from_str(l).unwrap()).collect();
        assert_eq!(lines.len(), 3, "header, one session, summary");
        assert_eq!((lines[0]["kind"].as_str(), lines[0]["version"].as_u64()), (Some("plan"), Some(1)));
        assert_eq!(lines[1]["kind"], "session");
        assert_eq!(lines[1]["contentHash"], "abcdef01");
        assert_eq!((lines[2]["kind"].as_str(), lines[2]["sessions"].as_u64()), (Some("summary"), Some(1)));
        assert_eq!(lines[0]["consent"]["model"], false);
    }

    #[test]
    fn writing_the_same_plan_again_leaves_no_part_file_behind() {
        let dir = tempfile::tempdir().unwrap();
        let inv = sample();
        write(dir.path(), &inv).unwrap();
        write(dir.path(), &inv).unwrap();
        let leftovers: Vec<_> = std::fs::read_dir(plan_dir(dir.path(), "p1"))
            .unwrap()
            .filter_map(|e| e.ok())
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|n| n.ends_with(".part"))
            .collect();
        assert!(leftovers.is_empty(), "{leftovers:?}");
    }

    #[test]
    fn approvals_are_kept_with_their_plan_and_none_are_invented_for_another() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(read_approvals(dir.path(), "p1").unwrap(), Vec::new());
        let approval = Approval {
            action: "run".to_string(),
            at_ms: 123,
            requested_by: "Deephar (deephar)".to_string(),
            outcome: "approved".to_string(),
            via: "now".to_string(),
            detail: serde_json::json!({ "imported": 2 }),
        };
        append_approval(dir.path(), "p1", &approval).unwrap();
        append_approval(dir.path(), "p1", &Approval { action: "undo".to_string(), ..approval.clone() }).unwrap();
        let kept = read_approvals(dir.path(), "p1").unwrap();
        assert_eq!(kept.len(), 2);
        assert_eq!(kept[0], approval);
        assert_eq!(kept[1].action, "undo");
        assert_eq!(read_approvals(dir.path(), "p2").unwrap(), Vec::new());
    }

    #[test]
    fn approvals_from_another_version_are_refused_rather_than_guessed() {
        let dir = tempfile::tempdir().unwrap();
        let plan = plan_dir(dir.path(), "p1");
        std::fs::create_dir_all(&plan).unwrap();
        std::fs::write(plan.join(APPROVALS_JSON), r#"{"version": 99, "approvals": []}"#).unwrap();
        assert!(read_approvals(dir.path(), "p1").unwrap_err().contains("another version"));
    }
}
