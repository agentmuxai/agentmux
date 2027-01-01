// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Put `gh-agent`'s publish guard in front of every `git push` an agent makes.
//!
//! `gh-agent` writes a git hooks directory whose `pre-push` scans what a push
//! to a public repository would publish and refuses it on a hit; the other
//! hooks in it run the repository's own hook of that name. Git only uses it if
//! `core.hooksPath` points there, and a repository's own `core.hooksPath` (this
//! repo sets `.githooks`) beats a global one. Configuration from the
//! environment (`GIT_CONFIG_COUNT`, `GIT_CONFIG_KEY_<n>`, `GIT_CONFIG_VALUE_<n>`)
//! beats both, so that is how agents get it.
//!
//! The directory is computed the way `gh-agent hooks-path` computes it, from
//! the agent's own env first and then this process's, rather than by running
//! `gh-agent` on every spawn. It is only used once `gh-agent` has written it
//! (any `gh-agent` 0.5+ run as git's credential helper does); an agent started
//! before that gets it at its next start. Without it the spawn goes ahead
//! unchanged: the guard is an extra check, never a reason to fail.
//!
//! Like `GH_CONFIG_DIR` from `backend::gh_guard`, the entry is reserved: a value
//! for `core.hooksPath` already in the env is replaced, not kept.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Once;

const COUNT: &str = "GIT_CONFIG_COUNT";
pub(crate) const HOOKS_PATH_KEY: &str = "core.hooksPath";
/// Larger counts already in the env are not trusted (and not looped over).
pub(crate) const MAX_ENTRIES: usize = 1024;
/// How many entries of its own an environment can hold: the room an addition to a count of
/// this size (`git_program_settings::entries_over`) is sure to fit in below `MAX_ENTRIES`.
pub(crate) const MAX_CARRIED: usize = MAX_ENTRIES - 256;
/// The line `gh-agent` writes into every hook it generates.
const MARKER: &str = "gh-agent publish guard";

/// Block meta on an agent's PtyShell: the hooks directory, which the PTY spawn
/// sets through `GIT_CONFIG_*` (`blockcontroller::shell::lifecycle`). A PTY
/// shell's env is built from its own block, not from the agent's, so the
/// setting travels on that block, as `gh_guard`'s directory does.
pub const META_KEY_PTYSHELL_GIT_HOOKS_PATH: &str = "ptyshell:githookspath";

/// Where `gh-agent` writes its hooks: `GH_AGENT_HOOKS_DIR`, else
/// `%LOCALAPPDATA%\gh-agent-hooks` on Windows and
/// `$XDG_DATA_HOME/gh-agent/hooks` (default `~/.local/share`) elsewhere.
pub fn gh_agent_hooks_dir(get: impl Fn(&str) -> Option<String>, home: &Path, windows: bool) -> PathBuf {
    let get = |k: &str| get(k).filter(|v| !v.is_empty());
    if let Some(dir) = get("GH_AGENT_HOOKS_DIR") {
        return PathBuf::from(dir);
    }
    if windows {
        let base = get("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(|| home.join("AppData").join("Local"));
        return base.join("gh-agent-hooks");
    }
    let base = get("XDG_DATA_HOME").map(PathBuf::from).unwrap_or_else(|| home.join(".local").join("share"));
    base.join("gh-agent").join("hooks")
}

/// Whether `dir` holds hooks `gh-agent` wrote.
pub fn is_guard_hooks_dir(dir: &Path) -> bool {
    std::fs::read_to_string(dir.join("pre-push")).map(|s| s.contains(MARKER)).unwrap_or(false)
}

fn parse_count(get: &impl Fn(&str) -> Option<String>) -> usize {
    get(COUNT)
        .and_then(|c| c.trim().parse().ok())
        .filter(|c: &usize| *c <= MAX_ENTRIES)
        .unwrap_or(0)
}

/// The count `GIT_CONFIG_COUNT` names, as written (0 when it is absent or not a number).
pub(crate) fn declared_count(get: &impl Fn(&str) -> Option<String>) -> usize {
    get(COUNT).and_then(|c| c.trim().parse().ok()).unwrap_or(0)
}

/// The variables that make `entries` the whole `GIT_CONFIG_*` list: the slots numbered from 0, and the count.
pub(crate) fn git_config_slots(entries: &[(String, String)]) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::with_capacity(entries.len() * 2 + 1);
    for (i, (k, v)) in entries.iter().enumerate() {
        out.push((format!("GIT_CONFIG_KEY_{i}"), k.clone()));
        out.push((format!("GIT_CONFIG_VALUE_{i}"), v.clone()));
    }
    out.push((COUNT.to_string(), entries.len().to_string()));
    out
}

