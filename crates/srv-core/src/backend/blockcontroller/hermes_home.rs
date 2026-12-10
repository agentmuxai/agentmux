// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The `HERMES_HOME` of one Hermes agent (task #49776).
//!
//! Hermes keeps everything it learns in its home: `memories/` (MEMORY.md and USER.md), `skills/` (the ones it writes itself),
//! `state.db` (the sessions its recall searches) and the sign-in. The account's home is shared by every Hermes agent on the
//! account, so those agents' memories, user profile and sessions mixed. Each agent now has a home of its own,
//! `<the account's Hermes home>/agents/<its uid>`, as a container agent has in its own volume:
//!
//! - What the agent learns stays with it. What the account's home already holds stays where it is, untouched, as an archive: its
//!   memory and sessions are not split or copied (they are mixed), and its `skills/` folder is read by every agent's Hermes as an
//!   external skills folder (`skills.external_dirs`), so the skills written before keep working. The agent's own new skills go in
//!   its own home.
//! - An agent that names no endpoint runs on the account's sign-in and settings: its home starts with a copy of the account's
//!   `config.yaml`, and `auth.json` and `.env` are copied again whenever the account's are newer. One that names an endpoint
//!   (a model route, or a model the person points it at) is given none of them: its endpoint is written as a `model:` block
//!   (`hermes_model_block`) into a file of its own, and no key of the account reaches it. An agent that changes from one to
//!   the other has the copies taken out of its home (its settings kept aside as `config.yaml.account`, and put back when it
//!   returns), so what it was before never reaches what it is now.
//!
//! The person's `config.yaml` is never rewritten: our `skills:` block lies between two comment lines of its own, as the `model:`
//! block does, and nothing is written when the file already has a `skills:` key of the person's.

use super::hermes_model_block::{self, lines_of, plain_mapping, quoted, Edit};
use std::collections::HashMap;
use std::path::Path;

const BEGIN: &str = "# agentmux:skills begin (the skills this sign-in had before each agent had a home of its own; delete these lines to stop reading them)";
const END: &str = "# agentmux:skills end";
const BEGIN_PREFIX: &str = "# agentmux:skills begin";
/// The files of the account's sign-in, copied to an agent that runs on it.
const SIGN_IN: [&str; 2] = ["auth.json", ".env"];
/// In a home that holds copies of the account's settings and sign-in.
const MARKER: &str = ".account-copy";
/// The agent's settings from when it ran on the account, kept aside while it names an endpoint.
const ACCOUNT_SETTINGS: &str = "config.yaml.account";
/// The agent's own file from when it named an endpoint, kept aside while it runs on the account.
const ENDPOINT_SETTINGS: &str = "config.yaml.endpoint";
/// The launch environment's name for the read-only folder of the agent's skills from AgentMux's library.
pub(super) const SKILLS_DIR_VAR: &str = "AGENTMUX_SKILLS_DIR";

/// Run on the spawn env before `hermes acp` starts: the agent is given its own `HERMES_HOME`. An agent with no uid to key a
/// folder by, or whose account has no `HERMES_HOME`, keeps the account's. An error stops the launch: started on the account's
/// home, or with a half-made one, the agent would mix its memory with the others' or reach the account's sign-in.
pub(super) fn prepare_home(env: &mut HashMap<String, String>) -> std::io::Result<()> {
    let named = |env: &HashMap<String, String>, key: &str| env.get(key).map(|v| v.trim().to_string()).filter(|v| !v.is_empty());
    let (Some(shared), Some(uid)) = (named(env, "HERMES_HOME"), named(env, "AGENTMUX_AGENT_UID")) else {
        return Ok(());
    };
    let key: String = uid.chars().filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_')).take(64).collect();
    if key.is_empty() {
        return Ok(());
    }
    let shared = Path::new(&shared);
    let home = shared.join("agents").join(key);
    let url = named(env, "OPENAI_BASE_URL");
    let model = named(env, "HERMES_MODEL");
    std::fs::create_dir_all(&home)?;
    // Named first: a step below that fails must not leave the agent on the account's home (the launch is stopped by the error).
    env.insert("HERMES_HOME".to_string(), home.to_string_lossy().into_owned());
    if url.is_none() {
        seed(shared, &home)?;
    } else {
        leave_account(&home)?;
    }
    // The folders of skills Hermes reads beside its own: the account's earlier ones, and the library's for this agent (the
    // folder of the agent's effective skills AgentMux materializes, when there is one).
    let archive = shared.join("skills");
    let mut skills: Vec<String> = archive.is_dir().then(|| archive.to_string_lossy().into_owned()).into_iter().collect();
    skills.extend(named(env, SKILLS_DIR_VAR).filter(|d| Path::new(d).is_dir()));
    write_config(&home, url.as_deref(), model.as_deref(), &skills)
}

/// An agent that names an endpoint: a home that holds the account's copies has them taken out, so the account's keys and `model:`
/// never reach the endpoint. Its settings are kept aside, and the file it had for an endpoint is put back.
fn leave_account(home: &Path) -> std::io::Result<()> {
    if !home.join(MARKER).exists() {
        return Ok(());
    }
    for name in SIGN_IN {
        remove(&home.join(name))?;
    }
    rename_if_there(&home.join("config.yaml"), &home.join(ACCOUNT_SETTINGS))?;
    rename_if_there(&home.join(ENDPOINT_SETTINGS), &home.join("config.yaml"))?;
    remove(&home.join(MARKER))
}

