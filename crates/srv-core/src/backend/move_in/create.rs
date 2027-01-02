// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Creating the approved team (SPEC_MOVE_IN_MIGRATION_2026_12_11.md §9.1, §14.1) and undoing it (§16).
//!
//! One agent per approved proposal, made one at a time through the host's own definition path, so a duplicate
//! name or a missing folder fails that agent alone and the others are still made. Nothing is started: an agent
//! runs when the person opens it. The record kept beside the plan names every agent and folder this step made,
//! which is what undo removes; a second undo finds nothing to do.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::backend::rpc_types::{AgentDefineResult, CommandAgentDefineData};

use crate::backend::agent_folders;
use super::domains::{normalise, Domain, DomainState, SessionRef};
use super::team::{Instruction, ProposedAgent, TeamState};

/// The record's format. A reader that finds another one refuses it rather than guessing.
pub const READY_VERSION: u32 = 1;

/// The most an agent's instructions from corrections may be, so a large domain cannot make a huge definition.
pub const MAX_INSTRUCTIONS_BYTES: usize = 6_000;

/// One agent this step made, as the record keeps it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreatedAgent {
    /// The proposal it came from (`a-<hash8>`), so a second click knows this domain is done.
    pub proposed_id: String,
    pub domain_id: String,
    pub domain_name: String,
    pub definition_id: String,
    pub slug: String,
    pub name: String,
    pub provider: String,
    pub workspace: String,
    /// Whether Move in made the folder: undo removes one it made, and leaves a folder that was already there.
    pub workspace_created: bool,
    /// The instance row the host made, when it reports one.
    pub instance_stub_id: Option<String>,
    /// The domain's sessions, recorded as the agent's history link (§9.1). The layer that reads them is the
    /// Dreams layer; this is the record it will read.
    pub sessions: Vec<SessionRef>,
    pub created_ms: i64,
}

/// What the ready step made for one plan, kept in `ready.json` beside the plan.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReadyState {
    pub version: u32,
    pub plan_id: String,
    pub created_ms: i64,
    /// When undo ran, if it has. An undone record keeps what it made, so the panel can say what went.
    pub undone_ms: Option<i64>,
    pub agents: Vec<CreatedAgent>,
    /// Agents that an undo which could not finish did remove: no longer listed, and kept here so that the next
    /// try still takes their folders back.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub removed: Vec<CreatedAgent>,
}

/// Why one approved agent was not made. The others are still made.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateFailure {
    pub proposed_id: String,
    pub name: String,
    pub reason: String,
}

/// One agent whose add to the record was refused before anything was made.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refusal {
    pub proposed_id: String,
    pub name: String,
    pub reason: String,
}

impl From<Refusal> for CreateFailure {
    fn from(refusal: Refusal) -> Self {
        CreateFailure { proposed_id: refusal.proposed_id, name: refusal.name, reason: refusal.reason }
    }
}

/// A workspace decided before anything is made: the folder, and whether this step makes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Workspace {
    pub path: String,
    pub created: bool,
}

/// Everything a proposal gives an agent definition, decided before the host is asked to make the row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Prepared {
    pub name: String,
    pub provider: String,
    pub workspace: Workspace,
    pub description: String,
    pub instructions: Option<String>,
}

/// A fresh record for a plan.
pub fn new_ready(plan_id: &str, now_ms: i64) -> ReadyState {
    ReadyState { version: READY_VERSION, plan_id: plan_id.to_string(), created_ms: now_ms, undone_ms: None, agents: Vec::new(), removed: Vec::new() }
}

/// The approved proposals this record does not hold yet, in the proposal's order.
pub fn pending<'a>(team: &'a TeamState, ready: &ReadyState) -> Vec<&'a ProposedAgent> {
    team.agents.iter().filter(|agent| agent.included && !holds(ready, &agent.id)).collect()
}

/// Whether a proposal is already in the record.
pub fn holds(ready: &ReadyState, proposed_id: &str) -> bool {
    ready.agents.iter().chain(&ready.removed).any(|agent| agent.proposed_id == proposed_id)
}