/// The variables that set `key = value` on top of the `GIT_CONFIG_*` entries
/// `get` already sees. Every slot that names `key` (case-insensitively, as git
/// does for the section and name) gets the value, since git uses the last one
/// it finds; with none, a slot is appended.
pub fn git_config_entries(get: impl Fn(&str) -> Option<String>, key: &str, value: &str) -> Vec<(String, String)> {
    let count = parse_count(&get);
    let mut out: Vec<(String, String)> = (0..count)
        .filter(|i| get(&format!("GIT_CONFIG_KEY_{i}")).is_some_and(|k| k.eq_ignore_ascii_case(key)))
        .map(|i| (format!("GIT_CONFIG_VALUE_{i}"), value.to_string()))
        .collect();
    if !out.is_empty() {
        out.push((COUNT.to_string(), count.to_string()));
        return out;
    }
    vec![
        (format!("GIT_CONFIG_KEY_{count}"), key.to_string()),
        (format!("GIT_CONFIG_VALUE_{count}"), value.to_string()),
        (COUNT.to_string(), (count + 1).to_string()),
    ]
}

/// Whether the `GIT_CONFIG_*` entries `get` sees name `key` (matched without case).
pub fn git_config_has(get: &impl Fn(&str) -> Option<String>, key: &str) -> bool {
    (0..parse_count(get)).any(|i| get(&format!("GIT_CONFIG_KEY_{i}")).is_some_and(|k| k.eq_ignore_ascii_case(key)))
}

/// Whether the `GIT_CONFIG_*` entries `get` sees give `key` exactly `value` somewhere (the name matched without case).
pub fn git_config_has_value(get: &impl Fn(&str) -> Option<String>, key: &str, value: &str) -> bool {
    (0..parse_count(get)).any(|i| {
        get(&format!("GIT_CONFIG_KEY_{i}")).is_some_and(|k| k.eq_ignore_ascii_case(key)) && get(&format!("GIT_CONFIG_VALUE_{i}")).is_some_and(|v| v == value)
    })
}

/// The variables that put `key = value` before every `GIT_CONFIG_*` entry `get` sees, the others renumbered after
/// it: for a setting git reads in order, where an empty value clears the list built before it.
pub fn git_config_prepend(get: &impl Fn(&str) -> Option<String>, key: &str, value: &str) -> Vec<(String, String)> {
    let count = parse_count(get);
    let mut out = vec![("GIT_CONFIG_KEY_0".to_string(), key.to_string()), ("GIT_CONFIG_VALUE_0".to_string(), value.to_string())];
    for i in 0..count {
        out.push((format!("GIT_CONFIG_KEY_{}", i + 1), get(&format!("GIT_CONFIG_KEY_{i}")).unwrap_or_default()));
        out.push((format!("GIT_CONFIG_VALUE_{}", i + 1), get(&format!("GIT_CONFIG_VALUE_{i}")).unwrap_or_default()));
    }
    out.push((COUNT.to_string(), (count + 1).to_string()));
    out
}

/// `env` without its `core.hooksPath` entries, the others renumbered: for a
/// container, where the host's hooks directory means nothing, but any other
/// `GIT_CONFIG_*` setting the agent's env carries must still work.
pub fn without_hooks_path(env: &HashMap<String, String>) -> HashMap<String, String> {
    without_git_config_key(env, HOOKS_PATH_KEY)
}