fn remove(path: &Path) -> std::io::Result<()> {
    match std::fs::remove_file(path) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

fn rename_if_there(from: &Path, to: &Path) -> std::io::Result<()> {
    match std::fs::rename(from, to) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

/// The account's settings and sign-in for an agent that runs on them: its `config.yaml` once (the agent's own changes to it
/// are kept after that; one it had from before it named an endpoint is put back), the sign-in files whenever the account's are
/// newer than the agent's.
fn seed(shared: &Path, home: &Path) -> std::io::Result<()> {
    let modified = |p: &Path| std::fs::metadata(p).and_then(|m| m.modified()).ok();
    if !home.join(MARKER).exists() {
        // Coming from an endpoint (or new): the file there holds only that endpoint's block.
        rename_if_there(&home.join("config.yaml"), &home.join(ENDPOINT_SETTINGS))?;
        rename_if_there(&home.join(ACCOUNT_SETTINGS), &home.join("config.yaml"))?;
        if !home.join("config.yaml").exists() && shared.join("config.yaml").is_file() {
            std::fs::copy(shared.join("config.yaml"), home.join("config.yaml"))?;
        }
        std::fs::write(home.join(MARKER), "this home holds copies of the account's settings and sign-in\n")?;
    }
    for name in SIGN_IN {
        let from = shared.join(name);
        let Some(theirs) = modified(&from).filter(|_| from.is_file()) else { continue };
        if modified(&home.join(name)).is_none_or(|own| theirs > own) {
            std::fs::copy(&from, home.join(name))?;
        }
    }
    Ok(())
}

/// `<home>/config.yaml` made as the agent names: its endpoint's `model:` block and the archive's skills folder. Written once,
/// and only when the text changed.
pub(super) fn write_config(home: &Path, base_url: Option<&str>, model: Option<&str>, skills: &[String]) -> std::io::Result<()> {
    let path = home.join("config.yaml");
    let existing = match std::fs::read_to_string(&path) {
        Ok(text) => Some(text),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => return Err(e),
    };
    let mut text = existing.clone();
    if let Edit::Write(t) = hermes_model_block::edit(text.as_deref(), base_url, model) {
        text = Some(t);
    }
    if let Some(t) = skills_edit(text.as_deref(), skills) {
        text = Some(t);
    }
    match text {
        Some(text) if existing.as_deref() != Some(text.as_str()) => {
            let temp = home.join(format!("config.yaml.agentmux-new-{}", std::process::id()));
            std::fs::write(&temp, text)?;
            std::fs::rename(&temp, &path)
        }
        _ => Ok(()),
    }
}

/// A `config.yaml` (`existing`, `None` when there is none) with the `skills:` block that reads `dirs`; `None` when it is to be
/// left as it is. Every byte outside our own block is kept.
pub(super) fn skills_edit(existing: Option<&str>, dirs: &[String]) -> Option<String> {
    let text = existing.unwrap_or("");
    let newline = if text.contains("\r\n") { "\r\n" } else { "\n" };
    let wanted = block(dirs);
    let raw: Vec<&str> = text.split_inclusive('\n').collect();
    let lines: Vec<&str> = raw.iter().map(|l| l.trim_end_matches(['\r', '\n'])).collect();
    let begin = lines.iter().position(|l| l.trim_end().starts_with(BEGIN_PREFIX));
    let end = begin.and_then(|b| lines[b..].iter().position(|l| l.trim_end() == END).map(|e| b + e));
    if let (Some(begin), Some(end)) = (begin, end) {
        // Our block: the only part ever replaced.
        let mut out: String = raw[..begin].concat();
        out.push_str(&lines_of(&wanted.unwrap_or_default(), newline));
        out.push_str(&raw[end + 1..].concat());
        return (out != text).then_some(out);
    }
    let wanted = wanted?;
    if begin.is_some() || has_own_skills_key(&lines) || !plain_mapping(&lines) {
        return None;
    }
    let mut out = text.to_string();
    if !out.is_empty() && !out.ends_with('\n') {
        out.push_str(newline);
    }
    out.push_str(&lines_of(&wanted, newline));
    Some(out)
}

/// The lines of the block, or `None` when there is no folder to name (or one is not a value that can be written).
fn block(dirs: &[String]) -> Option<Vec<String>> {
    if dirs.is_empty() {
        return None;
    }
    let mut lines = vec![BEGIN.to_string(), "skills:".to_string(), "  external_dirs:".to_string()];
    for dir in dirs {
        lines.push(format!("    - {}", quoted(dir)?));
    }
    lines.push(END.to_string());
    Some(lines)
}

/// Whether the person's own text has a top-level `skills` key.
fn has_own_skills_key(lines: &[&str]) -> bool {
    lines.iter().any(|l| ["skills", "\"skills\"", "'skills'"].iter().any(|k| l.trim_end().strip_prefix(k).is_some_and(|rest| rest.trim_start().starts_with(':'))))
}

#[cfg(test)]
#[path = "hermes_home_tests.rs"]
mod tests;