/// Of the agents a create could not make, those still wanted: not made since, and, when there is a team, still
/// ticked in it. One the person unticked, or whose proposal is gone from a team proposed again, is not wanted.
pub fn still_failed(failures: Vec<CreateFailure>, ready: Option<&ReadyState>, team: Option<&TeamState>) -> Vec<CreateFailure> {
    let wanted = |id: &str| team.is_none_or(|team| team.agents.iter().any(|agent| agent.id == id && agent.included));
    failures
        .into_iter()
        .filter(|failure| !ready.is_some_and(|ready| holds(ready, &failure.proposed_id)) && wanted(&failure.proposed_id))
        .collect()
}

/// Add one made agent to the record.
pub fn record(ready: &mut ReadyState, agent: CreatedAgent) {
    if !holds(ready, &agent.proposed_id) {
        ready.agents.push(agent);
    }
}

/// Take one agent back out of the record: what an agent made but not yet written to the disk leaves behind.
pub fn forget(ready: &mut ReadyState, proposed_id: &str) {
    ready.agents.retain(|agent| agent.proposed_id != proposed_id);
}

/// The record an undo leaves: what it made stays named, and `undone_ms` says it was undone.
pub fn undone(ready: &ReadyState, now_ms: i64) -> ReadyState {
    let mut all = ReadyState { undone_ms: Some(now_ms), ..ready.clone() };
    all.agents.append(&mut all.removed);
    all
}

/// The record an undo that could not finish leaves: only the agents it could not remove are still listed, so a
/// pane opened again does not offer the ones that are gone.
pub fn part_undone(ready: &ReadyState, failed: &std::collections::BTreeSet<String>) -> ReadyState {
    let (agents, gone): (Vec<CreatedAgent>, Vec<CreatedAgent>) =
        ready.agents.iter().cloned().partition(|agent| failed.contains(&agent.proposed_id));
    let mut removed = ready.removed.clone();
    removed.extend(gone);
    ReadyState { agents, removed, ..ready.clone() }
}

/// Refuse two approved agents that would take one name, before either is made: the later one is named.
pub fn duplicate_names(pending: &[&ProposedAgent]) -> Vec<Refusal> {
    let mut seen: Vec<String> = Vec::new();
    let mut refused = Vec::new();
    for agent in pending {
        let key = agent.name.trim().to_lowercase();
        if key.is_empty() {
            continue; // the empty name is refused when that agent is prepared, with its own reason
        }
        if seen.contains(&key) {
            refused.push(Refusal {
                proposed_id: agent.id.clone(),
                name: agent.name.clone(),
                reason: format!("another agent in this team is also called {}", agent.name.trim()),
            });
        } else {
            seen.push(key);
        }
    }
    refused
}

/// Everything the host needs to make the agent, or the reason it cannot be made.
pub fn prepare(proposed: &ProposedAgent, moved_in_root: &Path, agents: &[PathBuf]) -> Result<Prepared, String> {
    // A private domain never gets a cloud route (§11, decision 3): this build has no local harness to give it,
    // so its agent is refused with the reason rather than made on Claude and sent the domain's corrections.
    if proposed.private {
        return Err("this domain is private and this build has no local model to run its agent, so it was not made".to_string());
    }
    let name = checked_name(&proposed.name)?;
    let workspace = workspace_for(proposed, moved_in_root, agents)?;
    Ok(Prepared {
        name,
        provider: provider_for(proposed.model.as_deref()).to_string(),
        description: description_for(proposed),
        instructions: instructions_text(&proposed.instructions),
        workspace,
    })
}

