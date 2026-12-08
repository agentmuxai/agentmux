// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The git settings that name a program, taken from the environment for a host agent in a folder a container
//! agent can write.
//!
//! In such a folder (`mcp_folder_rule`) the folder's own `.git/config` is not the person's: a container agent
//! can write it, and a plain `git status` by the host agent runs what it names. Git reads configuration from the
//! environment (`GIT_CONFIG_COUNT`, `GIT_CONFIG_KEY_<n>`, `GIT_CONFIG_VALUE_<n>`) after every file, so the
//! settings below are given there, by the same entries as `core.hooksPath` (`publish_guard`), with a value that
//! runs nothing of the folder's. For the settings a person chooses for themselves (their ssh command, their
//! signing programs, their editors) the value is the one git gives from the person's system and global
//! configuration alone, and the neutral value is used only when neither sets one: the folder's value is never
//! used. Every other agent's git is left as it is.
//!
//! What is set, checked against git 2.52 (a value is read the last one wins, except `core.gitProxy`, where the
//! first wins, so that one is set by its own variable):
//!
//! - `core.sshCommand` (`ssh`), `core.editor` and `sequence.editor` (`true`), `gpg.program` and
//!   `gpg.openpgp.program` (`gpg`), `gpg.ssh.program` (`ssh-keygen`), `gpg.x509.program` (`gpgsm`), `gpg.ssh.defaultKeyCommand` (`true`): the person's
//!   own value, else the one in brackets;
//! - `core.fsmonitor` `false`, `core.pager` `cat`, `pager.<command>` `false` for every git command (a pager the
//!   folder names for one command, such as `pager.log`, takes precedence over `core.pager`), `core.askPass` empty (no program asked, no fallback to
//!   `SSH_ASKPASS`);
//! - `protocol.ext.allow` `never`: the folder's remote cannot name a command (`ext::`) to run;
//! - `credential.helper` empty, first of the entries, which clears every helper the files named, so the helpers the
//!   environment lists after it (the GitHub broker's, under `credential.<url>.helper`) are the only ones; a
//!   `credential.helper` the environment itself lists is left;
//! - `GIT_PROXY_COMMAND` empty (no proxy command), unless the environment already has a value;
//! - `diff.external` the directory's `_diff`, which draws the patch with git's own diff: no program the folder names
//!   runs for a diff, and `git diff` still shows its patch;
//! - `core.hooksPath` the directory of [`shared_folder_hooks`]: the one `pre-push` hook of the publish guard and the
//!   Git LFS check, and none of the repository's own hooks;
//! - `attr.tree` the empty tree: the `.gitattributes` files in the folder's tree are not read, so no `filter`, `diff`
//!   or `merge` driver they name is run;
//! - `core.attributesFile` the null device: the attributes file the folder's configuration names is not read. This
//!   also means the person's own global attributes file is not read by a host agent in such a folder.
//!
//! The settings cover the attributes in the folder's tree and the attributes file the configuration names. Attributes
//! kept inside the repository's own `.git` directory are protected with that directory. It is given always: `attr.tree` is git 2.43 and later, and an older
//!   git ignores the key, so there (or when the version cannot be read) one warning is logged and the folder's
//!   attributes are still read. Tested on git 2.52.
//!
//! A WSL shell of such an agent gets the same settings through `WSLENV` ([`wsl_entries`]): the person's own values
//! are read from the distro's own system and global configuration, never from Windows, and nothing else of the
//! Windows environment's `GIT_CONFIG_*` list (the publish guard's hooks path is a Windows path) crosses. An SSH
//! shell gets none: the shared folder is on this machine, and a remote host's git does not read it.

use std::collections::HashMap;
use std::path::Path;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use agentmux_common::win32::NoWindow;

use crate::backend::shared_folder_hooks;
use crate::backend::publish_guard::{declared_count, git_config_entries, git_config_has_value, git_config_prepend, git_config_slots, HOOKS_PATH_KEY, MAX_CARRIED, MAX_ENTRIES};

