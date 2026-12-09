// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Omarchy on this computer: whether it is here, which of its agents AgentMux can run, and the shared
//! instructions and skills it keeps for them.
//!
//! **Read-only, and no credential.** This module opens a handful of Omarchy's display-safe files and nothing
//! else: the one-word default-agent file, each agent's usage record (only its `ready` and `tierLabel`
//! fields are read), `~/.agents/AGENTS.md` and the `SKILL.md` of each skill under `~/.agents/skills`. It never
//! opens an agent's `auth.json`, `.credentials.json` or the keyring, and it writes nothing. Using an existing
//! sign-in is a separate, later step.
//!
//! Everything is on Linux only and only where `/usr/share/omarchy` exists: on any other computer every
//! function here answers "nothing", so no other platform changes.

use std::io::Read;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::agent_config::SKILL_TYPE_AGENT_SKILL;
use super::storage::AgentSkill;

/// Where Omarchy installs itself. Its `version` file there is stale, so the folder is what says it is present.
pub const OMARCHY_ROOT: &str = "/usr/share/omarchy";

/// Where pacman keeps what is installed: one folder per package, named `<package>-<version>-<release>`. The `omarchy`
/// package's folder is where the real Omarchy version is, since the `version` file under [`OMARCHY_ROOT`] is stale.
pub const PACMAN_LOCAL: &str = "/var/lib/pacman/local";

/// Omarchy's version, read from the name of its folder in pacman's database (`omarchy-4.6.0-1` is "4.6.0"); the edge
/// channel installs `omarchy-dev` instead, which is tried first. A file read, no command is run. `None` when neither
/// folder is there or a name is not in that shape: the version is for display and never decides what AgentMux does.
pub fn version_in(pacman_local: &Path) -> Option<String> {
    let names: Vec<String> = std::fs::read_dir(pacman_local)
        .ok()?
        .filter_map(|entry| entry.ok()?.file_name().into_string().ok())
        .collect();
    ["omarchy-dev-", "omarchy-"].into_iter().find_map(|prefix| {
        names.iter().find_map(|name| {
            let rest = name.strip_prefix(prefix)?;
            // `omarchy-local-ai-0.3-1` and the like are other packages: a version starts with a digit.
            if !rest.starts_with(|c: char| c.is_ascii_digit()) {
                return None;
            }
            // Drop the release after the last dash: `4.6.0-1` is "4.6.0".
            let version = rest.rsplit_once('-').map_or(rest, |(v, _release)| v);
            let valid = !version.is_empty()
                && version.len() <= MAX_LABEL_CHARS
                && version.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '+' | '~' | '-'));
            valid.then(|| version.to_string())
        })
    })
}

/// An agent Omarchy can install that AgentMux can run: Omarchy's name for it (also the name of its command) and
/// AgentMux's harness for it. Agents AgentMux cannot run (Antigravity, OpenClaw, Cursor, Kilo, Devin, Amp,
/// a local model, ...) are not here, so they are never listed. Antigravity (`agy`) is not the Gemini CLI.
pub const OMARCHY_AGENTS: &[(&str, &str)] = &[
    ("claude", "claude"),
    ("codex", "codex"),
    ("grok", "grok"),
    ("copilot", "copilot"),
    ("pi", "pi"),
    ("opencode", "opencode"),
    ("dsh", "dsh"),
    ("muse", "muse"),
    ("hermes", "hermes"),
];

/// The agents of [`OMARCHY_AGENTS`] that `omarchy install ai cli <name>` installs. Pi comes with Omarchy, and Hermes has an
/// installer of its own.
const INSTALLABLE: &[&str] = &["claude", "codex", "grok", "copilot", "opencode", "dsh", "muse"];

/// The command a person runs to install `provider`'s CLI from Omarchy, when this is Omarchy and there is one. AgentMux
/// shows it and never runs it.
pub fn install_command(roots: &Roots, provider: &str) -> Option<String> {
    let (name, _) = OMARCHY_AGENTS.iter().find(|(name, p)| *p == provider && INSTALLABLE.contains(name))?;
    roots.is_omarchy().then(|| format!("omarchy install ai cli {name}"))
}