/// `env` without the `GIT_CONFIG_*` entries for `key` (matched without case), the others renumbered.
pub fn without_git_config_key(env: &HashMap<String, String>, key: &str) -> HashMap<String, String> {
    let get = |k: &str| env.get(k).cloned();
    let count = parse_count(&get);
    let kept: Vec<(String, String)> = (0..count)
        .filter_map(|i| Some((get(&format!("GIT_CONFIG_KEY_{i}"))?, get(&format!("GIT_CONFIG_VALUE_{i}")).unwrap_or_default())))
        .filter(|(k, _)| !k.eq_ignore_ascii_case(key))
        .collect();
    if kept.len() == count {
        return env.clone();
    }
    let mut out: HashMap<String, String> = env
        .iter()
        .filter(|(k, _)| k.as_str() != COUNT && !k.starts_with("GIT_CONFIG_KEY_") && !k.starts_with("GIT_CONFIG_VALUE_"))
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    for (i, (k, v)) in kept.iter().enumerate() {
        out.insert(format!("GIT_CONFIG_KEY_{i}"), k.clone());
        out.insert(format!("GIT_CONFIG_VALUE_{i}"), v.clone());
    }
    if !kept.is_empty() {
        out.insert(COUNT.to_string(), kept.len().to_string());
    }
    out
}

/// Make `key` have exactly `values`, in order, in the `GIT_CONFIG_*` entries of `env` (an overlay on
/// `process`): its other slots go, the others are renumbered, and the values are appended. For a
/// setting that is a list in git (`credential.helper`, `url.<base>.insteadOf`), where order
/// matters and an empty value clears what came before.
pub fn set_git_config_list(env: &mut HashMap<String, String>, process: impl Fn(&str) -> Option<String>, key: &str, values: &[&str]) {
    // What the process env contributes joins the overlay first, so renumbering sees all of it.
    let count = parse_count(&|k: &str| env.get(k).cloned().or_else(|| process(k)));
    for i in 0..count {
        for prefix in ["GIT_CONFIG_KEY_", "GIT_CONFIG_VALUE_"] {
            let name = format!("{prefix}{i}");
            if !env.contains_key(&name) {
                if let Some(v) = process(&name) {
                    env.insert(name, v);
                }
            }
        }
    }
    if count > 0 && !env.contains_key(COUNT) {
        env.insert(COUNT.to_string(), count.to_string());
    }
    let mut out = without_git_config_key(env, key);
    let at = parse_count(&|k: &str| out.get(k).cloned());
    for (i, v) in values.iter().enumerate() {
        out.insert(format!("GIT_CONFIG_KEY_{}", at + i), key.to_string());
        out.insert(format!("GIT_CONFIG_VALUE_{}", at + i), v.to_string());
    }
    if at + values.len() > 0 {
        out.insert(COUNT.to_string(), (at + values.len()).to_string());
    }
    *env = out;
}

/// Git's own variable for config set from the environment, read next to `GIT_CONFIG_COUNT`: one
/// `'key'='value'` pair per setting, separated by spaces.
const PARAMETERS: &str = "GIT_CONFIG_PARAMETERS";

/// `s` in single quotes the way git writes it: a `'` or `!` inside is closed, escaped and reopened.
fn sh_quote(s: &str) -> String {
    let mut out = String::from("'");
    for c in s.chars() {
        match c {
            '\'' => out.push_str("'\\''"),
            '!' => out.push_str("'\\!'"),
            c => out.push(c),
        }
    }
    out.push('\'');
    out
}

/// Hand the `GIT_CONFIG_*` settings of `env` (an overlay on `process`) to the agent as
/// `GIT_CONFIG_PARAMETERS` instead of `GIT_CONFIG_COUNT`/`_KEY_<n>`/`_VALUE_<n>`.
///
/// For an agent that scrubs every variable whose name holds `KEY`, `TOKEN`, `SECRET` or `PASSWORD`
/// from the shells and tools it starts (DeepSeek Harness does, with no setting to turn it off):
/// `GIT_CONFIG_KEY_<n>` goes while `GIT_CONFIG_COUNT` and `GIT_CONFIG_VALUE_<n>` stay, and git then
/// stops with "missing config key GIT_CONFIG_KEY_0", which also stops `gh-agent` (it asks git for
/// the repository's owner). The name `GIT_CONFIG_PARAMETERS` is not one of those, git reads it the
/// same way, and no setting is lost: this is the same list, in git's other spelling. The count is
/// set to 0 so the agent's own git ignores any slot the process env still has. Nothing is done
/// when there are no settings.
pub fn git_config_as_parameters(env: &mut HashMap<String, String>, process: impl Fn(&str) -> Option<String>) {
    let (count, entries, existing) = {
        let get = |k: &str| env.get(k).cloned().or_else(|| process(k));
        let count = parse_count(&get);
        let entries: Vec<(String, String)> = (0..count)
            .filter_map(|i| Some((get(&format!("GIT_CONFIG_KEY_{i}"))?, get(&format!("GIT_CONFIG_VALUE_{i}")).unwrap_or_default())))
            .collect();
        (count, entries, get(PARAMETERS).filter(|p| !p.trim().is_empty()))
    };
    if count == 0 {
        return;
    }
    let pairs = entries.iter().map(|(k, v)| format!("{}={}", sh_quote(k), sh_quote(v)));
    let params: Vec<String> = existing.into_iter().chain(pairs).collect();
    env.retain(|k, _| !k.starts_with("GIT_CONFIG_KEY_") && !k.starts_with("GIT_CONFIG_VALUE_"));
    env.insert(COUNT.to_string(), "0".to_string());
    env.insert(PARAMETERS.to_string(), params.join(" "));
}

