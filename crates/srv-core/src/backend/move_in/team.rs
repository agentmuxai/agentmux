// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The team proposal (§9): one agent per included domain, with the evidence behind it.
//!
//! The proposal is local and deterministic: names from a fixed list (a suggestion the person replaces), the
//! workspace from the domain's folder or a new one under the workspace root, the model from the tool the domain
//! used most, and instructions only from corrections that recur across sessions. A private domain never gets a
//! cloud model suggestion. Nothing is created here: the panel approves agents one at a time.

use std::collections::{BTreeMap, HashSet};
use std::path::Path;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::backend::agent_folders;

use super::domains::{Domain, DomainState, SessionRef};
use super::parsers;
use super::secrets;
use super::session::Role;
use super::stores::Tool;

/// Nicknames a proposal can suggest. Short, human, and never a product or area name; the person can type one.
pub const NAMES: &[&str] = &[
    "Ada", "Bo", "Cory", "Dara", "Ellis", "Fen", "Gio", "Hana", "Ivo", "Jules", "Kai", "Lena", "Mira", "Nico", "Ola",
    "Pia", "Quin", "Remy", "Sami", "Tess", "Uma", "Vera", "Wren", "Yara", "Zoe",
];

/// How many names a proposal offers per domain.
pub const MAX_NAMES: usize = 3;

/// The folder created for a domain with no folder of its own, under the workspace root.
pub const MOVED_IN: &str = "moved-in";

/// A correction has to appear in at least this many sessions to be an instruction, not a one-off.
pub const MIN_CORRECTION_SESSIONS: usize = 2;

/// The stored team proposal's shape.
pub const TEAM_VERSION: u32 = 1;

/// The proposed team, as the plan keeps it (§9): reviewed and edited before anything is created.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TeamState {
    pub version: u32,
    pub plan_id: String,
    pub updated_ms: i64,
    /// The domain map's stamp this proposal was built from: when the map changes, the proposal is rebuilt.
    pub domains_ms: i64,
    pub agents: Vec<ProposedAgent>,
}

/// An edit the person makes to the proposal: the chosen name or whether the agent is approved.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "lowercase")]
pub enum Edit {
    Name { id: String, name: String },
    Include { id: String, value: bool },
}

/// One repeated correction, with the sessions it came from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Instruction {
    pub text: String,
    pub sessions: Vec<String>,
}

/// One agent the wizard proposes for a domain.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProposedAgent {
    /// Stable for the plan and the domain: `a-<hash8>`.
    pub id: String,
    pub domain_id: String,
    pub domain_name: String,
    /// Two or three suggestions; the person may type their own.
    pub names: Vec<String>,
    /// The name currently chosen: the first suggestion until the person types another.
    pub name: String,
    /// The domain's folder, or a new folder under the workspace root.
    pub workspace: String,
    /// Whether the workspace is a folder that exists (the domain's) or one to create.
    pub workspace_exists: bool,
    /// The tool most of the domain's sessions used, when there is one.
    pub tool: Option<String>,
    /// The model suggested for that tool, or `None` for local / no suggestion.
    pub model: Option<String>,
    /// Corrections seen in two or more sessions, each naming them.
    pub instructions: Vec<Instruction>,
    pub sessions: Vec<SessionRef>,
    pub private: bool,
    /// The general agent is proposed unchecked (§8.1, decision 7): it is the leftovers, not a domain.
    pub included: bool,
}

/// Propose an agent for every domain that is not skipped. `lines` holds the instruction lines collected from
/// the sessions already read, by session id (see [`instruction_lines_for`]); a session not there simply
/// contributes no correction. A domain folder that is not a usable directory on this host is not proposed as
/// the workspace (see [`propose_with`]).
pub fn propose(
    state: &DomainState,
    workspace_root: &str,
    taken: &[String],
    lines: &BTreeMap<String, Vec<String>>,
) -> Vec<ProposedAgent> {
    propose_with(state, workspace_root, taken, lines, &is_existing_dir)
}

