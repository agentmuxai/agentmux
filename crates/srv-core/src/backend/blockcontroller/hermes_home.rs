// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The `HERMES_HOME` of one Hermes agent (task #49776).
//!
//! Hermes keeps everything it learns in its home: `memories/` (MEMORY.md and USER.md), `skills/` (the ones it writes itself),
//! `state.db` (the sessions its recall searches) and the sign-in. The account's home is shared by every Hermes agent on the
//! account, so those agents' memories, user profile and sessions mixed. Each agent now has a home of its own,
//! `<the account's Hermes home>/profiles/<its uid>`, as a container agent has in its own volume. The folder is named as Hermes's
//! own profiles are (`<root>/profiles/<name>`), so Hermes reads the account's `auth.json` as the root store beside its own: one
//! sign-in per account, never a copy. A token it refreshes is written back to that one file under its lock (Hermes's
//! `_provider_state_transaction`: "persisting a rotated Nous refresh token only to the profile would leave the global/root
//! store stale"), so two agents on one sign-in do not break each other when the token rotates.
//!
//! - An agent moved to another account takes its home with it (`carry_from_another_account`): what it learned, never a sign-in,
//!   and not the old account's settings.
//! - What the agent learns stays with it. What the account's home already holds stays where it is, untouched, as an archive: its
//!   memory and sessions are not split or copied (they are mixed), and its `skills/` folder is read by every agent's Hermes as an
//!   external skills folder (`skills.external_dirs`), so the skills written before keep working. The agent's own new skills go in
//!   its own home.
//! - An agent that names no endpoint runs on the account's sign-in and settings: its home starts with a copy of the account's
//!   `config.yaml` (settings are not credentials), the account's `auth.json` is read through the profile layout above, and the
//!   keys of the account's `.env` are put in the agent's own environment when the launch starts (they are not copied to a file).
//!   One that names an endpoint (a model route, or a model the person points it at) gets none of them: its endpoint is written
//!   as a `model:` block (`hermes_model_block`) into a file of its own, and no `.env` key of the account reaches it. An agent
//!   that changes from one to the other has its settings kept aside (`config.yaml.account`, and put back when it returns).
//!
//! The person's `config.yaml` is never rewritten: our `skills:` block lies between two comment lines of its own, as the `model:`
//! block does, and nothing is written when the file already has a `skills:` key of the person's.

use super::hermes_model_block::{self, lines_of, plain_mapping, quoted, Edit};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

const BEGIN: &str = "# agentmux:skills begin (the skills this sign-in had before each agent had a home of its own; delete these lines to stop reading them)";
const END: &str = "# agentmux:skills end";
const BEGIN_PREFIX: &str = "# agentmux:skills begin";
/// Copies of the account's sign-in that an earlier build made in an agent's home: taken out once (`drop_copied_sign_in`).
const SIGN_IN: [&str; 2] = ["auth.json", ".env"];
/// In a home that holds a copy of the account's settings.
const MARKER: &str = ".account-copy";
/// What the marker says. An earlier build's said "settings and sign-in": a marker with those words means copies of both are there.
const MARKER_TEXT: &str = "this home holds a copy of the account's settings\n";
/// The agent's settings from when it ran on the account, kept aside while it names an endpoint.
const ACCOUNT_SETTINGS: &str = "config.yaml.account";
/// The agent's own file from when it named an endpoint, kept aside while it runs on the account.
const ENDPOINT_SETTINGS: &str = "config.yaml.endpoint";
/// The settings a home had under the account the agent was moved from.
const PREVIOUS_SETTINGS: &str = "config.yaml.previous";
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
    let home = shared.join("profiles").join(&key);
    // The folder an earlier build named its agents' homes by (`agents/<uid>`) moves, with all it holds, to the profile layout.
    let earlier = shared.join("agents").join(&key);
    if !home.exists() && earlier.is_dir() {
        std::fs::create_dir_all(shared.join("profiles"))?;
        std::fs::rename(&earlier, &home)?;
    }
    if !home.exists() {
        carry_from_another_account(shared, &home, &key)?;
    }
    let url = named(env, "OPENAI_BASE_URL");
    let model = named(env, "HERMES_MODEL");
    std::fs::create_dir_all(&home)?;
    drop_copied_sign_in(&home)?;
    restore_own_sign_in(shared, &home, &key)?;
    // Named first: a step below that fails must not leave the agent on the account's home (the launch is stopped by the error).
    env.insert("HERMES_HOME".to_string(), home.to_string_lossy().into_owned());
    if url.is_none() {
        seed(shared, &home)?;
        account_env(shared, env);
    } else {
        leave_account(&home)?;
    }
    // The folders of skills Hermes reads beside its own: the account's earlier ones, and the library's for this agent (the
    // folder of the agent's effective skills AgentMux materializes, when there is one).
    let archive = shared.join("skills");
    let mut skills: Vec<String> = archive.is_dir().then(|| archive.to_string_lossy().into_owned()).into_iter().collect();
    skills.extend(named(env, SKILLS_DIR_VAR).filter(|d| Path::new(d).is_dir()));
    write_config(&home, url.as_deref(), model.as_deref(), named(env, "OPENAI_API_KEY").is_some(), &skills)
}