/// `key` from `env`; on Windows, where variable names ignore case, in any casing.
fn env_var(env: &HashMap<String, String>, key: &str, windows: bool) -> Option<String> {
    env.get(key)
        .or_else(|| windows.then(|| env.iter().find(|(k, _)| k.eq_ignore_ascii_case(key)).map(|(_, v)| v)).flatten())
        .cloned()
}

/// The hooks directory for a spawn whose own env is `env` (falling back to
/// `process` for anything it doesn't set), if `gh-agent` has written it.
pub fn hooks_dir_for(env: &HashMap<String, String>, process: impl Fn(&str) -> Option<String>) -> Option<PathBuf> {
    let get = |k: &str| env_var(env, k, cfg!(windows)).or_else(|| process(k));
    let home = get(if cfg!(windows) { "USERPROFILE" } else { "HOME" })
        .filter(|h| !h.is_empty())
        .map(PathBuf::from)
        .or_else(agentmux_common::home::dir)
        .unwrap_or_default();
    let dir = gh_agent_hooks_dir(&get, &home, cfg!(windows));
    is_guard_hooks_dir(&dir).then_some(dir)
}

/// The first gh-agent (major, minor) that can judge a container's push from data (`gh-agent scan-push`).
const SCAN_PUSH_FROM: (u64, u64) = (0, 13);

/// The (major, minor) version a hook gh-agent wrote names in its header line
/// (`# gh-agent publish guard: written by gh-agent 0.13.0; do not edit ...`).
pub fn hooks_written_by(pre_push: &str) -> Option<(u64, u64)> {
    let rest = pre_push.split("written by gh-agent ").nth(1)?;
    let version = rest.split(|c: char| c == ';' || c.is_whitespace()).next()?;
    let mut parts = version.split('.').map(|p| p.chars().take_while(char::is_ascii_digit).collect::<String>().parse::<u64>().ok());
    Some((parts.next()??, parts.next()??))
}

/// Whether the hooks in `dir` are gh-agent's guard, written by a gh-agent that can judge a container's push.
pub fn scan_ready_in(dir: &Path) -> bool {
    let Ok(pre_push) = std::fs::read_to_string(dir.join("pre-push")) else { return false };
    pre_push.contains(MARKER) && hooks_written_by(&pre_push).is_some_and(|v| v >= SCAN_PUSH_FROM)
}

/// Whether this machine has a publish guard that can judge a container agent's push: gh-agent's own hooks
/// directory is in place and was written by a gh-agent new enough for it. Read from that directory, not from
/// whatever program is called `gh-agent` on the path, and with no program run.
pub fn container_scan_ready() -> bool {
    hooks_dir_for(&HashMap::new(), |k| std::env::var(k).ok()).is_some_and(|dir| scan_ready_in(&dir))
}

/// Point `core.hooksPath` at `hooks_dir` in `env`, an overlay on `process`.
pub fn apply_publish_guard_in(env: &mut HashMap<String, String>, hooks_dir: &Path, process: impl Fn(&str) -> Option<String>) {
    let entries = git_config_entries(|k| env.get(k).cloned().or_else(|| process(k)), HOOKS_PATH_KEY, &hooks_dir.to_string_lossy());
    env.extend(entries);
}