/// The settings that name a program, and the value that runs none of the folder's.
const SETTINGS: &[(&str, &str)] = &[
    ("core.fsmonitor", "false"),
    ("core.sshCommand", "ssh"),
    ("core.pager", "cat"),
    ("core.editor", "true"),
    ("sequence.editor", "true"),
    ("core.askPass", ""),
    ("gpg.program", "gpg"),
    ("gpg.openpgp.program", "gpg"),
    ("gpg.ssh.program", "ssh-keygen"),
    ("gpg.x509.program", "gpgsm"),
    ("gpg.ssh.defaultKeyCommand", "true"),
    ("protocol.ext.allow", "never"),
];
/// The first git that reads `attr.tree`.
const ATTR_TREE_FROM: (u32, u32) = (2, 43);
/// The empty tree: `attr.tree` of it means no attributes from the folder.
const EMPTY_TREE: &str = "4b825dc642cb6eb9a060e54bf8d69288fbee4904";
/// What a distro's git is told to read hooks from when the real directory cannot be named there: no such directory,
/// so no hook runs.
const NO_HOOKS: &str = "/dev/null";

/// The settings of [`entries_with`] beyond the list of programs: the hooks directory, and whether `attr.tree` is set.
#[derive(Debug, Clone, Default)]
pub struct Neutral {
    /// The value of `core.hooksPath`; none leaves it as the environment has it.
    pub hooks_path: Option<String>,
    /// Whether `attr.tree` is set to the empty tree (the git there reads it).
    pub attr_tree: bool,
}

/// The first two numbers of `git --version` output (`git version 2.52.0.windows.1`).
pub fn parse_git_version(text: &str) -> Option<(u32, u32)> {
    let rest = text.trim().strip_prefix("git version ")?;
    let mut parts = rest.split('.').map(|p| p.chars().take_while(char::is_ascii_digit).collect::<String>().parse::<u32>().ok());
    Some((parts.next()??, parts.next()??))
}

/// Whether a git of `version` reads `attr.tree`; when it does not (or is not known), one warning for `place`.
fn attr_tree_for(version: Option<(u32, u32)>, place: &str) -> bool {
    if version.is_some_and(|v| v >= ATTR_TREE_FROM) {
        return true;
    }
    static SAID: Mutex<Option<std::collections::HashSet<String>>> = Mutex::new(None);
    if SAID.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_with(Default::default).insert(place.to_string()) {
        tracing::warn!(?version, place, "git program settings: this git does not read attr.tree (2.43 and later), so the folder's attributes are still read; the other settings are given");
    }
    false
}

/// The version of the git on this machine, read once.
fn local_git_version() -> Option<(u32, u32)> {
    static VERSION: std::sync::OnceLock<Option<(u32, u32)>> = std::sync::OnceLock::new();
    *VERSION.get_or_init(|| {
        let mut cmd = std::process::Command::new("git");
        cmd.arg("--version");
        cmd.no_window();
        crate::backend::pane_env::sanitize_external_std_command(&mut cmd);
        cmd.output().ok().and_then(|out| parse_git_version(&String::from_utf8_lossy(&out.stdout)))
    })
}

/// The directory `gh-agent` wrote its hooks to, as `env` and this process name it, if it is there.
fn guard_hooks_dir(env: &HashMap<String, String>) -> Option<std::path::PathBuf> {
    crate::backend::publish_guard::hooks_dir_for(env, |k| std::env::var(k).ok())
}

/// [`Neutral`] for git on this machine, where the publish guard is looked for in `env`.
pub fn neutral_here(env: &HashMap<String, String>) -> Neutral {
    let dir = shared_folder_hooks::dir_in(&crate::backend::gh_guard::guard_config_home(), guard_hooks_dir(env).as_deref(), false);
    attr_tree_for(local_git_version(), "this machine");
    Neutral { hooks_path: Some(dir.to_string_lossy().into_owned()), attr_tree: true }
}