/// The agent's home under another sign-in, when this one has none: the agent was moved to this account, and what it
/// learned comes with it. No sign-in comes, and the old account's settings are set aside so this account's are used. All of
/// that is done in the old place and the move is last, so a launch that stops part way does it again.
fn carry_from_another_account(shared: &Path, home: &Path, key: &str) -> std::io::Result<()> {
    let Some(old) = home_under_another_account(shared, key) else {
        return Ok(());
    };
    let copies = std::fs::read_to_string(old.join(MARKER)).is_ok_and(|t| t.contains("sign-in"));
    for name in SIGN_IN {
        if copies {
            remove(&old.join(name))?;
        } else {
            set_aside_own_sign_in(&old, key, name)?;
        }
    }
    remove(&old.join(ACCOUNT_SETTINGS))?;
    if old.join(MARKER).exists() {
        rename_if_there(&old.join("config.yaml"), &old.join(PREVIOUS_SETTINGS))?;
        remove(&old.join(MARKER))?;
    }
    std::fs::create_dir_all(shared.join("profiles"))?;
    std::fs::rename(&old, home)
}

/// Where a root keeps the sign-in files an agent made for itself (a `hermes auth login` in its home) while the agent is on
/// another account: with the account they were made under, and removed with it.
fn own_sign_in_dir(root: &Path, key: &str) -> PathBuf {
    root.join("own-sign-ins").join(key)
}

/// `old` is `<root>/profiles/<key>` or `<root>/agents/<key>`.
fn set_aside_own_sign_in(old: &Path, key: &str, name: &str) -> std::io::Result<()> {
    let Some(root) = old.parent().and_then(Path::parent) else { return Ok(()) };
    if !old.join(name).is_file() {
        return Ok(());
    }
    let aside = own_sign_in_dir(root, key);
    std::fs::create_dir_all(&aside)?;
    std::fs::rename(old.join(name), aside.join(name))
}

/// The agent is back on an account it had made a sign-in of its own under: the files return to its home.
fn restore_own_sign_in(shared: &Path, home: &Path, key: &str) -> std::io::Result<()> {
    let aside = own_sign_in_dir(shared, key);
    for name in SIGN_IN {
        if aside.join(name).is_file() && !home.join(name).exists() {
            std::fs::rename(aside.join(name), home.join(name))?;
        }
    }
    Ok(())
}