/// The definition the host's own creation path is asked to make (§9.1): the name, the folder, the instructions
/// from repeated corrections, and the harness the proposal suggests. It is never `if_exists: update`, so a name
/// another agent already has is refused rather than quietly turned into that agent.
pub fn definition(prepared: &Prepared) -> CommandAgentDefineData {
    CommandAgentDefineData {
        name: prepared.name.clone(),
        provider: prepared.provider.clone(),
        model: String::new(),
        icon: "✦".to_string(),
        description: prepared.description.clone(),
        working_directory: prepared.workspace.path.clone(),
        shell: String::new(),
        environment: String::new(),
        system_prompt: prepared.instructions.clone(),
        env: None,
        if_exists: Some("error".to_string()),
        create_instance_stub: Some(true),
        agent_type: "host".to_string(),
        container_image: String::new(),
        container_volumes: "[]".to_string(),
        model_vendor_base_url: None,
    }
}

/// The record of one agent the host made.
pub fn created(proposed: &ProposedAgent, prepared: &Prepared, result: AgentDefineResult, now_ms: i64) -> CreatedAgent {
    CreatedAgent {
        proposed_id: proposed.id.clone(),
        domain_id: proposed.domain_id.clone(),
        domain_name: proposed.domain_name.clone(),
        definition_id: result.definition_id,
        slug: result.slug,
        name: prepared.name.clone(),
        provider: prepared.provider.clone(),
        workspace: prepared.workspace.path.clone(),
        workspace_created: prepared.workspace.created,
        instance_stub_id: result.instance_stub_id,
        sessions: proposed.sessions.clone(),
        created_ms: now_ms,
    }
}

/// Gives an agent made from this plan the new sessions of a folder that is wholly its own, so that a memory pass
/// reads what "keep importing" brings in: the agent's domain is the only one with sessions in that folder, and it is
/// neither private nor skipped, and the folder is not inside a private one. A session the map already holds
/// elsewhere is never added. How many were added.
pub fn take_new_sessions(ready: &mut ReadyState, map: &DomainState, found: &[super::inventory::SessionRow]) -> usize {
    if ready.undone_ms.is_some() {
        return 0;
    }
    // Each folder's one domain, `None` when more than one has it; and the domain of each session the map holds.
    let mut owners: HashMap<String, Option<&Domain>> = HashMap::new();
    let mut listed: HashMap<(&str, &str), &str> = HashMap::new();
    for domain in &map.domains {
        for session in &domain.sessions {
            listed.insert((session.tool.as_str(), session.session_id.as_str()), domain.id.as_str());
            let Some(cwd) = session.cwd.as_deref() else { continue };
            let owner = owners.entry(normalise(cwd)).or_insert(Some(domain));
            if owner.is_some_and(|held| held.id != domain.id) {
                *owner = None;
            }
        }
    }
    let private = map.private_folders();
    let mut added = 0;
    for row in found {
        let Some(folder) = row.cwd.as_deref().map(normalise) else { continue };
        let Some(&Some(domain)) = owners.get(&folder) else { continue };
        let held = private.iter().any(|above| Path::new(&folder).starts_with(above));
        let elsewhere = listed.get(&(row.tool.as_str(), row.session_id.as_str())).is_some_and(|id| *id != domain.id);
        if domain.private || domain.skipped || held || elsewhere {
            continue;
        }
        let holds = |s: &SessionRef| s.tool == row.tool && s.session_id == row.session_id;
        // A removed agent's session is not new either: an unfinished Undo lists it apart.
        if ready.agents.iter().chain(&ready.removed).any(|a| a.sessions.iter().any(holds)) {
            continue;
        }
        let Some(agent) = ready.agents.iter_mut().find(|a| a.domain_id == domain.id) else { continue };
        agent.sessions.push(SessionRef {
            tool: row.tool.clone(),
            session_id: row.session_id.clone(),
            path: row.path.clone(),
            cwd: row.cwd.clone(),
            started_ms: row.started_ms,
            ended_ms: row.ended_ms,
            messages: row.messages,
        });
        added += 1;
    }
    added
}

/// The name an agent is made with: trimmed, one line, and short enough for the host's own rule.
fn checked_name(name: &str) -> Result<String, String> {
    let name = name.trim();
    if name.is_empty() {
        return Err("an agent needs a name".to_string());
    }
    if name.chars().count() > 64 {
        return Err("an agent name is at most 64 characters".to_string());
    }
    if name.chars().any(char::is_control) {
        return Err("an agent name is one line of text".to_string());
    }
    Ok(name.to_string())
}