/// The settings for git on this machine on top of the entries `get` sees, for a shell whose environment is `env`.
pub fn entries_here(get: impl Fn(&str) -> Option<String>, env: &HashMap<String, String>) -> Vec<(String, String)> {
    entries_with(get, &persons_values(), &neutral_here(env))
}
/// The commands of git 2.52 (`git --list-cmds=builtins`): `pager.<command>` is `false` for each, since a folder's own
/// `pager.<command>` is read before `core.pager` and `GIT_PAGER`.
const PAGED_COMMANDS: &[&str] = &[
    "add", "am", "annotate", "apply", "archive", "backfill", "bisect", "blame", "branch", "bugreport", "bundle",
    "cat-file", "check-attr", "check-ignore", "check-mailmap", "check-ref-format", "checkout",
    "checkout--worker", "checkout-index", "cherry", "cherry-pick", "clean", "clone", "column", "commit",
    "commit-graph", "commit-tree", "config", "count-objects", "credential", "credential-cache",
    "credential-cache--daemon", "credential-store", "describe", "diagnose", "diff", "diff-files", "diff-index",
    "diff-pairs", "diff-tree", "difftool", "fast-export", "fast-import", "fetch", "fetch-pack", "fmt-merge-msg",
    "for-each-ref", "for-each-repo", "format-patch", "fsck", "fsck-objects", "fsmonitor--daemon", "gc",
    "get-tar-commit-id", "grep", "hash-object", "help", "hook", "index-pack", "init", "init-db",
    "interpret-trailers", "last-modified", "log", "ls-files", "ls-remote", "ls-tree", "mailinfo", "mailsplit",
    "maintenance", "merge", "merge-base", "merge-file", "merge-index", "merge-ours", "merge-recursive",
    "merge-recursive-ours", "merge-recursive-theirs", "merge-subtree", "merge-tree", "mktag", "mktree",
    "multi-pack-index", "mv", "name-rev", "notes", "pack-objects", "pack-redundant", "pack-refs", "patch-id",
    "pickaxe", "prune", "prune-packed", "pull", "push", "range-diff", "read-tree", "rebase", "receive-pack",
    "reflog", "refs", "remote", "remote-ext", "remote-fd", "repack", "replace", "replay", "repo", "rerere",
    "reset", "restore", "rev-list", "rev-parse", "revert", "rm", "send-pack", "shortlog", "show", "show-branch",
    "show-index", "show-ref", "sparse-checkout", "stage", "stash", "status", "stripspace", "submodule--helper",
    "survey", "switch", "symbolic-ref", "tag", "unpack-file", "unpack-objects", "update-index", "update-ref",
    "update-server-info", "upload-archive", "upload-archive--writer", "upload-pack", "var", "verify-commit",
    "verify-pack", "verify-tag", "version", "whatchanged", "worktree", "write-tree"
];
/// The settings of [`SETTINGS`] a person chooses for themselves: their own value, from the system and global
/// configuration, is kept.
const PERSONS: &[&str] = &["core.sshCommand", "core.editor", "sequence.editor", "gpg.program", "gpg.openpgp.program", "gpg.ssh.program", "gpg.x509.program", "gpg.ssh.defaultKeyCommand"];
/// The names of [`PERSONS`] as git matches them (section and name in lower case).
const PERSONS_PATTERN: &str = r"^(core\.sshcommand|core\.editor|sequence\.editor|gpg\.program|gpg\.(openpgp|ssh|x509)\.program|gpg\.ssh\.defaultkeycommand)$";
/// The key under which [`persons_values`] holds the OpenPGP program git uses: `gpg.program` is the legacy name of
/// `gpg.openpgp.program`, so the one set last, of the two, is the person's.
const OPENPGP_EFFECTIVE: &str = "gpg.(openpgp)";
/// How long what was read from the person's configuration is kept.
const PERSONS_KEPT: Duration = Duration::from_secs(30);
const CREDENTIAL_HELPER: &str = "credential.helper";
/// Git reads this variable before `core.gitProxy`, and the first `core.gitProxy` it finds wins, so the
/// environment has to name it for the folder's not to be used.
const PROXY_COMMAND: &str = "GIT_PROXY_COMMAND";

/// The meta key of a shell pane of such an agent that says its git is given [`entries_over`].
pub const META_KEY_PTYSHELL_GIT_PROGRAM_SETTINGS: &str = "pty:git-program-settings";

/// The person's own value (lower-cased name to value) for each of [`PERSONS`] that their system or global git
/// configuration sets, read outside any repository: what git gives with no folder's configuration. Kept for a
/// short while, so a start of several agents asks git once.
pub fn persons_values() -> HashMap<String, String> {
    static KEPT: Mutex<Option<(Instant, HashMap<String, String>)>> = Mutex::new(None);
    let mut kept = KEPT.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((at, values)) = kept.as_ref() {
        if at.elapsed() < PERSONS_KEPT {
            return values.clone();
        }
    }
    let values = read_persons(None);
    *kept = Some((Instant::now(), values.clone()));
    values
}