/// [`propose`] with the folder-existence check supplied. Production passes the filesystem check (the
/// proposal is made on the host that will run the agent, so a folder from another machine or since deleted
/// is honestly `workspaceExists: false` with the fallback workspace); tests pass a predicate, so existing
/// and missing folders need no real directories.
pub fn propose_with<F>(
    state: &DomainState,
    workspace_root: &str,
    taken: &[String],
    lines: &BTreeMap<String, Vec<String>>,
    exists: &F,
) -> Vec<ProposedAgent>
where
    F: Fn(&str) -> bool,
{
    let mut used_names: Vec<String> = taken.iter().map(|n| n.to_lowercase()).collect();
    let mut used_folders: Vec<String> = Vec::new();
    state
        .domains
        .iter()
        .filter(|domain| !domain.skipped)
        .map(|domain| proposed(domain, workspace_root, (&mut used_names, &mut used_folders), lines, exists))
        .collect()
}

/// Propose the team and keep it as the plan's proposal. `lines` holds the instruction lines collected from
/// the sessions already read (see [`instruction_lines_for`]); a session not there simply contributes no
/// correction.
pub fn build(
    state: &DomainState,
    workspace_root: &str,
    taken: &[String],
    lines: &BTreeMap<String, Vec<String>>,
    now_ms: i64,
) -> TeamState {
    TeamState {
        version: TEAM_VERSION,
        plan_id: state.plan_id.clone(),
        updated_ms: now_ms,
        domains_ms: state.updated_ms,
        agents: propose(state, workspace_root, taken, lines),
    }
}

/// Carry the person's choices onto a fresh proposal: a name and an approval follow the domain they were made
/// for, and a domain that is gone takes its agent with it. Called when the domain map changed since the
/// proposal was built.
pub fn carry_choices(fresh: &mut TeamState, previous: &TeamState) {
    for agent in &mut fresh.agents {
        let Some(old) = previous.agents.iter().find(|old| old.domain_id == agent.domain_id) else { continue };
        agent.name = old.name.clone();
        agent.included = old.included;
        if !agent.names.iter().any(|suggested| suggested.eq_ignore_ascii_case(&agent.name)) {
            agent.names.insert(0, agent.name.clone());
        }
    }
}

/// Apply an edit to the proposal, or say why it cannot be applied.
pub fn apply(state: &mut TeamState, edit: &Edit) -> Result<(), String> {
    match edit {
        Edit::Name { id, name } => {
            let name = name.trim();
            if name.is_empty() {
                return Err("an agent needs a name".to_string());
            }
            if name.chars().count() > 64 {
                return Err("an agent name is at most 64 characters".to_string());
            }
            let agent = state
                .agents
                .iter_mut()
                .find(|agent| agent.id == *id)
                .ok_or_else(|| format!("no proposed agent {id}"))?;
            agent.name = name.to_string();
            // A name the person typed becomes the first suggestion, so the row shows the choice.
            if !agent.names.iter().any(|suggested| suggested.eq_ignore_ascii_case(name)) {
                agent.names.insert(0, name.to_string());
            }
        }
        Edit::Include { id, value } => {
            let agent = state
                .agents
                .iter_mut()
                .find(|agent| agent.id == *id)
                .ok_or_else(|| format!("no proposed agent {id}"))?;
            agent.included = *value;
        }
    }
    Ok(())
}

/// The instruction lines of the sessions a proposal needs, by session id (§9: corrections come from the
/// domain's own sessions). Only the candidate lines are kept — each session's messages are dropped as soon
/// as its lines are extracted, so the memory held is bounded by the instructions, not the transcripts
/// (#50135). Each source is read once; a source that cannot be read simply contributes no correction, since
/// the dry run already reported it.
pub fn instruction_lines_for(domains: &DomainState) -> BTreeMap<String, Vec<String>> {
    use std::collections::{HashMap, HashSet};

    let mut wanted: HashMap<(String, String), HashSet<String>> = HashMap::new();
    for domain in &domains.domains {
        for session in &domain.sessions {
            wanted
                .entry((session.tool.clone(), session.path.clone()))
                .or_default()
                .insert(session.session_id.clone());
        }
    }
    let mut lines = BTreeMap::new();
    for ((tool_id, path), mut ids) in wanted {
        let Some(tool) = Tool::of_id(&tool_id) else { continue };
        let _ = parsers::parse_into(tool, Path::new(&path), &mut |session| {
            if ids.remove(&session.session_id) {
                // The proposal is built from the sources again, so the import's secret scan runs here too:
                // a credential repeated in a correction is never kept in the proposal or shown in the pane.
                let collected: Vec<String> = session
                    .messages
                    .iter()
                    .filter(|message| message.role == Role::User)
                    .flat_map(|message| instruction_lines(&secrets::scrub(&message.text).0))
                    .collect();
                lines.insert(session.session_id.clone(), collected);
            }
        });
    }
    lines
}