/// The harness an agent runs: the model the proposal suggests, and the default harness when it suggests none.
pub fn provider_for(model: Option<&str>) -> &'static str {
    match model {
        Some("codex") => "codex",
        _ => "claude",
    }
}

/// The folder the agent works in. A folder the person already has is used as it is; the one this step makes is
/// always under `moved-in/`, so a proposal cannot make a folder anywhere on the disk.
/// A made folder is never one of `agents`' folders.
fn workspace_for(proposed: &ProposedAgent, moved_in_root: &Path, agents: &[PathBuf]) -> Result<Workspace, String> {
    let path = PathBuf::from(proposed.workspace.trim());
    if path.as_os_str().is_empty() {
        return Err("the proposal has no workspace".to_string());
    }
    // `starts_with` compares components, so `<moved-in>/../x` would pass it and then create a folder outside;
    // a proposal never holds `..`, and one that does is refused rather than resolved.
    if path.components().any(|part| matches!(part, std::path::Component::ParentDir)) {
        return Err(format!("a workspace cannot go up out of its folder: {}", path.display()));
    }
    if proposed.workspace_exists {
        if !path.is_dir() {
            return Err(format!("the folder is gone: {}", path.display()));
        }
        return Ok(Workspace { path: path.to_string_lossy().into_owned(), created: false });
    }
    let path = agent_folders::current_place(&path, moved_in_root);
    if !path.starts_with(moved_in_root) {
        return Err(format!("a new workspace is only made under {}: {}", moved_in_root.display(), path.display()));
    }
    let path = agent_folders::free_of_agents(path, agents)?;
    // The proposal said the folder was not there, but an earlier move-in may have made it since: only a folder
    // this call makes is one undo may take back, so an existing one is used and never claimed.
    if path.is_dir() {
        return Ok(Workspace { path: path.to_string_lossy().into_owned(), created: false });
    }
    std::fs::create_dir_all(&path).map_err(|e| format!("the folder {} could not be made: {e}", path.display()))?;
    Ok(Workspace { path: path.to_string_lossy().into_owned(), created: true })
}

/// Take back a folder this step made for an agent that was not made after all, when nothing else is in it.
pub fn forget_workspace(prepared: &Prepared) {
    if prepared.workspace.created {
        let _ = std::fs::remove_dir(&prepared.workspace.path);
    }
}

/// What the agent is, in one line for My Agents.
fn description_for(proposed: &ProposedAgent) -> String {
    let sessions = proposed.sessions.len();
    if sessions == 0 {
        format!("Moved in for your {} work.", proposed.domain_name)
    } else {
        format!("Moved in from {sessions} sessions of your {} work.", proposed.domain_name)
    }
}