/// [`persons_values`] read now; `home` names the person's home folder when it is not this process's.
fn read_persons(home: Option<&Path>) -> HashMap<String, String> {
    let mut cmd = std::process::Command::new("git");
    cmd.args(["config", "--show-scope", "--get-regexp", PERSONS_PATTERN]);
    cmd.current_dir(home.map_or_else(std::env::temp_dir, Path::to_path_buf)).env_remove("GIT_DIR").env_remove("GIT_WORK_TREE");
    if let Some(home) = home {
        cmd.env("HOME", home).env("USERPROFILE", home);
    }
    cmd.no_window();
    crate::backend::pane_env::sanitize_external_std_command(&mut cmd);
    match cmd.output() {
        Ok(out) if out.status.success() => parse_scoped(&String::from_utf8_lossy(&out.stdout)),
        _ => HashMap::new(),
    }
}

/// The values of `git config --show-scope --get-regexp` lines (`<scope>\t<name> <value>`) that the system or the
/// global configuration gave, the later one over the earlier.
fn parse_scoped(output: &str) -> HashMap<String, String> {
    let mut out = HashMap::new();
    for line in output.lines() {
        let Some((scope, rest)) = line.split_once('\t') else { continue };
        if scope != "system" && scope != "global" {
            continue;
        }
        let (name, value) = rest.split_once(' ').unwrap_or((rest, ""));
        let (name, value) = (name.to_ascii_lowercase(), value.trim_end_matches('\r').to_string());
        if name == "gpg.program" || name == "gpg.openpgp.program" {
            out.insert(OPENPGP_EFFECTIVE.to_string(), value.clone());
        }
        out.insert(name, value);
    }
    out
}

/// The `GIT_CONFIG_*` list `get` carries cut to what leaves room for the settings added beside it, as the
/// variables that replace it; none when it already fits. What is kept: the first entries, and the last
/// `core.hooksPath` wherever it is (the publish guard), in their order.
fn cut_to_fit(get: &impl Fn(&str) -> Option<String>) -> Vec<(String, String)> {
    let declared = declared_count(get);
    // A list at `MAX_ENTRIES` that the publish guard's hooks path was appended to is one past it: it is cut, not read as
    // none (which would reset the guard with it). Only a count past twice that is read as none.
    if declared > 2 * MAX_ENTRIES {
        tracing::warn!(declared, "git program settings: the GIT_CONFIG count is more than any list has; read as none");
        return git_config_slots(&[]);
    }
    if declared <= MAX_CARRIED {
        return Vec::new();
    }
    let all: Vec<(String, String)> =
        (0..declared).filter_map(|i| Some((get(&format!("GIT_CONFIG_KEY_{i}"))?, get(&format!("GIT_CONFIG_VALUE_{i}")).unwrap_or_default()))).collect();
    let guard = all.iter().rposition(|(k, _)| k.eq_ignore_ascii_case(HOOKS_PATH_KEY));
    let mut kept: Vec<(String, String)> = Vec::new();
    for (i, entry) in all.iter().enumerate() {
        let is_guard = guard == Some(i);
        let others_left = MAX_CARRIED - usize::from(guard.is_some()) - kept.iter().filter(|(k, _)| !k.eq_ignore_ascii_case(HOOKS_PATH_KEY)).count();
        let is_hooks = entry.0.eq_ignore_ascii_case(HOOKS_PATH_KEY);
        if is_guard || (!is_hooks && others_left > 0) {
            kept.push(entry.clone());
        }
    }
    tracing::warn!(declared, kept = kept.len(), "git program settings: the environment carries more GIT_CONFIG entries than fit beside them; the first ones and the hooks path are kept");
    git_config_slots(&kept)
}

/// The variables that give git the settings above, on top of the entries `get` already sees; `own` is
/// [`persons_values`].
pub fn entries_over(get: impl Fn(&str) -> Option<String>, own: &HashMap<String, String>) -> Vec<(String, String)> {
    entries_with(get, own, &Neutral::default())
}