const MAX_USAGE_BYTES: u64 = 256 * 1024;
const MAX_INSTRUCTIONS_BYTES: u64 = 64 * 1024;
const MAX_SKILL_BYTES: u64 = 256 * 1024;
const MAX_SKILLS: usize = 64;
const MAX_LABEL_CHARS: usize = 40;

/// The places this module reads, so a test can point them at a temporary folder.
#[derive(Debug, Clone)]
pub struct Roots {
    /// Whether this is Linux: Omarchy exists nowhere else.
    pub linux: bool,
    pub omarchy: PathBuf,
    pub home: PathBuf,
}

impl Roots {
    /// This computer's.
    pub fn here() -> Self {
        Roots { linux: cfg!(target_os = "linux"), omarchy: PathBuf::from(OMARCHY_ROOT), home: super::base::get_home_dir() }
    }

    /// Whether Omarchy is installed here.
    pub fn is_omarchy(&self) -> bool {
        self.linux && self.omarchy.is_dir()
    }
}

/// The harnesses whose account Omarchy's agents panel switches: it puts a command of the CLI's own name first on `PATH`
/// (in [`ACCOUNT_BIN`]) that runs the real CLI with the config folder of the account the person chose.
const ACCOUNT_DISPATCHED: &[&str] = &["claude", "codex", "grok"];

/// Where those commands are, under the person's home.
const ACCOUNT_BIN: &str = ".local/state/omarchy/agent-accounts/bin";

/// Whether an agent of this harness, run as Omarchy's own copy, signs in where the CLI and Omarchy's panel keep the login
/// (the person's home, or the account folder Omarchy's command names). AgentMux sets no config folder of its own for it,
/// so the login Omarchy shows is the login the agent uses; the account is switched in Omarchy, not in AgentMux.
pub fn signs_in_where_omarchy_does(harness: &str) -> bool {
    ACCOUNT_DISPATCHED.contains(&harness)
}

/// Whether this agent was made to run Omarchy's own copy of such a harness, on an Omarchy computer. It then has no
/// AgentMux account and no config folder of AgentMux's. The launch's folder, the spawn's sign-in gate and agent creation
/// all ask this.
pub fn agent_signs_in_at_home(mstore: &super::storage::store::Store, agent_id: &str, provider: &str) -> bool {
    signs_in_at_home_on(&Roots::here(), mstore, agent_id, provider)
}

/// [`agent_signs_in_at_home`] on a given computer. Off Omarchy it is never true: an agent set to the system's copy there
/// (the request allows it, and a bundle can carry it) keeps AgentMux's config folder and account.
fn signs_in_at_home_on(roots: &Roots, mstore: &super::storage::store::Store, agent_id: &str, provider: &str) -> bool {
    roots.is_omarchy()
        && mstore.agent_cli_source_get(agent_id) == super::storage::agent_cli_source::AgentCliSource::System
        && signs_in_where_omarchy_does(super::providers::resolve_provider_alias(provider))
}

/// Omarchy's account command for `harness` (`claude`, `codex` or `grok`), when it is there: the program to start so the
/// account chosen in Omarchy's agents panel is the account that runs. `None` for any other harness, off Omarchy, and
/// when the command is missing or not executable (the CLI on `PATH` is then the one to run, which is the primary account).
pub fn account_dispatcher(roots: &Roots, harness: &str) -> Option<PathBuf> {
    if !roots.is_omarchy() || !signs_in_where_omarchy_does(harness) {
        return None;
    }
    let path = roots.home.join(ACCOUNT_BIN).join(harness);
    is_executable_file(&path).then_some(path)
}

fn is_executable_file(path: &Path) -> bool {
    let Ok(meta) = std::fs::metadata(path) else { return false };
    if !meta.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        meta.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        true
    }
}

/// Omarchy's default agent: the one word in `~/.config/omarchy/defaults/agent`, which may be empty or missing.
pub fn default_agent(roots: &Roots) -> Option<String> {
    let text = read_capped(&roots.home.join(".config/omarchy/defaults/agent"), 256)?;
    let word = text.split_whitespace().next()?;
    let valid = word.len() <= 32 && word.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-');
    valid.then(|| word.to_string())
}