/// Where the same agent has a home under another sign-in of this AgentMux (`identities/<account>/hermes`, or the one with
/// no account, `providers/hermes`): the one used last, when there are several. `None` for a `shared` that is neither, such
/// as the person's own `~/.hermes`.
fn home_under_another_account(shared: &Path, key: &str) -> Option<PathBuf> {
    let holder = shared.parent()?;
    let data = if holder.file_name()? == "providers" {
        holder.parent()?
    } else if holder.parent()?.file_name()? == "identities" {
        holder.parent()?.parent()?
    } else {
        return None;
    };
    let name = shared.file_name()?;
    std::fs::read_dir(data.join("identities"))
        .into_iter()
        .flatten()
        .flatten()
        .map(|account| account.path().join(name))
        .chain([data.join("providers").join(name)])
        .filter(|root| root != shared)
        .flat_map(|root| [root.join("profiles").join(key), root.join("agents").join(key)])
        .filter(|home| std::fs::symlink_metadata(home).is_ok_and(|m| m.is_dir()))
        .max_by_key(|home| std::fs::metadata(home.join("state.db")).or_else(|_| std::fs::metadata(home)).and_then(|m| m.modified()).ok())
}

/// A home an earlier build made holds copies of the account's `auth.json` and `.env`, which its marker says in words. They are
/// taken out once, for an agent with an endpoint or not, and the marker rewritten: a sign-in file there afterwards is Hermes's own
/// for the agent (a `hermes auth login` in its home), and is left alone. Two copies of one refresh token break each other.
fn drop_copied_sign_in(home: &Path) -> std::io::Result<()> {
    let marker = home.join(MARKER);
    if !std::fs::read_to_string(&marker).is_ok_and(|t| t.contains("sign-in")) {
        return Ok(());
    }
    for name in SIGN_IN {
        remove(&home.join(name))?;
    }
    std::fs::write(&marker, MARKER_TEXT)
}