/// [`entries_over`] with the hooks directory and `attr.tree` of `neutral`.
pub fn entries_with(get: impl Fn(&str) -> Option<String>, own: &HashMap<String, String>, neutral: &Neutral) -> Vec<(String, String)> {
    // What the environment carries is kept, up to what leaves room for ours: a list longer than
    // `MAX_CARRIED` is cut to its first entries and the last `core.hooksPath` (and said so), never the
    // settings below left out. A count no list can have (past twice `MAX_ENTRIES`) is read as none, as everywhere else.
    let carried: HashMap<String, String> = cut_to_fit(&get).into_iter().collect();
    let get = |name: &str| carried.get(name).cloned().or_else(|| get(name));
    let mut out: HashMap<String, String> = carried.clone();
    if !git_config_has_value(&get, CREDENTIAL_HELPER, "") {
        out.extend(git_config_prepend(&get, CREDENTIAL_HELPER, ""));
    }
    let mut set = |out: &mut HashMap<String, String>, key: &str, value: &str| {
        let entries = git_config_entries(|name| out.get(name).cloned().or_else(|| get(name)), key, value);
        out.extend(entries);
    };
    for (key, value) in SETTINGS {
        let lookup = if matches!(*key, "gpg.program" | "gpg.openpgp.program") { OPENPGP_EFFECTIVE.to_string() } else { key.to_ascii_lowercase() };
        let kept = PERSONS.contains(key).then(|| own.get(&lookup)).flatten();
        set(&mut out, key, kept.map_or(*value, String::as_str));
    }
    for command in PAGED_COMMANDS {
        set(&mut out, &format!("pager.{command}"), "false");
    }
    if let Some(hooks) = &neutral.hooks_path {
        set(&mut out, HOOKS_PATH_KEY, hooks);
        set(&mut out, "diff.external", &shared_folder_hooks::diff_command(hooks));
    }
    if neutral.attr_tree {
        set(&mut out, "attr.tree", EMPTY_TREE);
        set(&mut out, "core.attributesFile", NO_HOOKS);
    }
    if get(PROXY_COMMAND).is_none() {
        out.insert(PROXY_COMMAND.to_string(), String::new());
    }
    out.into_iter().collect()
}

/// The spawn environment of an agent whose pane has `block_meta`: given the settings when it is a host agent in a
/// folder the rule holds for, and left as it is otherwise.
pub fn apply_for_spawn(env: &mut HashMap<String, String>, block_meta: &crate::backend::obj::MetaMapType) {
    apply_for_spawn_in(env, block_meta, None);
}

/// [`apply_for_spawn`] for a command that runs in the WSL distro `distro` (`None`: on this machine). For a distro the
/// environment carries [`wsl_entries`] and none of the `GIT_CONFIG_*` list or proxy command the caller named, and
/// [`wsl_keys`] names what has to be listed in `WSLENV` for it to cross. Whether the settings were given: false for a
/// folder the rule does not hold for, where `env` is left as it is.
pub fn apply_for_spawn_in(env: &mut HashMap<String, String>, block_meta: &crate::backend::obj::MetaMapType, distro: Option<&str>) -> bool {
    if crate::backend::mcp_folder_rule::folder_of(block_meta).is_none() {
        return false;
    }
    match distro {
        None => {
            let entries = entries_here(|k| env.get(k).cloned().or_else(|| std::env::var(k).ok()), env);
            env.extend(entries);
        }
        Some(distro) => {
            env.retain(|k, _| !is_git_config_variable(k));
            env.extend(wsl_entries(distro));
        }
    }
    true
}

/// Whether `name` is one of the variables [`entries_over`] writes.
fn is_git_config_variable(name: &str) -> bool {
    name == PROXY_COMMAND || name == "GIT_CONFIG_COUNT" || name.starts_with("GIT_CONFIG_KEY_") || name.starts_with("GIT_CONFIG_VALUE_")
}

/// The names in `env` that a WSL shell needs in `WSLENV` to be given [`wsl_entries`].
pub fn wsl_keys(env: &HashMap<String, String>) -> Vec<String> {
    env.keys().filter(|k| is_git_config_variable(k)).cloned().collect()
}

