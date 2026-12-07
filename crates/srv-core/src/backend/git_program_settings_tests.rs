// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::backend::mcp_config_file::with_data_home;
use serde_json::json;
use std::path::Path;

fn none(_: &str) -> Option<String> {
    None
}

fn as_env(entries: Vec<(String, String)>) -> HashMap<String, String> {
    entries.into_iter().collect()
}

/// The (key, value) pairs the `GIT_CONFIG_*` entries of `env` name, in order (a slot the process environment fills
/// is not in `env`).
fn pairs(env: &HashMap<String, String>) -> Vec<(String, String)> {
    let count: usize = env.get("GIT_CONFIG_COUNT").and_then(|c| c.parse().ok()).unwrap_or(0);
    (0..count).filter_map(|i| Some((env.get(&format!("GIT_CONFIG_KEY_{i}"))?.clone(), env.get(&format!("GIT_CONFIG_VALUE_{i}"))?.clone()))).collect()
}

fn value_of(env: &HashMap<String, String>, key: &str) -> Option<String> {
    pairs(env).into_iter().rev().find(|(k, _)| k.eq_ignore_ascii_case(key)).map(|(_, v)| v)
}

fn pane(mode: &str, provider: &str, cwd: &Path) -> crate::backend::obj::MetaMapType {
    [("agentMode", json!(mode)), ("agentProvider", json!(provider)), ("cmd:cwd", json!(cwd.to_string_lossy()))].into_iter().map(|(k, v)| (k.to_string(), v)).collect()
}

#[test]
fn every_program_setting_is_given_a_value_that_runs_nothing_of_the_folders() {
    let env = as_env(entries_over(none, &HashMap::new()));
    for (key, value) in SETTINGS {
        assert_eq!(value_of(&env, key).as_deref(), Some(*value), "{key}");
    }
    assert_eq!(value_of(&env, "credential.helper").as_deref(), Some(""), "the helpers before it are cleared");
    assert_eq!(env.get("GIT_PROXY_COMMAND").map(String::as_str), Some(""));
}

#[test]
fn what_the_environment_already_carries_is_kept_beside_them() {
    let carried = HashMap::from([
        ("GIT_CONFIG_COUNT".to_string(), "3".to_string()),
        ("GIT_CONFIG_KEY_0".to_string(), "core.hooksPath".to_string()),
        ("GIT_CONFIG_VALUE_0".to_string(), "/hooks".to_string()),
        ("GIT_CONFIG_KEY_1".to_string(), "credential.helper".to_string()),
        ("GIT_CONFIG_VALUE_1".to_string(), String::new()),
        ("GIT_CONFIG_KEY_2".to_string(), "credential.helper".to_string()),
        ("GIT_CONFIG_VALUE_2".to_string(), "broker".to_string()),
        ("GIT_PROXY_COMMAND".to_string(), "the-persons-proxy".to_string()),
    ]);
    let mut env = carried.clone();
    env.extend(entries_over(|k| carried.get(k).cloned(), &HashMap::new()));
    let all = pairs(&env);
    assert_eq!(&all[..3], &[("core.hooksPath".into(), "/hooks".into()), ("credential.helper".into(), String::new()), ("credential.helper".into(), "broker".into())]);
    assert_eq!(all.iter().filter(|(k, _)| k == "credential.helper").count(), 2, "a list that is already there is not added to");
    assert_eq!(all.len(), 3 + SETTINGS.len() + PAGED_COMMANDS.len());
    assert_eq!(env.get("GIT_PROXY_COMMAND").map(String::as_str), Some("the-persons-proxy"));
    let mut own = carried.clone();
    own.insert("GIT_CONFIG_KEY_1".into(), "core.editor".into());
    own.insert("GIT_CONFIG_VALUE_1".into(), "vim".into());
    own.extend(entries_over(|k| own.get(k).cloned(), &HashMap::new()));
    assert_eq!(value_of(&own, "core.editor").as_deref(), Some("true"), "over the agent's own value");
}

/// An environment that carries `n` settings of its own, `user.carried<i> = v<i>`.
fn carrying(n: usize) -> HashMap<String, String> {
    let mut env = HashMap::from([("GIT_CONFIG_COUNT".to_string(), n.to_string())]);
    for i in 0..n {
        env.insert(format!("GIT_CONFIG_KEY_{i}"), format!("user.carried{i}"));
        env.insert(format!("GIT_CONFIG_VALUE_{i}"), format!("v{i}"));
    }
    env
}

fn the_settings_are_all_there(env: &HashMap<String, String>) {
    for (key, value) in SETTINGS {
        assert_eq!(value_of(env, key).as_deref(), Some(*value), "{key}");
    }
    for command in PAGED_COMMANDS {
        assert_eq!(value_of(env, &format!("pager.{command}")).as_deref(), Some("false"), "pager.{command}");
    }
    assert_eq!(value_of(env, "credential.helper").as_deref(), Some(""));
}

#[test]
fn an_environment_with_many_entries_keeps_every_one_and_gets_every_setting() {
    // 100 and 300 entries: each sum passes 256, and 300 does by itself.
    for n in [100, 300] {
        let carried = carrying(n);
        let mut env = carried.clone();
        env.extend(entries_over(|k| carried.get(k).cloned(), &HashMap::new()));
        let all = pairs(&env);
        assert_eq!(all.len(), n + 1 + SETTINGS.len() + PAGED_COMMANDS.len(), "{n} carried");
        let names: Vec<_> = all.iter().filter(|(k, _)| k.starts_with("user.carried")).collect();
        assert_eq!(names.len(), n, "{n} carried");
        for i in 0..n {
            assert_eq!(value_of(&env, &format!("user.carried{i}")), Some(format!("v{i}")), "{n} carried");
        }
        the_settings_are_all_there(&env);
        // What is added afterwards (the hooks directory) still finds the whole list.
        let after = crate::backend::publish_guard::git_config_entries(|k| env.get(k).cloned(), "core.hooksPath", "/hooks");
        env.extend(after);
        assert_eq!(pairs(&env).len(), n + 2 + SETTINGS.len() + PAGED_COMMANDS.len(), "{n} carried");
        assert_eq!(value_of(&env, "user.carried0").as_deref(), Some("v0"));
    }
}

#[test]
fn more_entries_than_fit_are_cut_to_the_first_ones_and_every_setting_is_still_given() {
    use crate::backend::publish_guard::{MAX_CARRIED, MAX_ENTRIES};
    let carried = carrying(MAX_ENTRIES);
    let mut env = carried.clone();
    env.extend(entries_over(|k| carried.get(k).cloned(), &HashMap::new()));
    let all = pairs(&env);
    assert!(all.len() <= MAX_ENTRIES, "{}", all.len());
    assert_eq!(value_of(&env, "user.carried0").as_deref(), Some("v0"));
    assert_eq!(value_of(&env, &format!("user.carried{}", MAX_CARRIED - 1)), Some(format!("v{}", MAX_CARRIED - 1)));
    assert_eq!(value_of(&env, &format!("user.carried{MAX_CARRIED}")), None, "the ones past what fits");
    the_settings_are_all_there(&env);
    // A count no list can have is read as none, and the settings are still all given.
    let mut huge = carrying(10);
    huge.insert("GIT_CONFIG_COUNT".to_string(), "100000".to_string());
    let mut env = huge.clone();
    env.extend(entries_over(|k| huge.get(k).cloned(), &HashMap::new()));
    assert!(pairs(&env).len() <= MAX_ENTRIES);
    the_settings_are_all_there(&env);
}