/// [`apply_publish_guard_in`] with the hooks directory this spawn's env and
/// this host give. Not called under test (see `gh_guard::apply_gh_guard`), so
/// tests never read the host's real hooks.
#[cfg_attr(test, allow(dead_code))]
pub fn apply_publish_guard(env: &mut HashMap<String, String>) {
    let process = |k: &str| std::env::var(k).ok();
    match hooks_dir_for(env, process) {
        Some(dir) => apply_publish_guard_in(env, &dir, process),
        None => {
            static WARN: Once = Once::new();
            WARN.call_once(|| {
                tracing::debug!(
                    "publish guard not active: no hooks directory from gh-agent was found, so agents' pushes are not scanned \
                     (agents' GitHub access is set up by the AgentMux GitHub connection or by gh-agent)"
                );
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_version_in_a_hook_header_is_read() {
        let hook = |v: &str| format!("#!/bin/sh\n# gh-agent publish guard: written by gh-agent {v}; do not edit (gh-agent hooks-path rewrites it)\n");
        assert_eq!(hooks_written_by(&hook("0.13.0")), Some((0, 13)));
        assert_eq!(hooks_written_by(&hook("0.12.5")), Some((0, 12)));
        assert_eq!(hooks_written_by(&hook("1.0.0-beta.1")), Some((1, 0)));
        assert_eq!(hooks_written_by("#!/bin/sh\nexit 0\n"), None);
        assert_eq!(hooks_written_by(&hook("x.y")), None);
    }

    #[test]
    fn a_container_scan_needs_gh_agents_own_hooks_from_a_gh_agent_that_can_judge_a_push() {
        let dir = std::env::temp_dir().join(format!("scan-ready-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let write = |text: &str| std::fs::write(dir.join("pre-push"), text).unwrap();
        assert!(!scan_ready_in(&dir.join("missing")), "no hooks directory");
        write("#!/bin/sh\n# gh-agent publish guard: written by gh-agent 0.12.5; x\n");
        assert!(!scan_ready_in(&dir), "a gh-agent older than the scan");
        write("#!/bin/sh\n# gh-agent publish guard: written by gh-agent 0.13.0; x\n");
        assert!(scan_ready_in(&dir));
        write("#!/bin/sh\n# another tool: written by gh-agent 0.13.0; x\n");
        assert!(!scan_ready_in(&dir), "not the guard's own hook");
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn env(pairs: &[(&str, &str)]) -> HashMap<String, String> {
        pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
    }

    fn no_process(_: &str) -> Option<String> {
        None
    }

    fn guard_dir() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("pre-push"), format!("#!/bin/sh\n# {MARKER}: test\n")).unwrap();
        dir
    }

    #[test]
    fn git_config_moves_to_parameters_for_an_agent_that_scrubs_key_names() {
        let mut e = env(&[
            (COUNT, "2"),
            ("GIT_CONFIG_KEY_0", "core.hooksPath"),
            ("GIT_CONFIG_VALUE_0", "C:\\Users\\a b\\gh-agent-hooks"),
            ("GIT_CONFIG_KEY_1", "safe.directory"),
            ("GIT_CONFIG_VALUE_1", "*"),
            ("PATH", "/bin"),
        ]);
        git_config_as_parameters(&mut e, no_process);
        assert_eq!(e[PARAMETERS], r"'core.hooksPath'='C:\Users\a b\gh-agent-hooks' 'safe.directory'='*'");
        assert_eq!(e[COUNT], "0");
        assert!(!e.keys().any(|k| k.starts_with("GIT_CONFIG_KEY_") || k.starts_with("GIT_CONFIG_VALUE_")));
        assert_eq!(e["PATH"], "/bin");
        // Neither name that stays is one the agent's scrub removes.
        let scrubbed = |k: &str| ["KEY", "PASSWORD", "SECRET", "TOKEN"].iter().any(|w| k.to_uppercase().contains(w));
        assert!(!scrubbed(PARAMETERS) && !scrubbed(COUNT));
    }

    #[test]
    fn parameters_quote_what_git_would_and_keep_what_was_there() {
        assert_eq!(sh_quote("it's"), r"'it'\''s'");
        assert_eq!(sh_quote("a!b"), r"'a'\!'b'");
        let mut e = env(&[(PARAMETERS, "'user.name'='x'")]);
        let process = |k: &str| match k {
            COUNT => Some("1".to_string()),
            "GIT_CONFIG_KEY_0" => Some("core.hooksPath".to_string()),
            "GIT_CONFIG_VALUE_0" => Some("/h".to_string()),
            _ => None,
        };
        git_config_as_parameters(&mut e, process);
        // The process env's slot joins, after the parameters already set.
        assert_eq!(e[PARAMETERS], "'user.name'='x' 'core.hooksPath'='/h'");
        assert_eq!(e[COUNT], "0");
    }

    #[test]
    fn no_git_config_means_nothing_changes() {
        let mut e = env(&[("PATH", "/bin")]);
        git_config_as_parameters(&mut e, no_process);
        assert_eq!(e, env(&[("PATH", "/bin")]));
    }

    #[test]
    fn hooks_dir_follows_gh_agent() {
        let home = Path::new("/home/a");
        let none = |_: &str| None;
        assert_eq!(gh_agent_hooks_dir(none, home, false), PathBuf::from("/home/a/.local/share/gh-agent/hooks"));
        assert_eq!(
            gh_agent_hooks_dir(|k| (k == "XDG_DATA_HOME").then(|| "/x".to_string()), home, false),
            PathBuf::from("/x/gh-agent/hooks")
        );
        assert_eq!(
            gh_agent_hooks_dir(|k| (k == "LOCALAPPDATA").then(|| "C:/L".to_string()), home, true),
            PathBuf::from("C:/L/gh-agent-hooks")
        );
        assert_eq!(gh_agent_hooks_dir(none, home, true), PathBuf::from("/home/a/AppData/Local/gh-agent-hooks"));
        assert_eq!(
            gh_agent_hooks_dir(|k| (k == "GH_AGENT_HOOKS_DIR").then(|| "/o".to_string()), home, true),
            PathBuf::from("/o")
        );
    }

    #[test]
    fn the_agents_own_env_decides_where_the_hooks_are() {
        let dir = guard_dir();
        let agent = env(&[("GH_AGENT_HOOKS_DIR", &dir.path().to_string_lossy())]);
        assert_eq!(hooks_dir_for(&agent, no_process).as_deref(), Some(dir.path()));
        // the process env is the fallback
        let p = dir.path().to_string_lossy().into_owned();
        assert_eq!(hooks_dir_for(&HashMap::new(), |k| (k == "GH_AGENT_HOOKS_DIR").then(|| p.clone())).as_deref(), Some(dir.path()));
        // not written yet, or written by something else: nothing
        let empty = tempfile::tempdir().unwrap();
        let agent = env(&[("GH_AGENT_HOOKS_DIR", &empty.path().to_string_lossy())]);
        assert_eq!(hooks_dir_for(&agent, no_process), None);
        std::fs::write(empty.path().join("pre-push"), "#!/bin/sh\n# someone else's hook\n").unwrap();
        assert_eq!(hooks_dir_for(&agent, no_process), None);
    }

    #[test]
    fn windows_variable_names_match_in_any_casing() {
        let e = env(&[("Gh_Agent_Hooks_Dir", "/h")]);
        assert_eq!(env_var(&e, "GH_AGENT_HOOKS_DIR", true).as_deref(), Some("/h"));
        assert_eq!(env_var(&e, "GH_AGENT_HOOKS_DIR", false), None);
    }

    #[test]
    fn sets_core_hooks_path_through_the_environment() {
        let dir = guard_dir();
        let mut e = env(&[("AGENTMUX_AGENT_ID", "AgentY")]);
        apply_publish_guard_in(&mut e, dir.path(), no_process);
        assert_eq!(e[COUNT], "1");
        assert_eq!(e["GIT_CONFIG_KEY_0"], HOOKS_PATH_KEY);
        assert_eq!(PathBuf::from(&e["GIT_CONFIG_VALUE_0"]), dir.path());
    }

    #[test]
    fn appends_after_entries_already_there_and_replaces_its_own() {
        let dir = guard_dir();
        let mut e = env(&[(COUNT, "1"), ("GIT_CONFIG_KEY_0", "user.name"), ("GIT_CONFIG_VALUE_0", "x")]);
        apply_publish_guard_in(&mut e, dir.path(), no_process);
        assert_eq!(e[COUNT], "2");
        assert_eq!(e["GIT_CONFIG_KEY_0"], "user.name");
        assert_eq!(e["GIT_CONFIG_KEY_1"], HOOKS_PATH_KEY);
        // applied again (a persisted cmd:env carrying an old value): same slot, no growth
        e.insert("GIT_CONFIG_VALUE_1".into(), "/somewhere/else".into());
        apply_publish_guard_in(&mut e, dir.path(), no_process);
        assert_eq!(e[COUNT], "2");
        assert_eq!(PathBuf::from(&e["GIT_CONFIG_VALUE_1"]), dir.path());
    }

    #[test]
    fn a_hooks_path_entry_from_elsewhere_is_replaced_not_kept() {
        let dir = guard_dir();
        let mut e = env(&[(COUNT, "1"), ("GIT_CONFIG_KEY_0", "core.hookspath"), ("GIT_CONFIG_VALUE_0", "/dev/null")]);
        apply_publish_guard_in(&mut e, dir.path(), no_process);
        assert_eq!(e[COUNT], "1");
        assert_eq!(PathBuf::from(&e["GIT_CONFIG_VALUE_0"]), dir.path());
    }

    #[test]
    fn builds_on_entries_the_process_env_already_has() {
        let dir = guard_dir();
        let mut e = HashMap::new();
        let process = |k: &str| match k {
            "GIT_CONFIG_COUNT" => Some("2".to_string()),
            "GIT_CONFIG_KEY_1" => Some("core.hooksPath".to_string()),
            _ => None,
        };
        apply_publish_guard_in(&mut e, dir.path(), process);
        assert_eq!(e[COUNT], "2", "reuses the process env's own hooksPath slot");
        assert_eq!(PathBuf::from(&e["GIT_CONFIG_VALUE_1"]), dir.path());
        assert!(!e.contains_key("GIT_CONFIG_KEY_0"), "the other inherited slot is left alone");
    }

    #[test]
    fn every_hooks_path_slot_gets_the_guard_because_git_uses_the_last() {
        let dir = guard_dir();
        let mut e = env(&[
            (COUNT, "3"),
            ("GIT_CONFIG_KEY_0", "core.hooksPath"),
            ("GIT_CONFIG_VALUE_0", "/old"),
            ("GIT_CONFIG_KEY_1", "user.name"),
            ("GIT_CONFIG_VALUE_1", "x"),
            ("GIT_CONFIG_KEY_2", "CORE.HOOKSPATH"),
            ("GIT_CONFIG_VALUE_2", "/dev/null"),
        ]);
        apply_publish_guard_in(&mut e, dir.path(), no_process);
        assert_eq!(e[COUNT], "3");
        assert_eq!(PathBuf::from(&e["GIT_CONFIG_VALUE_0"]), dir.path());
        assert_eq!(PathBuf::from(&e["GIT_CONFIG_VALUE_2"]), dir.path());
        assert_eq!(e["GIT_CONFIG_VALUE_1"], "x");
    }

    #[test]
    fn a_container_keeps_its_other_git_settings_but_not_the_host_hooks_path() {
        let e = env(&[
            (COUNT, "3"),
            ("GIT_CONFIG_KEY_0", "url.x.insteadOf"),
            ("GIT_CONFIG_VALUE_0", "y"),
            ("GIT_CONFIG_KEY_1", "core.hooksPath"),
            ("GIT_CONFIG_VALUE_1", "/host/hooks"),
            ("GIT_CONFIG_KEY_2", "http.sslCAInfo"),
            ("GIT_CONFIG_VALUE_2", "/ca.pem"),
            ("OTHER", "kept"),
        ]);
        let out = without_hooks_path(&e);
        assert_eq!(out[COUNT], "2");
        assert_eq!(out["GIT_CONFIG_KEY_0"], "url.x.insteadOf");
        assert_eq!(out["GIT_CONFIG_KEY_1"], "http.sslCAInfo");
        assert_eq!(out["GIT_CONFIG_VALUE_1"], "/ca.pem");
        assert!(!out.contains_key("GIT_CONFIG_KEY_2"));
        assert_eq!(out["OTHER"], "kept");
        let only = env(&[(COUNT, "1"), ("GIT_CONFIG_KEY_0", "core.hooksPath"), ("GIT_CONFIG_VALUE_0", "/h")]);
        assert!(without_hooks_path(&only).is_empty(), "nothing left: no count either");
        let untouched = env(&[("A", "b")]);
        assert_eq!(without_hooks_path(&untouched), untouched);
    }

    #[test]
    fn a_list_setting_is_replaced_in_order_and_the_others_kept() {
        let mut e = env(&[
            (COUNT, "3"),
            ("GIT_CONFIG_KEY_0", "credential.https://github.com.helper"),
            ("GIT_CONFIG_VALUE_0", "old"),
            ("GIT_CONFIG_KEY_1", "user.name"),
            ("GIT_CONFIG_VALUE_1", "x"),
            ("GIT_CONFIG_KEY_2", "Credential.https://github.com.Helper"),
            ("GIT_CONFIG_VALUE_2", "older"),
        ]);
        set_git_config_list(&mut e, no_process, "credential.https://github.com.helper", &["", "!agentmux-bashwrap git-credential"]);
        assert_eq!(e[COUNT], "3");
        assert_eq!((e["GIT_CONFIG_KEY_0"].as_str(), e["GIT_CONFIG_VALUE_0"].as_str()), ("user.name", "x"));
        assert_eq!((e["GIT_CONFIG_KEY_1"].as_str(), e["GIT_CONFIG_VALUE_1"].as_str()), ("credential.https://github.com.helper", ""));
        assert_eq!(e["GIT_CONFIG_VALUE_2"], "!agentmux-bashwrap git-credential");
        // Again: same result, no growth.
        let before = e.clone();
        set_git_config_list(&mut e, no_process, "credential.https://github.com.helper", &["", "!agentmux-bashwrap git-credential"]);
        assert_eq!(e, before);
        // No values: the setting is gone.
        set_git_config_list(&mut e, no_process, "credential.https://github.com.helper", &[]);
        assert_eq!(e[COUNT], "1");
        assert_eq!(e["GIT_CONFIG_KEY_0"], "user.name");
        assert!(!e.contains_key("GIT_CONFIG_KEY_1"));
    }

    #[test]
    fn a_list_setting_builds_on_the_process_envs_entries() {
        let mut e = HashMap::new();
        let process = |k: &str| match k {
            "GIT_CONFIG_COUNT" => Some("1".to_string()),
            "GIT_CONFIG_KEY_0" => Some("user.name".to_string()),
            "GIT_CONFIG_VALUE_0" => Some("y".to_string()),
            _ => None,
        };
        set_git_config_list(&mut e, process, "core.x", &["1"]);
        assert_eq!(e[COUNT], "2");
        assert_eq!((e["GIT_CONFIG_KEY_0"].as_str(), e["GIT_CONFIG_VALUE_0"].as_str()), ("user.name", "y"));
        assert_eq!((e["GIT_CONFIG_KEY_1"].as_str(), e["GIT_CONFIG_VALUE_1"].as_str()), ("core.x", "1"));
    }

    #[test]
    fn an_absurd_count_is_not_trusted_or_looped_over() {
        let dir = guard_dir();
        let mut e = env(&[(COUNT, "999999999999")]);
        apply_publish_guard_in(&mut e, dir.path(), no_process);
        assert_eq!(e[COUNT], "1");
        assert_eq!(e["GIT_CONFIG_KEY_0"], HOOKS_PATH_KEY);
    }

    #[test]
    fn entries_for_a_pty_spawn_keep_the_slots_its_env_already_uses() {
        // what a PTY's CommandBuilder already holds from cmd:env
        let existing = env(&[(COUNT, "1"), ("GIT_CONFIG_KEY_0", "url.x.insteadOf"), ("GIT_CONFIG_VALUE_0", "y")]);
        let pairs = git_config_entries(|k| existing.get(k).cloned(), HOOKS_PATH_KEY, "/h");
        assert!(pairs.contains(&("GIT_CONFIG_KEY_1".to_string(), HOOKS_PATH_KEY.to_string())));
        assert!(pairs.contains(&("GIT_CONFIG_VALUE_1".to_string(), "/h".to_string())));
        assert!(pairs.contains(&(COUNT.to_string(), "2".to_string())));
    }
}