/// The definition's instructions: the corrections the person repeated, each citing the sessions it came from.
/// Nothing is invented; the list is already only what appeared in two or more sessions.
pub fn instructions_text(instructions: &[Instruction]) -> Option<String> {
    if instructions.is_empty() {
        return None;
    }
    let mut text = String::from("What I learned from your earlier work (each line cites the sessions it came from):\n");
    for instruction in instructions {
        if text.len() >= MAX_INSTRUCTIONS_BYTES {
            break;
        }
        let sessions = instruction.sessions.join(", ");
        let line = format!("\n- {} (sessions: {sessions})", instruction.text.trim());
        if text.len() + line.len() > MAX_INSTRUCTIONS_BYTES {
            break;
        }
        text.push_str(&line);
    }
    Some(text)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::move_in::domains::SessionRef;

    fn session(id: &str) -> SessionRef {
        SessionRef {
            tool: "claude_code".into(),
            session_id: id.into(),
            path: format!("/h/{id}.jsonl"),
            cwd: Some("/w/site".into()),
            started_ms: Some(1),
            ended_ms: Some(2),
            messages: 3,
        }
    }

    fn agent(id: &str, name: &str, workspace: &str, exists: bool, included: bool) -> ProposedAgent {
        ProposedAgent {
            id: id.into(),
            domain_id: format!("d-{id}"),
            domain_name: "Site".into(),
            names: vec![name.into()],
            name: name.into(),
            workspace: workspace.into(),
            workspace_exists: exists,
            tool: Some("claude_code".into()),
            model: Some("claude".into()),
            instructions: Vec::new(),
            sessions: vec![session("s1")],
            private: false,
            included,
        }
    }

    fn team(agents: Vec<ProposedAgent>) -> TeamState {
        TeamState { version: 1, plan_id: "p1".into(), updated_ms: 1, domains_ms: 1, agents }
    }

    #[test]
    fn pending_is_the_approved_agents_the_record_does_not_hold() {
        let team = team(vec![
            agent("a-1", "Webby", "/w/site", true, true),
            agent("a-2", "Finny", "/w/books", true, false),
            agent("a-3", "Ada", "/w/new", false, true),
        ]);
        let mut ready = new_ready("p1", 5);
        let first = pending(&team, &ready);
        assert_eq!(first.iter().map(|a| a.id.as_str()).collect::<Vec<_>>(), vec!["a-1", "a-3"], "an unapproved agent is not made");
        record(&mut ready, created_of("a-1", "Webby"));
        assert_eq!(pending(&team, &ready).iter().map(|a| a.id.as_str()).collect::<Vec<_>>(), vec!["a-3"]);
        assert_eq!((ready.version, ready.plan_id.as_str(), ready.created_ms), (READY_VERSION, "p1", 5));
        assert!(ready.undone_ms.is_none());
    }

    fn created_of(proposed_id: &str, name: &str) -> CreatedAgent {
        CreatedAgent {
            proposed_id: proposed_id.into(),
            domain_id: format!("d-{proposed_id}"),
            domain_name: "Site".into(),
            definition_id: format!("def-{proposed_id}"),
            slug: name.to_lowercase(),
            name: name.into(),
            provider: "claude".into(),
            workspace: "/w/site".into(),
            workspace_created: false,
            instance_stub_id: None,
            sessions: vec![session("s1")],
            created_ms: 5,
        }
    }

    #[test]
    fn a_failure_is_named_only_while_its_agent_is_still_wanted() {
        let failure = |id: &str| CreateFailure { proposed_id: id.into(), name: id.into(), reason: "the name is taken".into() };
        let failures = vec![failure("a-made"), failure("a-unticked"), failure("a-gone"), failure("a-wanted")];
        let mut ready = new_ready("p1", 5);
        record(&mut ready, created_of("a-made", "Webby"));
        // The person skipped or merged away the domain of "a-gone" and had the team proposed again.
        let proposed = team(vec![
            agent("a-made", "Webby", "/w/site", true, true),
            agent("a-unticked", "Finny", "/w/books", true, false),
            agent("a-wanted", "Ada", "/w/new", false, true),
        ]);
        let ids = |left: Vec<CreateFailure>| left.into_iter().map(|f| f.proposed_id).collect::<Vec<_>>();
        assert_eq!(ids(still_failed(failures.clone(), Some(&ready), Some(&proposed))), vec!["a-wanted"]);
        // With no team to ask, only what has been made since is dropped.
        assert_eq!(ids(still_failed(failures, Some(&ready), None)), vec!["a-unticked", "a-gone", "a-wanted"]);
    }

    #[test]
    fn two_approved_agents_with_one_name_refuse_the_later_one() {
        let agents = [agent("a-1", "Webby", "/w/site", true, true), agent("a-2", "webby", "/w/books", true, true)];
        let pending: Vec<&ProposedAgent> = agents.iter().collect();
        let refused = duplicate_names(&pending);
        assert_eq!(refused.len(), 1);
        assert_eq!(refused[0].proposed_id, "a-2");
        assert!(refused[0].reason.contains("also called"));
    }

    #[test]
    fn a_name_is_trimmed_and_an_empty_or_multi_line_one_is_refused() {
        assert_eq!(checked_name("  Webby  ").unwrap(), "Webby");
        assert!(checked_name("   ").is_err());
        assert!(checked_name(&"a".repeat(65)).is_err());
        assert!(checked_name("two\nlines").is_err());
    }

    #[test]
    fn the_provider_follows_the_suggested_model_and_defaults_to_claude() {
        assert_eq!(provider_for(Some("claude")), "claude");
        assert_eq!(provider_for(Some("codex")), "codex");
        assert_eq!(provider_for(None), "claude");
        assert_eq!(provider_for(Some("local")), "claude");
    }

    #[test]
    fn a_private_domain_is_refused_rather_than_sent_to_a_cloud_harness() {
        let dir = tempfile::tempdir().unwrap();
        let mut private = agent("a-1", "Webby", &dir.path().join("moved-in/site").to_string_lossy(), false, true);
        private.private = true;
        let err = prepare(&private, &dir.path().join("moved-in"), &[]).unwrap_err();
        assert!(err.contains("private"), "{err}");
        assert!(!dir.path().join("moved-in").exists(), "nothing is made for a refused proposal");
    }

    #[test]
    fn an_existing_folder_is_used_and_a_new_one_is_made_under_moved_in() {
        let dir = tempfile::tempdir().unwrap();
        let moved_in = dir.path().join("agents").join("moved-in");
        std::fs::create_dir_all(dir.path().join("agents").join("site")).unwrap();
        let existing = agent("a-1", "Webby", &dir.path().join("agents/site").to_string_lossy(), true, true);
        let made = workspace_for(&existing, &moved_in, &[]).unwrap();
        assert!(!made.created);
        assert!(std::path::Path::new(&made.path).is_dir());

        let fresh = agent("a-2", "Ada", &moved_in.join("site").to_string_lossy(), false, true);
        let made = workspace_for(&fresh, &moved_in, &[]).unwrap();
        assert!(made.created);
        assert!(std::path::Path::new(&made.path).is_dir());

        // A folder an earlier move-in already made is used, not claimed by this one: undo must not take it back.
        let again = agent("a-3", "Ada", &moved_in.join("site").to_string_lossy(), false, true);
        let made = workspace_for(&again, &moved_in, &[]).unwrap();
        assert!(!made.created, "an existing folder is not this call's to remove");
    }

    #[test]
    fn a_new_workspace_outside_moved_in_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let moved_in = dir.path().join("agents").join("moved-in");
        let outside = agent("a-1", "Webby", &dir.path().join("elsewhere").to_string_lossy(), false, true);
        let err = workspace_for(&outside, &moved_in, &[]).unwrap_err();
        assert!(err.contains("only made under"), "{err}");
        assert!(!dir.path().join("elsewhere").exists(), "nothing is made for a refused proposal");
    }

    #[test]
    fn a_workspace_that_climbs_out_with_dot_dot_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let moved_in = dir.path().join("agents").join("moved-in");
        let climbed = moved_in.join("..").join("..").join("elsewhere");
        let outside = agent("a-1", "Webby", &climbed.to_string_lossy(), false, true);
        let err = workspace_for(&outside, &moved_in, &[]).unwrap_err();
        assert!(err.contains("cannot go up"), "{err}");
        assert!(!dir.path().join("elsewhere").exists(), "nothing is made for a refused proposal");
    }

    #[test]
    fn a_folder_that_is_gone_is_named_rather_than_made_again() {
        let dir = tempfile::tempdir().unwrap();
        let gone = agent("a-1", "Webby", &dir.path().join("gone").to_string_lossy(), true, true);
        let err = workspace_for(&gone, &dir.path().join("moved-in"), &[]).unwrap_err();
        assert!(err.contains("the folder is gone"), "{err}");
    }

    #[test]
    fn instructions_cite_their_sessions_and_nothing_is_made_of_no_corrections() {
        assert_eq!(instructions_text(&[]), None);
        let instructions = vec![Instruction { text: "always use pnpm".into(), sessions: vec!["s1".into(), "s2".into()] }];
        let text = instructions_text(&instructions).unwrap();
        assert!(text.contains("always use pnpm (sessions: s1, s2)"), "{text}");
    }

    #[test]
    fn a_large_instruction_list_is_cut_at_a_line() {
        let instructions: Vec<Instruction> = (0..500)
            .map(|n| Instruction { text: format!("instruction number {n} with some words in it"), sessions: vec![format!("s{n}")] })
            .collect();
        let text = instructions_text(&instructions).unwrap();
        assert!(text.len() <= MAX_INSTRUCTIONS_BYTES + 200, "{}", text.len());
        assert!(text.ends_with(')'), "a line is never cut in half");
    }

    #[test]
    fn the_description_names_the_domain_and_how_much_work_it_came_from() {
        let one = agent("a-1", "Webby", "/w/site", true, true);
        assert_eq!(description_for(&one), "Moved in from 1 sessions of your Site work.");
    }

    #[test]
    fn undo_keeps_what_was_made_and_marks_the_record() {
        let mut ready = new_ready("p1", 5);
        record(&mut ready, created_of("a-1", "Webby"));
        let after = undone(&ready, 9);
        assert_eq!(after.undone_ms, Some(9));
        assert_eq!(after.agents, ready.agents, "the panel can still say what went");
    }

    #[test]
    fn an_undo_that_could_not_finish_lists_only_the_agents_still_there() {
        let mut ready = new_ready("p1", 5);
        record(&mut ready, created_of("a-1", "Webby"));
        record(&mut ready, created_of("a-2", "Finny"));
        let left = part_undone(&ready, &std::collections::BTreeSet::from(["a-2".to_string()]));
        assert_eq!(left.agents.iter().map(|a| a.name.as_str()).collect::<Vec<_>>(), ["Finny"]);
        assert_eq!(left.removed.iter().map(|a| a.name.as_str()).collect::<Vec<_>>(), ["Webby"]);
        assert_eq!(left.undone_ms, None);
        assert!(holds(&left, "a-1"), "a removed agent is not made again while the undo is unfinished");
        // The try that finishes names them all.
        let after = undone(&part_undone(&left, &std::collections::BTreeSet::new()), 9);
        assert_eq!(after.agents.len(), 2);
        assert!(after.removed.is_empty());
    }

    #[test]
    fn a_session_a_removed_agent_holds_is_not_given_to_another() {
        use crate::backend::move_in::domains::Confidence;
        use crate::backend::move_in::inventory::{RowState, SessionRow};

        let mut ready = new_ready("p1", 5);
        record(&mut ready, created_of("a-1", "Webby"));
        record(&mut ready, CreatedAgent { sessions: Vec::new(), ..created_of("a-2", "Finny") });
        let mut left = part_undone(&ready, &std::collections::BTreeSet::from(["a-2".to_string()]));
        // The person has since moved Webby's session into Finny's domain.
        let domain = Domain {
            id: "d-a-2".into(),
            name: "Site".into(),
            key: "/w/site".into(),
            folders: vec!["/w/site".into()],
            sessions: vec![session("s1")],
            first_ms: None,
            last_ms: None,
            confidence: Confidence::Clear,
            private: false,
            skipped: false,
        };
        let map = DomainState { version: 1, plan_id: "p1".into(), updated_ms: 1, domains: vec![domain], privacy: Default::default() };
        let found = [SessionRow {
            tool: "claude_code".into(),
            session_id: "s1".into(),
            path: "/h/s1.jsonl".into(),
            cwd: Some("/w/site".into()),
            started_ms: Some(1),
            ended_ms: Some(2),
            messages: 3,
            bytes: 1,
            state: RowState::Parsed,
            content_hash: None,
            reason: None,
        }];
        assert_eq!(take_new_sessions(&mut left, &map, &found), 0);
        assert!(left.agents[0].sessions.is_empty());
    }
}