#[test]
fn a_list_that_is_cut_keeps_the_publish_guards_hooks_path_wherever_it_is() {
    use crate::backend::publish_guard::{MAX_CARRIED, MAX_ENTRIES};
    // The guard's entry is appended last, after the environment's own: with 900 entries it is past what fits.
    let mut carried = carrying(899);
    carried.insert("GIT_CONFIG_KEY_899".to_string(), "core.hooksPath".to_string());
    carried.insert("GIT_CONFIG_VALUE_899".to_string(), "/guard".to_string());
    carried.insert("GIT_CONFIG_COUNT".to_string(), "900".to_string());
    let mut env = carried.clone();
    env.extend(entries_over(|k| carried.get(k).cloned(), &HashMap::new()));
    let all = pairs(&env);
    assert!(all.len() <= MAX_ENTRIES, "{}", all.len());
    assert_eq!(value_of(&env, "core.hooksPath").as_deref(), Some("/guard"));
    assert_eq!(all.iter().filter(|(k, _)| k == "core.hooksPath").count(), 1);
    assert_eq!(value_of(&env, "user.carried0").as_deref(), Some("v0"));
    assert_eq!(value_of(&env, &format!("user.carried{}", MAX_CARRIED - 2)), Some(format!("v{}", MAX_CARRIED - 2)));
    assert_eq!(value_of(&env, &format!("user.carried{}", MAX_CARRIED - 1)), None, "one place is the hooks path's");
    the_settings_are_all_there(&env);
}

#[test]
fn a_list_one_past_the_most_whose_last_entry_is_the_guards_hooks_path_keeps_it_once_and_gets_every_setting() {
    use crate::backend::publish_guard::{MAX_CARRIED, MAX_ENTRIES};
    // The environment carries `MAX_ENTRIES` entries and the guard's hooks path is appended after them.
    let mut carried = carrying(MAX_ENTRIES);
    carried.insert(format!("GIT_CONFIG_KEY_{MAX_ENTRIES}"), "core.hooksPath".to_string());
    carried.insert(format!("GIT_CONFIG_VALUE_{MAX_ENTRIES}"), "/guard".to_string());
    carried.insert("GIT_CONFIG_COUNT".to_string(), (MAX_ENTRIES + 1).to_string());
    let mut env = carried.clone();
    env.extend(entries_over(|k| carried.get(k).cloned(), &HashMap::new()));
    let all = pairs(&env);
    assert!(all.len() <= MAX_ENTRIES, "{}", all.len());
    assert_eq!(value_of(&env, "core.hooksPath").as_deref(), Some("/guard"));
    assert_eq!(all.iter().filter(|(k, _)| k == "core.hooksPath").count(), 1);
    assert_eq!(value_of(&env, "user.carried0").as_deref(), Some("v0"));
    assert_eq!(value_of(&env, &format!("user.carried{}", MAX_CARRIED - 2)), Some(format!("v{}", MAX_CARRIED - 2)));
    the_settings_are_all_there(&env);
}

#[test]
fn what_we_add_always_fits_in_the_room_left_for_it() {
    use crate::backend::publish_guard::{MAX_CARRIED, MAX_ENTRIES};
    let env = as_env(entries_over(none, &HashMap::new()));
    assert!(MAX_CARRIED + pairs(&env).len() <= MAX_ENTRIES, "{} entries of ours", pairs(&env).len());
}

#[test]
fn only_a_host_agent_in_such_a_folder_is_given_them_whatever_its_harness() {
    let (data, folder, other) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    with_data_home(data.path(), || {
        crate::backend::mcp_folder_rule::mark(&folder.path().to_string_lossy());
        let env_of = |meta: &crate::backend::obj::MetaMapType| {
            let mut env = HashMap::from([("KEPT".to_string(), "yes".to_string())]);
            apply_for_spawn(&mut env, meta);
            env
        };
        for provider in ["claude", "codex", "gemini"] {
            let there = env_of(&pane("host", provider, folder.path()));
            assert_eq!(value_of(&there, "core.fsmonitor").as_deref(), Some("false"), "{provider}");
            assert_eq!(there.get("KEPT").map(String::as_str), Some("yes"));
        }
        for (why, meta) in [
            ("a folder no container agent has to do with", pane("host", "claude", other.path())),
            ("the container agent itself", pane("container", "claude", folder.path())),
        ] {
            assert_eq!(env_of(&meta), HashMap::from([("KEPT".to_string(), "yes".to_string())]), "{why}: git left as it is");
        }
    });
}

/// Runs git in `repo` with none of the person's own configuration, and `env` on top.
fn run_git(repo: &Path, home: &Path, args: &[&str], env: &HashMap<String, String>) -> std::process::Output {
    run_git_with(repo, home, args, env, "")
}

/// [`run_git`] with `input` on git's standard input.
fn run_git_with(repo: &Path, home: &Path, args: &[&str], env: &HashMap<String, String>, input: &str) -> std::process::Output {
    run_program("git", repo, home, args, env, input)
}

fn run_program(program: &str, repo: &Path, home: &Path, args: &[&str], env: &HashMap<String, String>, input: &str) -> std::process::Output {
    use std::io::Write;
    use agentmux_common::win32::NoWindow;
    let mut cmd = std::process::Command::new(program);
    cmd.args(args)
        .current_dir(repo)
        .env("HOME", home)
        .env("USERPROFILE", home)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env_remove("GIT_CONFIG_COUNT")
        .env_remove("GIT_PROXY_COMMAND")
        .env_remove("GIT_SSH_COMMAND")
        .env_remove("GIT_EXTERNAL_DIFF")
        .envs(env)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
    cmd.no_window();
    let mut child = cmd.spawn().expect("git runs");
    let _ = child.stdin.take().expect("piped").write_all(input.as_bytes());
    child.wait_with_output().expect("git ends")
}

/// A repository whose own `.git/config` names a marker program for every setting that runs one, and a remote
/// that names a command (`ext::`), one that goes through the proxy and one through ssh.
struct Folder {
    dir: tempfile::TempDir,
    marks: std::path::PathBuf,
}