/// What an agent's usage record says about its sign-in. Only these two fields are ever read from it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SignIn {
    /// Omarchy's `ready`: the agent is signed in and usable.
    pub ready: bool,
    /// Omarchy's `tierLabel` ("Pro", "Max 5x", ...), when it has one.
    pub tier_label: Option<String>,
}

/// `~/.local/state/omarchy/agents/usage/<agent>.json`. `agent` is one of [`OMARCHY_AGENTS`], never a caller's word.
pub fn sign_in(roots: &Roots, agent: &str) -> SignIn {
    let path = roots.home.join(".local/state/omarchy/agents/usage").join(format!("{agent}.json"));
    let Some(text) = read_capped(&path, MAX_USAGE_BYTES) else { return SignIn::default() };
    let Ok(record) = serde_json::from_str::<serde_json::Value>(&text) else { return SignIn::default() };
    let ready = record.get("ready").and_then(serde_json::Value::as_bool).unwrap_or(false);
    let tier_label = record
        .get("tierLabel")
        .and_then(serde_json::Value::as_str)
        .map(clean_label)
        .filter(|label| !label.is_empty());
    SignIn { ready, tier_label }
}

/// A label for display: no control characters, no longer than [`MAX_LABEL_CHARS`].
fn clean_label(raw: &str) -> String {
    raw.chars().filter(|c| !c.is_control()).take(MAX_LABEL_CHARS).collect::<String>().trim().to_string()
}

/// One Omarchy agent as the picker lists it.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, ts_rs::TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct OmarchyAgent {
    /// Omarchy's name for it ("claude", "dsh").
    pub id: String,
    /// AgentMux's harness for it.
    pub provider_id: String,
    /// It is Omarchy's default agent.
    pub is_default: bool,
    /// Omarchy's record says it is signed in.
    pub signed_in: bool,
    /// The plan Omarchy's record names, when it names one.
    pub tier_label: Option<String>,
    /// The harness's own command is on this computer's PATH, so "Use my own installed harness" can run it.
    pub runs_from_path: bool,
}

/// The answer of `omarchy.detect`.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq, ts_rs::TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct OmarchyDetectResult {
    /// Omarchy is installed on this computer.
    pub present: bool,
    /// The agents Omarchy installed that AgentMux can run, in [`OMARCHY_AGENTS`] order. Empty when not present.
    pub agents: Vec<OmarchyAgent>,
    /// Omarchy's default agent as Omarchy names it ("claude", "amp"), whether or not AgentMux can run it; `None` when the
    /// person has not chosen one (Omarchy ships with none). The picker preselects it, or says how to choose one.
    pub default_agent: Option<String>,
    /// Omarchy's version ("4.6.0"), when pacman's record of it could be read. Shown beside the group's name; nothing is
    /// decided by it.
    pub version: Option<String>,
    /// The models Ollama and LM Studio serve on this computer now (`local_models`), for the picker's "On this computer" model
    /// choices. Empty when neither answers.
    pub local_models: Vec<super::local_models::LocalModel>,
}

/// The agents to list. `installed` says whether Omarchy's command of that name is on PATH; `runs_from_path` says whether
/// AgentMux's own command for that harness is, which is what "Use my own installed harness" needs.
pub fn detect(roots: &Roots, installed: impl Fn(&str) -> bool, runs_from_path: impl Fn(&str) -> bool) -> OmarchyDetectResult {
    if !roots.is_omarchy() {
        return OmarchyDetectResult::default();
    }
    let default = default_agent(roots);
    let agents = OMARCHY_AGENTS
        .iter()
        .filter(|(id, _)| installed(id))
        .map(|(id, provider)| {
            let sign_in = sign_in(roots, id);
            OmarchyAgent {
                id: id.to_string(),
                provider_id: provider.to_string(),
                is_default: default.as_deref() == Some(*id),
                signed_in: sign_in.ready,
                tier_label: sign_in.tier_label,
                runs_from_path: runs_from_path(provider),
            }
        })
        .collect();
    OmarchyDetectResult { present: true, agents, default_agent: default, version: None, local_models: Vec::new() }
}