fn proposed(
    domain: &Domain,
    workspace_root: &str,
    (used_names, used_folders): (&mut Vec<String>, &mut Vec<String>),
    lines: &BTreeMap<String, Vec<String>>,
    exists: &dyn Fn(&str) -> bool,
) -> ProposedAgent {
    let taken = std::mem::take(used_names);
    let names = suggestions(domain, &taken);
    *used_names = taken;
    used_names.extend(names.iter().map(|n| n.to_lowercase()));
    let name = names.first().cloned().unwrap_or_default();
    let general = domain.id == "general" || domain.key == "general";
    let folder = exists(&domain.key);
    let (tool, model) = dominant_tool(domain);
    let pairs: Vec<(String, &[String])> = domain
        .sessions
        .iter()
        .filter_map(|s| lines.get(&s.session_id).map(|m| (s.session_id.clone(), m.as_slice())))
        .collect();
    ProposedAgent {
        id: format!("a-{}", short_hash(&domain.id)),
        domain_id: domain.id.clone(),
        domain_name: domain.name.clone(),
        names,
        name,
        workspace: if folder {
            domain.key.clone()
        } else {
            format!("{}/{MOVED_IN}/{}", workspace_root.trim_end_matches('/'), own_folder(domain, used_folders))
        },
        workspace_exists: folder,
        tool,
        model: if domain.private { None } else { model },
        instructions: corrections(&pairs),
        sessions: domain.sessions.clone(),
        private: domain.private,
        included: !general,
    }
}

/// A folder name under `moved-in/` for a domain whose own folder isn't here. Two projects' folders can end in the same
/// name; each proposal gets a folder of its own.
fn own_folder(domain: &Domain, used: &mut Vec<String>) -> String {
    let mut name = slug(&domain.name);
    if used.iter().any(|u| u.eq_ignore_ascii_case(&name)) {
        name = format!("{name}-{}", short_hash(&domain.id));
    }
    used.push(name.clone());
    name
}

/// A proposal kept from an earlier version names new folders under that version's data: name where they are made now.
pub fn place_new_folders(team: &mut TeamState, moved_in: &Path) {
    for agent in team.agents.iter_mut().filter(|a| !a.workspace_exists) {
        let place = agent_folders::current_place(Path::new(&agent.workspace), moved_in);
        agent.workspace = place.to_string_lossy().into_owned();
    }
}

/// How far the numbered fallback searches before guaranteeing uniqueness with a hash suffix instead (#50129).
const MAX_NUMBERED: u32 = 999;

/// Two or three names not already taken by an agent, picked by the domain so the proposal is stable. Every name
/// offered is checked against `taken` (which `propose` extends with each earlier domain's names, so domains
/// sharing a key cannot be handed the same fallback) and against the names already in this list.
fn suggestions(domain: &Domain, taken: &[String]) -> Vec<String> {
    let taken: HashSet<String> = taken.iter().map(|t| t.to_lowercase()).collect();
    let free = |name: &str, out: &[String]| {
        !taken.contains(&name.to_lowercase()) && !out.iter().any(|n| n.eq_ignore_ascii_case(name))
    };
    let start = seed(&domain.key) as usize % NAMES.len();
    let mut out = Vec::new();
    for step in 0..NAMES.len() {
        if out.len() == MAX_NAMES {
            break;
        }
        let name = NAMES[(start + step) % NAMES.len()].to_string();
        if free(&name, &out) {
            out.push(name);
        }
    }
    // Every base name taken (a large fleet): search numbered variants of each base name, in the same rotated
    // order, until three unused ones are found — never emitting a name already taken (#50129).
    if out.is_empty() {
        'search: for step in 0..NAMES.len() {
            for number in 2..=MAX_NUMBERED {
                if out.len() == MAX_NAMES {
                    break 'search;
                }
                let name = format!("{}{number}", NAMES[(start + step) % NAMES.len()]);
                if free(&name, &out) {
                    out.push(name);
                }
            }
        }
    }
    // The bounded search found nothing (every variant taken too): a hash-suffixed name, still checked, so the
    // proposal never repeats a name. The counter only ever rises past taken collisions, which a hash makes
    // vanishingly unlikely to repeat.
    if out.is_empty() {
        let base = NAMES[start];
        let mut number = 2;
        while out.len() < MAX_NAMES {
            let name = format!("{base}{number}-{}", short_hash(&domain.id));
            if free(&name, &out) {
                out.push(name);
            }
            number += 1;
        }
    }
    out
}