/// The settings for a shell in the WSL distro `distro`: [`entries_for_wsl`] over what the distro's own system and
/// global git configuration gives, with the hooks directory as the distro names it and `attr.tree` when its git reads it.
pub fn wsl_entries(distro: &str) -> Vec<(String, String)> {
    let facts = facts_of(distro);
    attr_tree_for(facts.version, distro);
    let neutral = Neutral { hooks_path: Some(facts.hooks.clone().unwrap_or_else(|| NO_HOOKS.to_string())), attr_tree: true };
    entries_with(|_| None, &facts.persons, &neutral)
}

/// The settings for a WSL shell given the person's own values `own` (read in the distro): the list of
/// [`entries_over`] on an environment with no `GIT_CONFIG_*` of its own, so the Windows side's entries (a Windows
/// hooks path, a Windows credential helper) are not among them.
pub fn entries_for_wsl(own: &HashMap<String, String>) -> Vec<(String, String)> {
    entries_over(|_| None, own)
}

/// How long a read of a distro's configuration may take before the person's values are taken as none (the neutral
/// values are then used): a distro that is not running starts for it.
const DISTRO_READ_LIMIT: Duration = Duration::from_secs(20);

/// What a distro gives: the person's own values from its system and global git configuration, the version of its git,
/// and the shared-folder hooks directory as the distro names it.
#[derive(Debug, Clone, Default)]
pub struct DistroFacts {
    pub persons: HashMap<String, String>,
    pub version: Option<(u32, u32)>,
    pub hooks: Option<String>,
}

/// [`read_distro`] for the distro `distro`, kept for a short while.
fn facts_of(distro: &str) -> DistroFacts {
    static KEPT: Mutex<Option<HashMap<String, (Instant, DistroFacts)>>> = Mutex::new(None);
    {
        let kept = KEPT.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((at, facts)) = kept.as_ref().and_then(|all| all.get(distro)) {
            if at.elapsed() < PERSONS_KEPT {
                return facts.clone();
            }
        }
    }
    let facts = without_stalling_a_worker(|| read_distro(distro));
    KEPT.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_with(HashMap::new).insert(distro.to_string(), (Instant::now(), facts.clone()));
    facts
}

/// `f`, which waits on another program, run so that a runtime worker thread it is called on is handed back to the runtime
/// for the wait (a pane starts from async handlers, and a distro that is not running takes a while to answer). Outside
/// a runtime, or on a single-threaded one, it just runs.
fn without_stalling_a_worker<T>(f: impl FnOnce() -> T) -> T {
    match tokio::runtime::Handle::try_current() {
        Ok(handle) if handle.runtime_flavor() == tokio::runtime::RuntimeFlavor::MultiThread => tokio::task::block_in_place(f),
        _ => f(),
    }
}

/// The facts of `distro`, read with `wsl.exe` outside any repository (its own `/tmp`), so only the distro's system and
/// global configuration speak. No answer in [`DISTRO_READ_LIMIT`], or no git there, is no facts.
pub fn read_distro(distro: &str) -> DistroFacts {
    let hooks_dir = shared_folder_hooks::dir_in(&crate::backend::gh_guard::guard_config_home(), guard_hooks_dir(&HashMap::new()).as_deref(), true);
    let distro = distro.to_string();
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let run = |args: &[&str]| {
            let mut cmd = std::process::Command::new("wsl.exe");
            cmd.args(["-d", &distro, "--cd", "/tmp", "--exec"]).args(args);
            cmd.no_window();
            crate::backend::pane_env::sanitize_external_std_command(&mut cmd);
            cmd.output().ok().filter(|out| out.status.success()).map(|out| String::from_utf8_lossy(&out.stdout).into_owned())
        };
        let persons = run(&["git", "config", "--show-scope", "--get-regexp", PERSONS_PATTERN]).map(|text| parse_scoped(&text)).unwrap_or_default();
        let version = run(&["git", "--version"]).and_then(|text| parse_git_version(&text));
        let hooks = run(&["wslpath", "-u", &hooks_dir.to_string_lossy()]).map(|text| text.trim().to_string()).filter(|path| path.starts_with('/'));
        let _ = tx.send(DistroFacts { persons, version, hooks });
    });
    rx.recv_timeout(DISTRO_READ_LIMIT).unwrap_or_default()
}

#[cfg(test)]
#[path = "git_program_settings_tests.rs"]
mod tests;