/// An agent that names an endpoint: a home that holds the account's settings has them put aside, so the account's `model:` never
/// reaches the endpoint. Its settings are kept aside, and the file it had for an endpoint is put back.
fn leave_account(home: &Path) -> std::io::Result<()> {
    if !home.join(MARKER).exists() {
        return Ok(());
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

/// The account's settings for an agent that runs on them: its `config.yaml` once (the agent's own changes to it are kept after
/// that; one it had from before it named an endpoint is put back). The sign-in is not copied: see the module's header.
fn seed(shared: &Path, home: &Path) -> std::io::Result<()> {
    if !home.join(MARKER).exists() {
        // Coming from an endpoint (or new): the file there holds only that endpoint's block.
        rename_if_there(&home.join("config.yaml"), &home.join(ENDPOINT_SETTINGS))?;
        rename_if_there(&home.join(ACCOUNT_SETTINGS), &home.join("config.yaml"))?;
        if !home.join("config.yaml").exists() && shared.join("config.yaml").is_file() {
            std::fs::copy(shared.join("config.yaml"), home.join("config.yaml"))?;
        }
        std::fs::write(home.join(MARKER), MARKER_TEXT)?;
    }
    Ok(())
}

/// The keys of the account's `<home>/.env` (what `hermes setup` writes a provider key into) as the agent's own environment, for
/// those the agent's launch has not set itself. A value is held by the process only; no file of the account's is copied.
fn account_env(shared: &Path, env: &mut HashMap<String, String>) {
    let Ok(text) = std::fs::read_to_string(shared.join(".env")) else { return };
    let launch = |name: &str| env.get(name).cloned();
    // What the child inherits of this process's environment.
    let inherited = |name: &str| (!crate::backend::pane_env::should_strip(name)).then(|| std::env::var(name).ok()).flatten();
    let values = resolve_dotenv(parse_dotenv(&text), &launch, &inherited);
    for (key, value) in values {
        env.entry(key).or_insert(value);
    }
}

/// The pairs of [`parse_dotenv`]: the last assignment of a key is its value, and a reference in it reads what the child
/// will have under that name: the `launch`'s own, else what the file assigned above, else what is `inherited`.
fn resolve_dotenv(pairs: Vec<(String, String)>, launch: &dyn Fn(&str) -> Option<String>, inherited: &dyn Fn(&str) -> Option<String>) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    for (key, raw) in pairs {
        let value = expand(&raw, &|name| launch(name).or_else(|| out.iter().find(|(k, _)| k == name).map(|(_, v)| v.clone())).or_else(|| inherited(name)));
        match out.iter_mut().find(|(k, _)| *k == key) {
            Some(slot) => slot.1 = value,
            None => out.push((key, value)),
        }
    }
    out
}

/// `${NAME}` and `${NAME:-default}` replaced by what `get` has for the name, else the default, else nothing. Any other text,
/// `$NAME` included, stays as written.
fn expand(raw: &str, get: &dyn Fn(&str) -> Option<String>) -> String {
    let mut out = String::new();
    let mut rest = raw;
    while let Some(at) = rest.find("${") {
        let after = &rest[at + 2..];
        let Some(end) = after.find('}') else { break };
        let (name, default) = after[..end].split_once(":-").unwrap_or((&after[..end], ""));
        if name.contains(':') {
            out.push_str(&rest[..at + 2]);
            rest = after;
            continue;
        }
        out.push_str(&rest[..at]);
        out.push_str(&get(name).unwrap_or_else(|| default.to_string()));
        rest = &after[end + 1..];
    }
    out.push_str(rest);
    out
}

/// `KEY=VALUE` lines as python-dotenv reads the plain ones: blank lines and `#` lines skipped, an optional `export `, a value in
/// single or double quotes with the quotes taken off and a backslash escape read (`\\"`, `\\'`, `\\\\`, and `\\n`, `\\t`, `\\r` in
/// double quotes), an unquoted one cut at ` #`. A line that is not that is left out.
pub(super) fn parse_dotenv(text: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        let line = line.strip_prefix("export ").map(str::trim_start).unwrap_or(line);
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else { continue };
        let key = key.trim();
        if key.is_empty() || !key.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') || key.starts_with(|c: char| c.is_ascii_digit()) {
            continue;
        }
        let value = value.trim();
        let value = match value.chars().next() {
            Some('"' | '\'') => match unquote(value) {
                Some(v) => v,
                None => continue,
            },
            _ => value.split(" #").next().unwrap_or("").trim_end().to_string(),
        };
        out.push((key.to_string(), value));
    }
    out
}

/// The text of a quoted value (`value` starts with its quote), up to the closing quote that no backslash escapes; `None` when it
/// never closes.
fn unquote(value: &str) -> Option<String> {
    let mut chars = value.chars();
    let quote = chars.next()?;
    let (mut out, mut escaped) = (String::new(), false);
    for c in chars {
        if escaped {
            match (quote, c) {
                ('"', 'n') => out.push('\n'),
                ('"', 't') => out.push('\t'),
                ('"', 'r') => out.push('\r'),
                (_, '\\' | '"' | '\'') => out.push(c),
                _ => {
                    out.push('\\');
                    out.push(c);
                }
            }
            escaped = false;
        } else if c == '\\' {
            escaped = true;
        } else if c == quote {
            return Some(out);
        } else {
            out.push(c);
        }
    }
    None
}

/// `<home>/config.yaml` made as the agent names: its endpoint's `model:` block and the archive's skills folder. Written once,
/// and only when the text changed.
pub(super) fn write_config(home: &Path, base_url: Option<&str>, model: Option<&str>, key_from_env: bool, skills: &[String]) -> std::io::Result<()> {
    let path = home.join("config.yaml");
    let existing = match std::fs::read_to_string(&path) {
        Ok(text) => Some(text),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => return Err(e),
    };
    let mut text = existing.clone();
    if let Edit::Write(t) = hermes_model_block::edit(text.as_deref(), base_url, model, key_from_env) {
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