/// The tool most of the domain's sessions used, and the model that tool suggests.
fn dominant_tool(domain: &Domain) -> (Option<String>, Option<String>) {
    let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
    for session in &domain.sessions {
        *counts.entry(session.tool.as_str()).or_default() += 1;
    }
    let Some((tool, _)) = counts.into_iter().max_by(|a, b| a.1.cmp(&b.1).then_with(|| b.0.cmp(a.0))) else {
        return (None, None);
    };
    let model = match tool {
        "claude_code" => Some("claude".to_string()),
        "codex" => Some("codex".to_string()),
        _ => None,
    };
    (Some(tool.to_string()), model)
}

/// Corrections the person repeated: the same instruction in two or more sessions of the domain. `pairs` are
/// per-session instruction lines as collected by [`instruction_lines_for`] — user messages only, secrets
/// already scrubbed, so no role check or extraction happens here.
pub fn corrections(pairs: &[(String, &[String])]) -> Vec<Instruction> {
    let mut seen: BTreeMap<String, (String, Vec<String>)> = BTreeMap::new();
    for (session_id, lines) in pairs {
        for line in *lines {
            let entry = seen.entry(normalise(line)).or_insert_with(|| (line.clone(), Vec::new()));
            if !entry.1.iter().any(|id| id == session_id) {
                entry.1.push(session_id.clone());
            }
        }
    }
    seen.into_iter()
        .filter(|(_, (_, sessions))| sessions.len() >= MIN_CORRECTION_SESSIONS)
        .map(|(_, (text, sessions))| Instruction { text, sessions })
        .collect()
}

/// The lines of a person's message that read as an instruction rather than a question or a report.
fn instruction_lines(text: &str) -> Vec<String> {
    const MARKERS: &[&str] = &[
        "always ",
        "never ",
        "don't ",
        "do not ",
        "make sure ",
        "remember ",
        "use ",
        "prefer ",
        "run ",
        "keep ",
        "avoid ",
        "please use ",
    ];
    text.lines()
        .map(|line| line.trim().trim_start_matches(['-', '*', '•']).trim())
        .filter(|line| {
            let lower = line.to_lowercase();
            let words = line.split_whitespace().count();
            (3..=40).contains(&words) && MARKERS.iter().any(|marker| lower.starts_with(marker) || lower.contains(&format!(". {marker}")))
        })
        .map(|line| line.trim_end_matches(['.', '!', ';']).to_string())
        .collect()
}

/// The key two spellings of the same instruction share.
fn normalise(line: &str) -> String {
    line.to_lowercase().split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Whether `key` names a folder this host can use as the workspace: it must look like a path and actually
/// be a directory here. A historical working directory from another machine, or one since deleted, fails
/// the second half even though its spelling is fine — its agent then falls back to a fresh folder under
/// the workspace root, with the domain's own key kept as evidence in the domain record.
fn is_existing_dir(key: &str) -> bool {
    (key.starts_with('/') || key.as_bytes().get(1) == Some(&b':')) && std::fs::metadata(key).is_ok_and(|m| m.is_dir())
}

fn slug(name: &str) -> String {
    let mut out = String::new();
    for c in name.chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c.to_ascii_lowercase());
        } else if !out.ends_with('-') && !out.is_empty() {
            out.push('-');
        }
    }
    let out = out.trim_matches('-').to_string();
    if out.is_empty() {
        "work".to_string()
    } else {
        out
    }
}

fn seed(text: &str) -> u64 {
    let mut hasher = Sha256::new();
    hasher.update(text.as_bytes());
    let digest = hasher.finalize();
    u64::from_be_bytes([digest[0], digest[1], digest[2], digest[3], digest[4], digest[5], digest[6], digest[7]])
}