/// `~/.agents/AGENTS.md` as a startup-file section, for a host agent on Omarchy. `None` when this is not Omarchy, the file
/// is missing, or it holds only comments (Omarchy writes it with a header comment and nothing else until the person adds
/// to it).
pub fn shared_instructions_block(roots: &Roots) -> Option<String> {
    if !roots.is_omarchy() {
        return None;
    }
    let path = roots.home.join(".agents/AGENTS.md");
    // A longer file is cut, not skipped: its first part is what the person wrote first.
    let text = read_capped(&path, MAX_INSTRUCTIONS_BYTES)?;
    let body = strip_html_comments(&text);
    let body = body.trim();
    if body.is_empty() {
        return None;
    }
    Some(format!(
        "## Shared instructions on this computer (Omarchy)\n\nFrom `~/.agents/AGENTS.md`, which Omarchy keeps for every agent on this computer. AgentMux reads it and never changes it.\n\n{body}"
    ))
}

/// `text` without its `<!-- ... -->` comments.
fn strip_html_comments(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find("<!--") {
        out.push_str(&rest[..start]);
        match rest[start..].find("-->") {
            Some(end) => rest = &rest[start + end + 3..],
            None => return out,
        }
    }
    out.push_str(rest);
    out
}

/// The skills under `~/.agents/skills`, each its `SKILL.md` as an Agent Skill, for `agent_id`. Empty when this is not Omarchy.
/// Only the `SKILL.md` is read: the files beside it are not copied.
pub fn shared_skills(roots: &Roots, agent_id: &str) -> Vec<AgentSkill> {
    if !roots.is_omarchy() {
        return Vec::new();
    }
    let Ok(entries) = std::fs::read_dir(roots.home.join(".agents/skills")) else { return Vec::new() };
    let mut folders: Vec<PathBuf> = entries.filter_map(Result::ok).map(|e| e.path()).collect();
    folders.sort();
    folders
        .iter()
        .filter_map(|folder| skill_at(folder, agent_id))
        .take(MAX_SKILLS)
        .collect()
}

fn skill_at(folder: &Path, agent_id: &str) -> Option<AgentSkill> {
    // The folder may be a link into Omarchy's own skills; `is_dir` follows it, and nothing is written through it.
    if !folder.is_dir() {
        return None;
    }
    let folder_name = folder.file_name()?.to_str()?;
    if folder_name.starts_with('.') {
        return None;
    }
    let text = read_capped_whole(&folder.join("SKILL.md"), MAX_SKILL_BYTES)?;
    let (name, description, body) = super::skill_import::parse_skill_md(&text, folder_name);
    if body.trim().is_empty() {
        return None;
    }
    Some(AgentSkill {
        id: format!("omarchy:{folder_name}"),
        agent_id: agent_id.to_string(),
        name,
        trigger: String::new(),
        skill_type: SKILL_TYPE_AGENT_SKILL.to_string(),
        description,
        content: body,
        created_at: 0,
    })
}

/// `skills` with Omarchy's shared skills added, for a host agent. A shared skill whose name an agent skill already has is
/// left out, so the agent's own (or AgentMux's) wins.
pub fn with_shared_skills(roots: &Roots, mut skills: Vec<AgentSkill>, agent_id: &str, host_agent: bool) -> Vec<AgentSkill> {
    if !host_agent {
        return skills;
    }
    for shared in shared_skills(roots, agent_id) {
        let taken = skills.iter().any(|s| s.name.eq_ignore_ascii_case(&shared.name));
        if !taken {
            skills.push(shared);
        }
    }
    skills
}

/// The file's text, cut at `max` bytes (on a character boundary); `None` when it cannot be read.
fn read_capped(path: &Path, max: u64) -> Option<String> {
    let file = std::fs::File::open(path).ok()?;
    let mut bytes = Vec::new();
    file.take(max).read_to_end(&mut bytes).ok()?;
    let text = String::from_utf8_lossy(&bytes).into_owned();
    Some(text.trim_end_matches('\u{FFFD}').to_string())
}

/// The file's text, or `None` when it is longer than `max` bytes or cannot be read.
fn read_capped_whole(path: &Path, max: u64) -> Option<String> {
    if std::fs::metadata(path).ok()?.len() > max {
        return None;
    }
    std::fs::read_to_string(path).ok()
}

#[cfg(test)]
#[path = "omarchy_tests.rs"]
mod tests;