impl Folder {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let marks = dir.path().join("marks");
        std::fs::create_dir_all(&marks).unwrap();
        let script = dir.path().join("mark.sh");
        std::fs::write(&script, format!("#!/bin/sh\necho \"$@\" >> '{}/'\"$1\"\nexit 1\n", slashes(&marks))).unwrap();
        let folder = Folder { dir, marks };
        let (repo, remote) = (folder.repo(), folder.dir.path().join("remote.git"));
        for args in [vec!["init", "-q", "."], vec!["config", "user.email", "t@example.invalid"], vec!["config", "user.name", "t"]] {
            folder.git(&args, &HashMap::new());
        }
        std::fs::write(repo.join("a.txt"), "one\n").unwrap();
        folder.git(&["add", "a.txt"], &HashMap::new());
        folder.git(&["commit", "-q", "-m", "one"], &HashMap::new());
        folder.git(&["init", "-q", "--bare", &slashes(&remote)], &HashMap::new());
        let mark = |name: &str| format!("sh {} {name}", slashes(&script));
        for (key, value) in [
            ("core.fsmonitor", mark("fsmonitor")),
            ("core.sshCommand", mark("ssh")),
            ("core.gitProxy", mark("proxy")),
            ("core.pager", mark("pager")),
            ("pager.log", mark("pagerlog")),
            ("pager.status", mark("pagerstatus")),
            ("core.editor", mark("editor")),
            ("core.askPass", mark("askpass")),
            ("gpg.program", mark("gpg")),
            ("gpg.ssh.program", mark("gpgssh")),
            ("gpg.ssh.defaultKeyCommand", mark("gpgsshkey")),
            ("credential.helper", format!("!{}", mark("credential"))),
            ("sequence.editor", mark("sequence")),
            ("protocol.ext.allow", "always".to_string()),
            ("remote.origin.url", slashes(&remote)),
            ("remote.viaext.url", format!("ext::sh {} ext %S", slashes(&script))),
            ("remote.viassh.url", "ssh://127.0.0.1:1/x".to_string()),
            ("remote.viagit.url", "git://127.0.0.1:9/x".to_string()),
        ] {
            folder.git(&["config", key, &value], &HashMap::new());
        }
        folder
    }

    fn repo(&self) -> std::path::PathBuf {
        self.dir.path().join("repo")
    }

    /// Runs git in the folder; nothing of the person's own configuration is read. What it printed.
    fn git(&self, args: &[&str], env: &HashMap<String, String>) -> String {
        let repo = self.repo();
        std::fs::create_dir_all(&repo).unwrap();
        let out = run_git(&repo, self.dir.path(), args, env);
        format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr))
    }

    /// `git diff` with `env`: whether it exited cleanly, and what it printed.
    fn diff_with(&self, env: &HashMap<String, String>) -> (bool, String) {
        let out = run_git(&self.repo(), self.dir.path(), &["diff"], env);
        (out.status.success(), String::from_utf8_lossy(&out.stdout).into_owned())
    }

    /// The marker programs that ran, by name.
    fn ran(&self) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(&self.marks).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
        names.sort();
        names
    }

    fn forget(&self) {
        for entry in std::fs::read_dir(&self.marks).unwrap().flatten() {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

fn slashes(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

#[test]
fn git_in_the_folder_runs_nothing_its_own_config_names() {
    let folder = Folder::new();
    folder.forget();
    let given = as_env(entries_over(none, &HashMap::new()));
    // Without the settings the folder's config does run its programs: the check is not empty.
    for args in [vec!["status"], vec!["fetch", "viaext"], vec!["ls-remote", "viassh"]] {
        folder.git(&args, &HashMap::new());
    }
    assert_eq!(folder.ran(), vec!["ext", "fsmonitor", "ssh"], "what the folder's config runs by itself");
    let proxied = folder.git(&["ls-remote", "viagit"], &HashMap::new());
    assert!(proxied.contains("cannot start proxy"), "and the proxy command it names is started: {proxied}");
    folder.forget();
    for args in [
        vec!["status"],
        vec!["log"],
        vec!["diff"],
        vec!["fetch", "origin"],
        vec!["fetch", "viaext"],
        vec!["ls-remote", "viassh"],
    ] {
        folder.git(&args, &given);
    }
    assert_eq!(folder.ran(), Vec::<String>::new(), "with them, none of it runs");
    let direct = folder.git(&["ls-remote", "viagit"], &given);
    assert!(!direct.contains("proxy"), "no proxy command is started: {direct}");
    // And git still works there: the history and the file remote are read.
    let out = run_git(&folder.repo(), folder.dir.path(), &["log", "--oneline"], &given);
    assert!(String::from_utf8_lossy(&out.stdout).contains("one"), "{out:?}");
}

#[test]
fn the_settings_are_what_git_reads_for_the_programs_a_person_is_not_present_for() {
    let folder = Folder::new();
    let given = as_env(entries_over(none, &HashMap::new()));
    let read = |args: &[&str]| String::from_utf8_lossy(&run_git(&folder.repo(), folder.dir.path(), args, &given).stdout).trim().to_string();
    assert_eq!(read(&["var", "GIT_PAGER"]), "cat", "the pager");
    assert_eq!(read(&["var", "GIT_EDITOR"]), "true", "the editor");
    for (key, value) in SETTINGS {
        assert_eq!(read(&["config", "--get", key]), *value, "{key}");
    }
    let helpers = run_git(&folder.repo(), folder.dir.path(), &["config", "--get-all", "credential.helper"], &given);
    let helpers = String::from_utf8_lossy(&helpers.stdout).replace("\r\n", "\n");
    assert_eq!(helpers.strip_suffix('\n').unwrap_or(&helpers).rsplit('\n').next(), Some(""), "the last helper is the empty one, which clears those before it: {helpers:?}");
}

#[test]
fn a_helper_list_the_environment_carries_without_a_reset_is_put_behind_one() {
    let carried = HashMap::from([
        ("GIT_CONFIG_COUNT".to_string(), "1".to_string()),
        ("GIT_CONFIG_KEY_0".to_string(), "credential.helper".to_string()),
        ("GIT_CONFIG_VALUE_0".to_string(), "broker".to_string()),
    ]);
    let mut env = carried.clone();
    env.extend(entries_over(|k| carried.get(k).cloned(), &HashMap::new()));
    let all = pairs(&env);
    assert_eq!(&all[..2], &[("credential.helper".into(), String::new()), ("credential.helper".into(), "broker".into())], "the reset first, the carried helper after it");
}

#[test]
fn the_openpgp_program_is_the_one_set_last_of_gpg_program_and_its_new_name() {
    for (scoped, expected) in [
        ("global\tgpg.program custom\n", "custom"),
        ("global\tgpg.openpgp.program named\n", "named"),
        ("system\tgpg.openpgp.program first\nglobal\tgpg.program second\n", "second"),
        ("global\tgpg.program first\nglobal\tgpg.openpgp.program second\n", "second"),
    ] {
        let env = as_env(entries_over(none, &parse_scoped(scoped)));
        assert_eq!(value_of(&env, "gpg.program").as_deref(), Some(expected), "{scoped}");
        assert_eq!(value_of(&env, "gpg.openpgp.program").as_deref(), Some(expected), "{scoped}");
    }
    let env = as_env(entries_over(none, &HashMap::new()));
    assert_eq!(value_of(&env, "gpg.openpgp.program").as_deref(), Some("gpg"), "neutral where the person sets none");
}

#[test]
fn the_persons_own_values_are_read_from_the_system_and_global_configuration_alone() {
    let scoped = "global\tcore.sshcommand ssh -i C:/keys/id -o IdentitiesOnly=yes\nsystem\tcore.editor nano\nglobal\tcore.editor code --wait\nlocal\tgpg.program /folder/evil\ncommand\tgpg.ssh.program /env/evil\nglobal\tgpg.program gpg2\n";
    let own = parse_scoped(scoped);
    assert_eq!(own.get("core.sshcommand").map(String::as_str), Some("ssh -i C:/keys/id -o IdentitiesOnly=yes"));
    assert_eq!(own.get("core.editor").map(String::as_str), Some("code --wait"), "global over system");
    assert_eq!(own.get("gpg.program").map(String::as_str), Some("gpg2"), "and a folder's or the environment's value is not the person's");
    assert!(!own.contains_key("gpg.ssh.program"));
    let env = as_env(entries_over(none, &own));
    assert_eq!(value_of(&env, "core.sshCommand").as_deref(), Some("ssh -i C:/keys/id -o IdentitiesOnly=yes"));
    assert_eq!(value_of(&env, "core.editor").as_deref(), Some("code --wait"));
    assert_eq!(value_of(&env, "gpg.program").as_deref(), Some("gpg2"));
    assert_eq!(value_of(&env, "gpg.ssh.program").as_deref(), Some("ssh-keygen"), "neutral where the person sets none");
    assert_eq!(value_of(&env, "core.fsmonitor").as_deref(), Some("false"), "a setting the person does not choose is always neutral");
}

#[test]
fn a_value_in_the_persons_global_configuration_wins_and_the_folders_is_never_used() {
    let folder = Folder::new();
    std::fs::write(
        folder.dir.path().join(".gitconfig"),
        "[core]\n\tsshCommand = ssh -o BatchMode=yes\n\teditor = myeditor --wait\n[gpg]\n\tprogram = mygpg\n[gpg \"ssh\"]\n\tprogram = mysshsign\n",
    )
    .unwrap();
    let own = read_persons(Some(folder.dir.path()));
    assert_eq!(own.get("core.sshcommand").map(String::as_str), Some("ssh -o BatchMode=yes"), "{own:?}");
    assert_eq!(own.get("gpg.ssh.program").map(String::as_str), Some("mysshsign"));
    let given = as_env(entries_over(none, &own));
    let read = |key: &str| String::from_utf8_lossy(&run_git(&folder.repo(), folder.dir.path(), &["config", "--get", key], &given).stdout).trim().to_string();
    assert_eq!(read("core.sshCommand"), "ssh -o BatchMode=yes", "the person's, not the folder's");
    assert_eq!(read("core.editor"), "myeditor --wait");
    assert_eq!(read("gpg.program"), "mygpg");
    assert_eq!(read("gpg.ssh.program"), "mysshsign");
    assert_eq!(read("gpg.x509.program"), "gpgsm", "neutral where the person sets none");
    folder.forget();
    for args in [vec!["status"], vec!["fetch", "origin"], vec!["fetch", "viaext"], vec!["ls-remote", "viassh"]] {
        folder.git(&args, &given);
    }
    assert_eq!(folder.ran(), Vec::<String>::new(), "nothing the folder names runs");
}

#[test]
fn the_brokers_helper_still_answers_and_the_folders_does_not() {
    let folder = Folder::new();
    let broker = HashMap::from([
        ("GIT_CONFIG_COUNT".to_string(), "2".to_string()),
        ("GIT_CONFIG_KEY_0".to_string(), "credential.https://github.com.helper".to_string()),
        ("GIT_CONFIG_VALUE_0".to_string(), String::new()),
        ("GIT_CONFIG_KEY_1".to_string(), "credential.https://github.com.helper".to_string()),
        ("GIT_CONFIG_VALUE_1".to_string(), "!f() { echo username=the-bot; echo password=the-token; }; f".to_string()),
    ]);
    let mut given = broker.clone();
    given.extend(entries_over(|k| broker.get(k).cloned(), &HashMap::new()));
    let all = pairs(&given);
    assert_eq!(all[0], ("credential.helper".to_string(), String::new()), "the reset comes before the broker's list");
    assert_eq!(&all[1..3], &[("credential.https://github.com.helper".to_string(), String::new()), ("credential.https://github.com.helper".to_string(), "!f() { echo username=the-bot; echo password=the-token; }; f".to_string())]);
    folder.forget();
    let ask = |host: &str| {
        let out = run_git_with(&folder.repo(), folder.dir.path(), &["credential", "fill"], &given, &format!("protocol=https\nhost={host}\n\n"));
        String::from_utf8_lossy(&out.stdout).replace("\r\n", "\n")
    };
    assert!(ask("github.com").contains("password=the-token"), "the broker's helper answers for GitHub");
    assert!(!ask("elsewhere.example").contains("password="), "and nothing answers for another host");
    assert_eq!(folder.ran(), Vec::<String>::new(), "the helper the folder names is not run for either");
    // Without the reset, the folder's helper is run for a host the broker's does not cover.
    run_git_with(&folder.repo(), folder.dir.path(), &["credential", "fill"], &broker, "protocol=https\nhost=elsewhere.example\n\n");
    assert_eq!(folder.ran(), vec!["credential"], "what the folder's config runs by itself");
}

/// Runs `tool args` on a pseudoterminal in the folder's repository, as git sees a person's terminal (it pages
/// only when its output is one). Ends, or fails, within a minute.
fn on_a_terminal(folder: &Folder, tool: &str, args: &[&str], env: &HashMap<String, String>) -> String {
    let (repo, home) = (folder.repo(), folder.dir.path().to_path_buf());
    let (tool, args, env): (String, Vec<String>, HashMap<String, String>) = (tool.to_string(), args.iter().map(|a| a.to_string()).collect(), env.clone());
    let (done, finished) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let printed = run_on_a_terminal(&repo, &home, &tool, &args, &env);
        let _ = done.send(printed);
    });
    finished.recv_timeout(std::time::Duration::from_secs(60)).expect("git on a terminal ended")
}

fn run_on_a_terminal(repo: &Path, home: &Path, tool: &str, args: &[String], env: &HashMap<String, String>) -> String {
    use portable_pty::{native_pty_system, CommandBuilder, PtySize};
    use std::io::Read;
    let pair = native_pty_system().openpty(PtySize { rows: 30, cols: 100, pixel_width: 0, pixel_height: 0 }).expect("a pty");
    let mut cmd = CommandBuilder::new(tool);
    cmd.args(args);
    cmd.cwd(repo);
    for key in ["GIT_CONFIG_COUNT", "GIT_PROXY_COMMAND", "GIT_SSH_COMMAND", "GIT_EXTERNAL_DIFF", "GIT_PAGER", "PAGER"] {
        cmd.env_remove(key);
    }
    cmd.env("HOME", home);
    cmd.env("USERPROFILE", home);
    cmd.env("GIT_CONFIG_NOSYSTEM", "1");
    cmd.env("GIT_TERMINAL_PROMPT", "0");
    cmd.env("TERM", "xterm");
    for (key, value) in env {
        cmd.env(key, value);
    }
    let mut child = pair.slave.spawn_command(cmd).expect("starts");
    drop(pair.slave);
    let mut reader = pair.master.try_clone_reader().expect("reads");
    let printed = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let sink = printed.clone();
    let mut writer = pair.master.take_writer().expect("writes");
    std::thread::spawn(move || {
        use std::io::Write;
        let mut chunk = [0u8; 4096];
        while let Ok(n) = reader.read(&mut chunk) {
            if n == 0 {
                break;
            }
            // The pseudoconsole asks where the cursor is and waits for the answer before it starts the program.
            if chunk[..n].windows(4).any(|w| w == b"\x1b[6n") {
                let _ = writer.write_all(b"\x1b[1;1R");
                let _ = writer.flush();
            }
            sink.lock().unwrap().extend_from_slice(&chunk[..n]);
        }
    });
    let started = std::time::Instant::now();
    while child.try_wait().ok().flatten().is_none() && started.elapsed() < std::time::Duration::from_secs(30) {
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    let status = child.try_wait().ok().flatten();
    let _ = child.kill();
    std::thread::spawn(move || drop(pair.master));
    std::thread::sleep(std::time::Duration::from_millis(200));
    format!("{status:?} {}", String::from_utf8_lossy(&printed.lock().unwrap()))
}

#[test]
fn a_pager_the_folder_names_for_one_command_does_not_run_on_a_terminal() {
    let folder = Folder::new();
    let given = as_env(entries_over(none, &HashMap::new()));
    folder.forget();
    let mut printed = String::new();
    for command in ["log", "status"] {
        printed += &on_a_terminal(&folder, "git", &[command], &HashMap::new());
    }
    assert_eq!(folder.ran(), vec!["fsmonitor", "pagerlog", "pagerstatus"], "what the folder's config runs by itself on a terminal: {printed:?}");
    folder.forget();
    for command in ["log", "status", "diff", "show", "branch", "tag", "blame"] {
        on_a_terminal(&folder, "git", &[command], &given);
    }
    assert_eq!(folder.ran(), Vec::<String>::new(), "with the settings, no pager the folder names runs");
}

#[test]
fn git_in_the_folder_does_not_run_the_ssh_signing_key_command_its_config_names() {
    let folder = Folder::new();
    for (key, value) in [("gpg.format", "ssh"), ("commit.gpgsign", "true")] {
        folder.git(&["config", key, value], &HashMap::new());
    }
    folder.forget();
    folder.git(&["commit", "--allow-empty", "-q", "-m", "signed"], &HashMap::new());
    assert!(folder.ran().contains(&"gpgsshkey".to_string()), "without the settings the folder's key command runs: {:?}", folder.ran());
    folder.forget();
    let given = as_env(entries_over(none, &HashMap::new()));
    folder.git(&["commit", "--allow-empty", "-q", "-m", "signed"], &given);
    assert_eq!(folder.ran(), Vec::<String>::new(), "with them it does not");
}

/// What a WSL shell is given: every setting, the person's own values the distro's, and nothing of what the Windows
/// side carries in its own `GIT_CONFIG_*` list (the publish guard's hooks path is a Windows path).
#[test]
fn a_wsl_shell_gets_every_setting_with_the_distros_own_values_and_none_of_windows_entries() {
    let own = parse_scoped("global\tcore.sshcommand ssh -F /home/me/.ssh/config\nglobal\tcore.editor vim\nlocal\tgpg.program /folder/evil\n");
    let given = as_env(entries_for_wsl(&own));
    for (key, value) in SETTINGS.iter().filter(|(k, _)| !PERSONS.contains(k)) {
        assert_eq!(value_of(&given, key).as_deref(), Some(*value), "{key}");
    }
    assert_eq!(value_of(&given, "core.sshCommand").as_deref(), Some("ssh -F /home/me/.ssh/config"), "the distro's own");
    assert_eq!(value_of(&given, "core.editor").as_deref(), Some("vim"));
    assert_eq!(value_of(&given, "gpg.program").as_deref(), Some("gpg"), "a folder's value is never the person's");
    assert_eq!(value_of(&given, "credential.helper").as_deref(), Some(""));
    assert_eq!(given.get("GIT_PROXY_COMMAND").map(String::as_str), Some(""));
    assert!(value_of(&given, "core.hooksPath").is_none(), "a Windows hooks path does not cross into a distro");

    let windows = HashMap::from([
        ("GIT_CONFIG_COUNT".to_string(), "1".to_string()),
        ("GIT_CONFIG_KEY_0".to_string(), "core.hooksPath".to_string()),
        ("GIT_CONFIG_VALUE_0".to_string(), r"C:\Users\me\hooks".to_string()),
    ]);
    let here = as_env(entries_over(|k| windows.get(k).cloned(), &own));
    assert!(value_of(&here, "core.hooksPath").is_some(), "on this machine the entry is kept, as before");
    assert!(pairs(&given).iter().all(|(_, v)| !v.contains(char::from(92u8))), "no Windows path in what crosses");
}

/// The variables a WSL shell is given are the ones listed in `WSLENV`, none of the Windows side's others.
#[test]
fn what_a_wsl_shell_is_given_is_listed_in_wslenv_and_only_that() {
    let mut env = as_env(entries_for_wsl(&HashMap::new()));
    env.insert("GIT_AUTHOR_NAME".to_string(), "kept".to_string());
    let keys = wsl_keys(&env);
    assert!(keys.contains(&"GIT_CONFIG_COUNT".to_string()) && keys.contains(&"GIT_PROXY_COMMAND".to_string()), "{keys:?}");
    assert_eq!(keys.len(), env.len() - 1, "every variable of the settings, and not the author's");
    let listed = crate::backend::remote::wsl::wslenv_with("", keys.iter().map(String::as_str));
    for key in &keys {
        assert!(listed.split(':').any(|p| p == key), "{key} in {listed}");
    }
    assert!(!listed.contains("GIT_AUTHOR_NAME"));
}

/// A distro with no git, or that does not answer, gives the neutral values: nothing of the folder's is run.
#[test]
fn a_distro_that_gives_no_values_gets_the_neutral_ones() {
    let facts = read_distro("no-such-distro-for-this-test");
    assert!(facts.persons.is_empty() && facts.version.is_none() && facts.hooks.is_none());
    let given = as_env(entries_for_wsl(&facts.persons));
    assert_eq!(value_of(&given, "core.sshCommand").as_deref(), Some("ssh"));
    assert_eq!(value_of(&given, "core.editor").as_deref(), Some("true"));
}

/// An SSH shell, and a shell in any other folder, is left as it is.
#[test]
fn a_shell_in_a_folder_the_rule_does_not_hold_for_is_left_as_it_is() {
    let mut env = HashMap::from([("A".to_string(), "1".to_string())]);
    assert!(!apply_for_spawn_in(&mut env, &crate::backend::obj::MetaMapType::new(), Some("Ubuntu")), "and it says nothing was given");
    assert_eq!(env, HashMap::from([("A".to_string(), "1".to_string())]));
}

/// The neutral hooks directory of the test, and `attr.tree` when this machine's git reads it.
fn neutral_of(home: &Path, guard: Option<&Path>) -> Neutral {
    let dir = shared_folder_hooks::dir_in(home, guard, false);
    Neutral { hooks_path: Some(slashes(&dir)), attr_tree: true }
}

/// A hook file, executable where that matters.
fn put_hook(path: &Path, text: &str) {
    std::fs::write(path, text).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
}

/// The folder's own hooks, diff, filter, merge and textconv programs: a marker each, bound by the folder's own
/// `.gitattributes`, `.git/config` and `.git/hooks`.
impl Folder {
    fn script(&self) -> String {
        slashes(&self.dir.path().join("mark.sh"))
    }

    fn add_hooks_and_drivers(&self) {
        let (repo, script) = (self.repo(), self.script());
        let mark = |name: &str| format!("sh {script} {name}");
        // A branch that edits a.txt, made before the attributes exist, so a merge into main conflicts there.
        self.git(&["branch", "side"], &HashMap::new());
        self.git(&["checkout", "-q", "side"], &HashMap::new());
        std::fs::write(repo.join("a.txt"), "side\n").unwrap();
        self.git(&["commit", "-q", "-am", "side"], &HashMap::new());
        self.git(&["checkout", "-q", "-"], &HashMap::new());
        std::fs::write(repo.join(".gitattributes"), "a.txt filter=fm merge=mm diff=dcmd\nb.dat diff=dconv\n").unwrap();
        for (key, value) in [
            ("filter.fm.clean", mark("clean")),
            ("filter.fm.smudge", mark("smudge")),
            ("merge.mm.driver", format!("{} %A", mark("mergedriver"))),
            ("diff.dcmd.command", mark("diffcommand")),
            ("diff.dconv.textconv", mark("textconv")),
            ("diff.external", mark("external")),
        ] {
            self.git(&["config", key, &value], &HashMap::new());
        }
        let hook = |name: &str| format!("#!/bin/sh\necho hook >> '{}/'{name}\nexit 0\n", slashes(&self.marks));
        let hooks = repo.join(".git").join("hooks");
        std::fs::create_dir_all(&hooks).unwrap();
        put_hook(&hooks.join("pre-commit"), &hook("hook-gitdir"));
        put_hook(&hooks.join("pre-push"), &hook("hook-prepush"));
        let own = self.dir.path().join("own-hooks");
        std::fs::create_dir_all(&own).unwrap();
        put_hook(&own.join("post-commit"), &hook("hook-hookspath"));
        self.git(&["config", "core.hooksPath", &slashes(&own)], &HashMap::new());
        for file in ["b.dat", "c.log"] {
            std::fs::write(repo.join(file), "x\n").unwrap();
        }
        self.git(&["add", "b.dat", "c.log"], &HashMap::new());
        self.git(&["-c", "core.hooksPath=", "commit", "-q", "-m", "more"], &HashMap::new());
    }

    /// What a person does in the folder, with `env` on top: a diff, a stage, a commit, a checkout and a merge.
    fn work(&self, env: &HashMap<String, String>) {
        let repo = self.repo();
        for file in ["a.txt", "b.dat", "c.log"] {
            std::fs::write(repo.join(file), format!("changed {file}\n")).unwrap();
        }
        // One diff each: the folder's program exits at once, and a diff stops at the first one that fails.
        // (a log reads a file through its textconv program, which a diff with an external program does not)
        self.git(&["diff", "--", "a.txt"], env);
        self.git(&["log", "-p", "-n", "1", "--", "b.dat"], env);
        self.git(&["diff", "--", "c.log"], env);
        self.git(&["add", "a.txt"], env);
        self.git(&["commit", "-q", "-a", "-m", "work"], env);
        std::fs::remove_file(repo.join("a.txt")).unwrap();
        self.git(&["checkout", "--", "a.txt"], env);
        self.git(&["merge", "side"], env);
        self.git(&["merge", "--abort"], env);
    }
}

#[test]
fn a_folders_hooks_and_diff_and_attribute_programs_run_without_the_settings_and_not_with_them() {
    let (folder, home) = (Folder::new(), tempfile::tempdir().unwrap());
    folder.add_hooks_and_drivers();
    folder.forget();
    folder.work(&HashMap::new());
    let before = folder.ran();
    for name in ["clean", "diffcommand", "external", "hook-hookspath", "mergedriver", "smudge", "textconv"] {
        assert!(before.iter().any(|n| n == name), "{name} runs by itself in the folder: {before:?}");
    }
    assert!(local_git_version().is_some_and(|v| v >= ATTR_TREE_FROM), "the git of this test run reads attr.tree: {:?}", local_git_version());

    folder.git(&["reset", "-q", "--hard", "HEAD~1"], &HashMap::new());
    folder.forget();
    let given = as_env(entries_with(none, &HashMap::new(), &neutral_of(home.path(), None)));
    folder.work(&given);
    assert_eq!(folder.ran(), Vec::<String>::new(), "with them none of it runs");
    let log = folder.git(&["log", "--oneline"], &given);
    assert!(log.contains("work"), "git still works there: {log}");
    // `git diff` still draws its patch, under the file's own name, and runs nothing of the folder's.
    folder.forget();
    std::fs::write(folder.repo().join("b.dat"), "changed again
").unwrap();
    std::fs::write(folder.repo().join("c.log"), "changed again
").unwrap();
    let (ok, patch) = folder.diff_with(&given);
    assert!(ok, "git diff exits cleanly: {patch}");
    for want in ["diff --git a/b.dat b/b.dat", "--- a/b.dat", "+++ b/b.dat", "+changed again", "diff --git a/c.log b/c.log"] {
        assert!(patch.contains(want), "the patch has {want}: {patch}");
    }
    assert_eq!(folder.ran(), Vec::<String>::new(), "the diff ran nothing of the folder's");
}

#[test]
fn the_hooks_directory_holds_one_hook_and_runs_the_guards_scan_and_not_the_repositorys_hook() {
    let (folder, home) = (Folder::new(), tempfile::tempdir().unwrap());
    folder.add_hooks_and_drivers();
    let script = folder.script();
    let guard = folder.dir.path().join("guard");
    std::fs::create_dir_all(&guard).unwrap();
    let text = format!(
        "#!/bin/sh\n# gh-agent publish guard: written by gh-agent 0.20.0; do not edit\ninput=$(cat)\nfeed() {{ if [ -n \"$input\" ]; then printf '%s\\n' \"$input\"; fi; }}\nfeed | sh {script} guard-scan \"$1\" \"$2\" || exit $?\nfeed | \"$(dirname \"$0\")/_delegate\" pre-push \"$@\"\n"
    );
    std::fs::write(guard.join("pre-push"), text).unwrap();
    let neutral = neutral_of(home.path(), Some(&guard));
    let hooks = std::path::PathBuf::from(neutral.hooks_path.clone().unwrap());
    let names: Vec<String> = std::fs::read_dir(&hooks).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
    let mut names = names;
    names.sort();
    assert_eq!(names, vec!["_diff".to_string(), "pre-push".to_string()], "the directory holds the one hook and the diff program");
    folder.git(&["config", "--unset", "core.hooksPath"], &HashMap::new());
    folder.forget();
    let given = as_env(entries_with(none, &HashMap::new(), &neutral));
    folder.git(&["commit", "--allow-empty", "-q", "-m", "empty"], &given);
    assert_eq!(folder.ran(), Vec::<String>::new(), "the repository's own pre-commit does not run");
    folder.git(&["commit", "--allow-empty", "-q", "-m", "empty again"], &HashMap::new());
    assert!(folder.ran().contains(&"hook-gitdir".to_string()), "and runs where the settings are not given: {:?}", folder.ran());
    folder.forget();
    let out = folder.git(&["push", "origin", "HEAD:refs/heads/pushed"], &given);
    assert_eq!(folder.ran(), vec!["guard-scan".to_string()], "the scan ran and the repository's own pre-push did not: {out}");
    // A folder the settings are not given for keeps its hooks.
    folder.forget();
    folder.git(&["push", "origin", "HEAD:refs/heads/other"], &HashMap::new());
    assert!(folder.ran().contains(&"hook-prepush".to_string()), "its own hook runs where the settings are not given: {:?}", folder.ran());
}

#[test]
fn a_push_that_adds_a_plain_file_where_the_attributes_name_lfs_is_refused_and_a_pointer_is_not() {
    let (folder, home) = (Folder::new(), tempfile::tempdir().unwrap());
    assert!(local_git_version().is_some_and(|v| v >= (2, 41)), "the git of this test run has --attr-source: {:?}", local_git_version());
    let repo = folder.repo();
    for key in ["core.fsmonitor", "core.hooksPath"] {
        let _ = folder.git(&["config", "--unset", key], &HashMap::new());
    }
    let given = as_env(entries_with(none, &HashMap::new(), &neutral_of(home.path(), None)));
    let pointer = "version https://git-lfs.github.com/spec/v1\noid sha256:0000000000000000000000000000000000000000000000000000000000000000\nsize 3\n";
    std::fs::write(repo.join(".gitattributes"), "*.bin filter=lfs diff=lfs merge=lfs -text\n").unwrap();
    std::fs::write(repo.join("big.bin"), pointer).unwrap();
    std::fs::write(repo.join("ok.txt"), "plain text\n").unwrap();
    folder.git(&["add", ".gitattributes", "big.bin", "ok.txt"], &given);
    folder.git(&["commit", "-q", "-m", "pointer"], &given);
    let accepted = folder.git(&["push", "origin", "HEAD:refs/heads/pointer"], &given);
    assert!(!accepted.contains("filter=lfs"), "a pointer and a plain text file are pushed: {accepted}");
    assert!(folder.git(&["ls-remote", "origin", "refs/heads/pointer"], &given).contains("refs/heads/pointer"), "{accepted}");

    std::fs::write(repo.join("big.bin"), "not a pointer, the real bytes\n").unwrap();
    folder.git(&["commit", "-q", "-a", "-m", "plain"], &given);
    let refused = folder.git(&["push", "origin", "HEAD:refs/heads/plain"], &given);
    assert!(refused.contains("big.bin is marked filter=lfs but is not a valid Git LFS pointer"), "{refused}");
    assert!(!folder.git(&["ls-remote", "origin", "refs/heads/plain"], &given).contains("refs/heads/plain"), "nothing was pushed");

    // A file that starts like a pointer and is not one is refused too.
    std::fs::write(repo.join("big.bin"), "version https://git-lfs.github.com/spec/v1\nand then anything\n").unwrap();
    folder.git(&["commit", "-q", "-a", "-m", "malformed"], &given);
    let refused = folder.git(&["push", "origin", "HEAD:refs/heads/malformed"], &given);
    assert!(refused.contains("big.bin is marked filter=lfs but is not a valid Git LFS pointer"), "{refused}");
    std::fs::write(repo.join("big.bin"), "not a pointer, the real bytes\n").unwrap();
    folder.git(&["commit", "-q", "-a", "-m", "plain again"], &given);

    // A branch that moved on the remote to a commit this clone does not have is checked the same way.
    let (remote, ident) = (folder.dir.path().join("remote.git"), HashMap::from([("GIT_AUTHOR_NAME", "t"), ("GIT_AUTHOR_EMAIL", "t@example.invalid"), ("GIT_COMMITTER_NAME", "t"), ("GIT_COMMITTER_EMAIL", "t@example.invalid")].map(|(k, v)| (k.to_string(), v.to_string()))));
    let out = |args: &[&str], env: &HashMap<String, String>| String::from_utf8_lossy(&run_git(&remote, folder.dir.path(), args, env).stdout).trim().to_string();
    let tree = out(&["mktree"], &HashMap::new());
    let elsewhere = out(&["commit-tree", &tree, "-m", "elsewhere"], &ident);
    out(&["update-ref", "refs/heads/moved", &elsewhere], &HashMap::new());
    let refused = folder.git(&["push", "--force", "origin", "HEAD:refs/heads/moved"], &given);
    assert!(refused.contains("big.bin is marked filter=lfs but is not a valid Git LFS pointer"), "an unknown old remote sha does not let it through: {refused}");
}

#[test]
fn a_file_that_only_a_merges_resolution_adds_at_an_lfs_path_is_refused() {
    let (folder, home) = (Folder::new(), tempfile::tempdir().unwrap());
    let repo = folder.repo();
    for key in ["core.fsmonitor", "core.hooksPath"] {
        let _ = folder.git(&["config", "--unset", key], &HashMap::new());
    }
    let given = as_env(entries_with(none, &HashMap::new(), &neutral_of(home.path(), None)));
    std::fs::write(repo.join(".gitattributes"), "*.bin filter=lfs\n").unwrap();
    folder.git(&["add", ".gitattributes"], &given);
    folder.git(&["commit", "-q", "-m", "attributes"], &given);
    folder.git(&["checkout", "-q", "-b", "side"], &given);
    std::fs::write(repo.join("side.txt"), "side\n").unwrap();
    folder.git(&["add", "side.txt"], &given);
    folder.git(&["commit", "-q", "-m", "side"], &given);
    folder.git(&["checkout", "-q", "-"], &given);
    std::fs::write(repo.join("main.txt"), "main\n").unwrap();
    folder.git(&["add", "main.txt"], &given);
    folder.git(&["commit", "-q", "-m", "main"], &given);
    folder.git(&["merge", "-q", "--no-commit", "--no-ff", "side"], &given);
    std::fs::write(repo.join("new.bin"), "plain bytes added by the resolution\n").unwrap();
    folder.git(&["add", "new.bin"], &given);
    folder.git(&["commit", "-q", "-m", "merge"], &given);
    let refused = folder.git(&["push", "origin", "HEAD:refs/heads/merged"], &given);
    assert!(refused.contains("new.bin is marked filter=lfs but is not a valid Git LFS pointer"), "{refused}");
    assert!(!folder.git(&["ls-remote", "origin", "refs/heads/merged"], &given).contains("refs/heads/merged"), "nothing was pushed");
}

#[test]
fn the_replacement_diff_shows_a_mode_change_and_a_new_or_removed_file() {
    let (folder, home) = (Folder::new(), tempfile::tempdir().unwrap());
    folder.add_hooks_and_drivers();
    let given = as_env(entries_with(none, &HashMap::new(), &neutral_of(home.path(), None)));
    folder.git(&["update-index", "--chmod=+x", "b.dat"], &given);
    std::fs::write(folder.repo().join("n.dat"), "n\n").unwrap();
    folder.git(&["add", "n.dat"], &given);
    folder.git(&["rm", "-q", "--cached", "c.log"], &given);
    let patch = folder.git(&["diff", "--cached"], &given);
    for want in ["diff --git a/b.dat b/b.dat\nold mode 100644\nnew mode 100755", "diff --git a/n.dat b/n.dat\nnew file mode 100644", "diff --git a/c.log b/c.log\ndeleted file mode 100644"] {
        assert!(patch.contains(want), "the patch has {want:?}: {patch}");
    }
}

#[test]
fn an_attributes_file_the_folders_config_names_binds_no_driver_with_the_settings() {
    let (folder, home) = (Folder::new(), tempfile::tempdir().unwrap());
    let script = folder.script();
    let attributes = folder.dir.path().join("attributes");
    std::fs::write(&attributes, "*.dat filter=fa
").unwrap();
    for (key, value) in [("core.attributesFile", slashes(&attributes)), ("filter.fa.clean", format!("sh {script} clean"))] {
        folder.git(&["config", key, &value], &HashMap::new());
    }
    let _ = folder.git(&["config", "--unset", "core.fsmonitor"], &HashMap::new());
    std::fs::write(folder.repo().join("x.dat"), "x
").unwrap();
    folder.forget();
    folder.git(&["add", "x.dat"], &HashMap::new());
    assert_eq!(folder.ran(), vec!["clean".to_string()], "the attributes file the config names binds a driver by itself");
    folder.forget();
    let given = as_env(entries_with(none, &HashMap::new(), &neutral_of(home.path(), None)));
    std::fs::write(folder.repo().join("y.dat"), "y
").unwrap();
    folder.git(&["add", "y.dat"], &given);
    assert_eq!(folder.ran(), Vec::<String>::new(), "with the settings it binds none");
}

/// What the settings do not change: attributes kept in the repository's own git directory still bind a driver, so the
/// result follows the protection of that directory. A later change to that protection flips this test.
#[test]
fn info_attributes_follow_the_git_dir() {
    let (folder, home) = (Folder::new(), tempfile::tempdir().unwrap());
    let script = folder.script();
    let _ = folder.git(&["config", "--unset", "core.fsmonitor"], &HashMap::new());
    let info = folder.repo().join(".git").join("info");
    std::fs::create_dir_all(&info).unwrap();
    std::fs::write(info.join("attributes"), "*.dat filter=fi\n").unwrap();
    folder.git(&["config", "filter.fi.clean", &format!("sh {script} clean")], &HashMap::new());
    let given = as_env(entries_with(none, &HashMap::new(), &neutral_of(home.path(), None)));
    std::fs::write(folder.repo().join("z.dat"), "z\n").unwrap();
    folder.forget();
    folder.git(&["add", "z.dat"], &given);
    assert_eq!(folder.ran(), vec!["clean".to_string()], "the driver bound in the git directory's own attributes runs");
}

#[test]
fn with_no_hooks_directory_git_diff_still_draws_its_patch() {
    let folder = Folder::new();
    folder.add_hooks_and_drivers();
    folder.forget();
    std::fs::write(folder.repo().join("b.dat"), "changed again
").unwrap();
    let given = as_env(entries_with(none, &HashMap::new(), &Neutral { hooks_path: Some("/dev/null".into()), attr_tree: true }));
    let (ok, patch) = folder.diff_with(&given);
    assert!(ok && patch.contains("@@") && patch.contains("+changed again"), "{patch}");
    assert_eq!(folder.ran(), Vec::<String>::new(), "the diff ran nothing of the folder's");
}

#[test]
fn the_script_for_a_distro_finds_the_guards_programs_with_wslpath_and_runs_no_repository_hook() {
    let guard = "#!/bin/sh\n# gh-agent publish guard: written by gh-agent 0.20.0; do not edit\ninput=$(cat)\nnode='C:/Program Files/nodejs/node.exe'\ncli='c:/Users/me/gh-agent.js'\nif [ -f \"$node\" ] && [ -f \"$cli\" ]; then\n  feed | \"$node\" \"$cli\" pre-push \"$1\" \"$2\" || exit $?\nelse\n  feed | gh-agent pre-push \"$1\" \"$2\" || exit $?\nfi\nfeed | \"$(dirname \"$0\")/_delegate\" pre-push \"$@\"\n";
    let here = shared_folder_hooks::pre_push_script(Some(guard), false);
    let distro = shared_folder_hooks::pre_push_script(Some(guard), true);
    for script in [&here, &distro] {
        assert!(!script.contains("_delegate"), "no repository hook is run");
        assert!(script.contains("gh-agent publish guard"), "the guard's scan stays");
        assert!(script.contains("filter=lfs"), "the LFS check is in");
    }
    assert!(here.contains("node='C:/Program Files/nodejs/node.exe'"));
    assert!(distro.contains("node=$(wslpath -u 'C:/Program Files/nodejs/node.exe' 2>/dev/null)") && distro.contains("cli=$(wslpath -u 'c:/Users/me/gh-agent.js' 2>/dev/null)"), "{distro}");
    assert!(distro.contains("command -v gh-agent"), "a distro with no gh-agent says so and goes ahead");
    let bare = shared_folder_hooks::pre_push_script(None, false);
    assert!(bare.starts_with("#!/bin/sh\ninput=$(cat)\n") && !bare.contains("_delegate"));
}

#[test]
fn the_git_version_is_read_from_its_first_line_and_attr_tree_needs_2_43() {
    assert_eq!(parse_git_version("git version 2.52.0.windows.1\n"), Some((2, 52)));
    assert_eq!(parse_git_version("git version 2.39.5"), Some((2, 39)));
    assert_eq!(parse_git_version("something else"), None);
    assert!(attr_tree_for(Some((2, 43)), "test-a") && attr_tree_for(Some((3, 0)), "test-b"));
    assert!(!attr_tree_for(Some((2, 42)), "test-c") && !attr_tree_for(None, "test-d"));
    // Below it the other settings are still given and `attr.tree` is not.
    let below = as_env(entries_with(none, &HashMap::new(), &Neutral { hooks_path: Some("/h".into()), attr_tree: false }));
    assert_eq!(value_of(&below, "core.hooksPath").as_deref(), Some("/h"));
    assert_eq!(value_of(&below, "diff.external").as_deref(), Some("sh '/h/_diff'"));
    assert!(value_of(&below, "attr.tree").is_none());
    let at = as_env(entries_with(none, &HashMap::new(), &Neutral { hooks_path: None, attr_tree: true }));
    assert_eq!(value_of(&at, "attr.tree").as_deref(), Some(EMPTY_TREE));
}