fn short_hash(text: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(text.as_bytes());
    format!("{:x}", hasher.finalize()).chars().take(8).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::move_in::domains::{Confidence, Domain, DomainState, SessionRef};

    fn session(tool: &str, id: &str, cwd: Option<&str>) -> SessionRef {
        SessionRef {
            tool: tool.into(),
            session_id: id.into(),
            path: format!("/h/{id}.jsonl"),
            cwd: cwd.map(str::to_string),
            started_ms: Some(1),
            ended_ms: Some(2),
            messages: 3,
        }
    }

    fn domain(id: &str, key: &str, name: &str, sessions: Vec<SessionRef>) -> Domain {
        Domain {
            id: id.into(),
            name: name.into(),
            key: key.into(),
            folders: vec![],
            sessions,
            first_ms: Some(1),
            last_ms: Some(2),
            confidence: Confidence::Clear,
            private: false,
            skipped: false,
        }
    }

    fn state(domains: Vec<Domain>) -> DomainState {
        DomainState { version: 1, plan_id: "p1".into(), updated_ms: 1, domains, privacy: Default::default() }
    }

    #[test]
    fn one_agent_per_included_domain_and_the_general_one_unchecked() {
        let state = state(vec![
            domain("d-1", "/w/site", "Site", vec![session("claude_code", "s1", Some("/w/site"))]),
            domain("general", "general", "General", vec![session("codex", "s2", None)]),
            Domain { skipped: true, ..domain("d-2", "/w/api", "Api", vec![session("codex", "s3", Some("/w/api"))]) },
        ]);
        let proposal = propose_with(&state, "/home/u", &[], &BTreeMap::new(), &|key: &str| key == "/w/site");
        assert_eq!(proposal.len(), 2, "the skipped domain is not proposed");
        let site = proposal.iter().find(|a| a.domain_id == "d-1").unwrap();
        assert!(site.included && site.workspace_exists);
        assert_eq!(site.workspace, "/w/site");
        assert_eq!(site.model.as_deref(), Some("claude"));
        let general = proposal.iter().find(|a| a.domain_id == "general").unwrap();
        assert!(!general.included, "the general agent starts unchecked");
        assert_eq!(general.workspace, "/home/u/moved-in/general");
        assert!(!general.workspace_exists);
    }

    #[test]
    fn a_missing_domain_folder_falls_back_to_a_fresh_workspace() {
        // The folder's spelling is a path, but no such directory is usable on this host (deleted, or from
        // another machine): the proposal must not claim it exists, and falls back under the root instead.
        let state = state(vec![domain("d-1", "/gone/old-site", "Old Site", vec![session("claude_code", "s1", Some("/gone/old-site"))])]);
        let missing = propose_with(&state, "/home/u", &[], &BTreeMap::new(), &|_| false);
        assert!(!missing[0].workspace_exists);
        assert_eq!(missing[0].workspace, "/home/u/moved-in/old-site");
        let present = propose_with(&state, "/home/u", &[], &BTreeMap::new(), &|_| true);
        assert!(present[0].workspace_exists);
        assert_eq!(present[0].workspace, "/gone/old-site");
        // The real check agrees with the disk.
        let dir = tempfile::tempdir().unwrap();
        assert!(is_existing_dir(&dir.path().to_string_lossy()));
        assert!(!is_existing_dir(&dir.path().join("nope").to_string_lossy()));
        assert!(!is_existing_dir("general"), "a non-path key is never a workspace folder");
    }

    #[test]
    fn two_missing_folders_that_end_alike_get_workspaces_of_their_own() {
        let frontend = |id: &str, key: &str, session_id: &str| domain(id, key, "frontend", vec![session("claude_code", session_id, Some(key))]);
        let state = state(vec![frontend("d-1", "/old/client-a/frontend", "s1"), frontend("d-2", "/old/client-b/frontend", "s2")]);
        let proposal = propose_with(&state, "/home/u", &[], &BTreeMap::new(), &|_| false);
        assert_eq!(proposal[0].workspace, "/home/u/moved-in/frontend");
        assert_ne!(proposal[1].workspace, proposal[0].workspace);
        assert!(proposal[1].workspace.starts_with("/home/u/moved-in/frontend-"), "{}", proposal[1].workspace);
    }

    #[test]
    fn a_private_domain_gets_no_cloud_model() {
        let mut private = domain("d-1", "/w/site", "Site", vec![session("claude_code", "s1", Some("/w/site"))]);
        private.private = true;
        let proposal = propose(&state(vec![private]), "/home/u", &[], &BTreeMap::new());
        assert_eq!(proposal[0].model, None, "a private domain stays local");
    }

    #[test]
    fn names_are_three_distinct_suggestions_that_avoid_taken_agents() {
        let state = state(vec![domain("d-1", "/w/site", "Site", vec![session("claude_code", "s1", Some("/w/site"))])]);
        let taken = vec![NAMES[0].to_string(), NAMES[1].to_string()];
        let names = propose(&state, "/home/u", &taken, &BTreeMap::new())[0].names.clone();
        assert_eq!(names.len(), MAX_NAMES);
        assert!(names.iter().all(|n| !taken.contains(n)), "{names:?}");
        assert_eq!(propose(&state, "/home/u", &taken, &BTreeMap::new())[0].names, names, "the same plan gives the same names");
    }

    // #50129: with every base name (and the first numbered variants) taken, the fallback keeps searching
    // numbered variants — checking the caller's list and the names reserved by earlier domains sharing the
    // "added" key — and still never repeats a name.
    #[test]
    fn fallback_names_never_repeat_taken_or_reserved_names() {
        let added = |id: &str| domain(id, "added", "Added", vec![session("claude_code", "s1", Some("/w/site"))]);
        let assert_all_unique_and_free = |proposal: &[ProposedAgent], taken: &[String]| {
            let mut seen = HashSet::new();
            for agent in proposal {
                assert_eq!(agent.names.len(), MAX_NAMES);
                for name in &agent.names {
                    assert!(seen.insert(name.to_lowercase()), "duplicate suggestion {name}");
                    assert!(
                        !taken.iter().any(|t| t.eq_ignore_ascii_case(name)),
                        "suggested taken name {name}"
                    );
                }
            }
        };
        let start = NAMES[seed("added") as usize % NAMES.len()];
        let mut taken: Vec<String> = NAMES.iter().map(|n| n.to_string()).collect();
        taken.push(format!("{start}2"));
        taken.push(format!("{start}3"));
        let proposal = propose(&state(vec![added("d-1"), added("d-2")]), "/home/u", &taken, &BTreeMap::new());
        assert_all_unique_and_free(&proposal, &taken);

        // Every numbered variant taken as well: the hash fallback still yields unique, untaken names.
        let mut taken_all = taken.clone();
        for base in NAMES {
            for number in 2..=MAX_NUMBERED {
                taken_all.push(format!("{base}{number}"));
            }
        }
        let proposal = propose(&state(vec![added("d-1"), added("d-2")]), "/home/u", &taken_all, &BTreeMap::new());
        assert_all_unique_and_free(&proposal, &taken_all);
    }

    #[test]
    fn a_correction_in_two_sessions_becomes_an_instruction_and_a_one_off_does_not() {
        // The collector's output: instruction lines only ("and the fix is in auth.rs" never reaches here).
        let mut lines = BTreeMap::new();
        lines.insert("s1".to_string(), vec!["always use pnpm for installs".to_string()]);
        lines.insert(
            "s2".to_string(),
            vec!["always use pnpm for installs".to_string(), "remember to run the tests before commit".to_string()],
        );
        let state = state(vec![domain(
            "d-1",
            "/w/site",
            "Site",
            vec![session("claude_code", "s1", Some("/w/site")), session("claude_code", "s2", Some("/w/site"))],
        )]);
        let proposal = propose(&state, "/home/u", &[], &lines);
        let instructions = &proposal[0].instructions;
        assert_eq!(instructions.len(), 1, "{instructions:?}");
        assert_eq!(instructions[0].text, "always use pnpm for installs");
        assert_eq!(instructions[0].sessions, vec!["s1".to_string(), "s2".to_string()]);
    }

    #[test]
    fn the_workspace_for_a_named_group_is_a_slug_under_the_root() {
        let state = state(vec![domain("d-9", "added", "My Notes", vec![])]);
        let proposal = propose(&state, "/home/u/", &[], &BTreeMap::new());
        assert_eq!(proposal[0].workspace, "/home/u/moved-in/my-notes");
        assert!(!proposal[0].workspace_exists);
    }

    #[test]
    fn the_team_carries_the_plan_and_the_chosen_name_and_approval() {
        let domains = state(vec![domain(
            "d-1",
            "/w/site",
            "Site",
            vec![session("claude_code", "s1", Some("/w/site"))],
        )]);
        let mut team = build(&domains, "/home/u", &[], &BTreeMap::new(), 5);
        assert_eq!((team.version, team.plan_id.as_str(), team.updated_ms), (TEAM_VERSION, "p1", 5));
        let id = team.agents[0].id.clone();
        apply(&mut team, &Edit::Name { id: id.clone(), name: "Webby".into() }).unwrap();
        assert_eq!(team.agents[0].name, "Webby");
        assert_eq!(team.agents[0].names.first().map(String::as_str), Some("Webby"));
        apply(&mut team, &Edit::Include { id: id.clone(), value: false }).unwrap();
        assert!(!team.agents[0].included);
    }

    #[test]
    fn an_edit_naming_no_proposed_agent_or_no_name_is_refused() {
        let domains = state(vec![domain("d-1", "/w/site", "Site", vec![session("claude_code", "s1", Some("/w/site"))])]);
        let mut team = build(&domains, "/home/u", &[], &BTreeMap::new(), 5);
        assert!(apply(&mut team, &Edit::Name { id: "a-nope".into(), name: "Webby".into() }).is_err());
        let id = team.agents[0].id.clone();
        assert!(apply(&mut team, &Edit::Name { id: id.clone(), name: "   ".into() }).is_err());
        assert!(apply(&mut team, &Edit::Include { id: "a-nope".into(), value: true }).is_err());
    }

    #[test]
    fn a_changed_map_rebuilds_and_keeps_the_choices_of_the_domains_that_survive() {
        let before = state(vec![
            domain("d-1", "/w/site", "Site", vec![session("claude_code", "s1", Some("/w/site"))]),
            domain("d-2", "/w/api", "Api", vec![session("codex", "s2", Some("/w/api"))]),
        ]);
        let mut team = build(&before, "/home/u", &[], &BTreeMap::new(), 1);
        assert_eq!(team.domains_ms, before.updated_ms, "the proposal remembers the map it came from");
        let site = team.agents.iter().find(|agent| agent.domain_id == "d-1").unwrap().id.clone();
        apply(&mut team, &Edit::Name { id: site.clone(), name: "Webby".into() }).unwrap();
        apply(&mut team, &Edit::Include { id: site, value: false }).unwrap();
        // The person merges d-2 away and adds a new domain.
        let after = state(vec![
            domain("d-1", "/w/site", "Site", vec![session("claude_code", "s1", Some("/w/site"))]),
            domain("d-3", "/w/new", "New", vec![]),
        ]);
        let mut rebuilt = build(&after, "/home/u", &[], &BTreeMap::new(), 2);
        carry_choices(&mut rebuilt, &team);
        let site = rebuilt.agents.iter().find(|agent| agent.domain_id == "d-1").unwrap();
        assert_eq!(site.name, "Webby");
        assert!(!site.included, "the person's unapproval survives the rebuild");
        assert!(rebuilt.agents.iter().all(|agent| agent.domain_id != "d-2"), "a removed domain's agent is gone");
        assert!(rebuilt.agents.iter().any(|agent| agent.domain_id == "d-3"), "a new domain gets an agent");
    }

    #[test]
    fn a_credential_in_a_repeated_instruction_never_reaches_the_proposal() {
        let dir = tempfile::tempdir().unwrap();
        // Built in pieces, like the seed in secrets.rs: a scanner reading this source should not see a key.
        let token = ["sk-", "abcdefghijklmnopqrstuvwxyz012345"].concat();
        let mut refs = Vec::new();
        for id in ["s1", "s2"] {
            let path = dir.path().join(format!("{id}.jsonl"));
            std::fs::write(
                &path,
                format!(
                    r#"{{"type":"user","sessionId":"{id}","message":{{"role":"user","content":"always use {token} for auth"}}}}"#
                ),
            )
            .unwrap();
            refs.push(SessionRef {
                tool: "claude_code".into(),
                session_id: id.into(),
                path: path.to_string_lossy().into_owned(),
                cwd: Some("/w/site".into()),
                started_ms: Some(1),
                ended_ms: Some(2),
                messages: 1,
            });
        }
        let domains = state(vec![domain("d-1", "/w/site", "Site", refs)]);
        let lines = instruction_lines_for(&domains);
        assert!(
            lines.values().all(|collected| collected.iter().all(|line| !line.contains(&token))),
            "the collected lines are already scrubbed: {lines:?}"
        );
        let proposal = propose(&domains, "/home/u", &[], &lines);
        let instructions = &proposal[0].instructions;
        assert_eq!(instructions.len(), 1, "{instructions:?}");
        assert!(instructions[0].text.starts_with("always use"), "{}", instructions[0].text);
        assert!(!instructions[0].text.contains(&token), "{}", instructions[0].text);
        assert_eq!(instructions[0].sessions.len(), 2);
    }
}
