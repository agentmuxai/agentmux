// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Makes the build-slot shims win in the shells this wrapper starts.
//!
//! Every Bash call of an agent runs under this process, and bash imports functions from its
//! environment, so exporting `cargo`, `task`, `npm`, `npx` and `docker` as functions that call the
//! shims (`agentmux_common::build_slot::shim_function_env`) puts the slot in front of those
//! tools however the shell's profile ordered the PATH. Without it, a `cargo.exe` in `~/bin`
//! (ahead of the shims' directory in the CLI's shell snapshot) is found first and the slot is
//! skipped: docs/specs/SPEC_BUILD_SLOT_ENFORCEMENT_2026_10_20.md §4.

/// Sets the functions in this process's environment, which the bash it starts inherits.
pub(crate) fn export() {
    for (name, body) in agentmux_common::build_slot::shim_function_env_for_current_user() {
        std::env::set_var(name, body);
    }
}



#[cfg(test)]
mod tests {
    use agentmux_common::win32::NoWindow;

    /// The `gh` function runs plain `gh` without the switch, and with the broker's token (or none)
    /// with it. A fake `agentmux-bashwrap` and `gh` on PATH stand in for the real ones.
    #[test]
    fn the_gh_function_uses_the_brokers_token_or_none() {
        let _guard = crate::test_env_lock::ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let Ok(bash) = crate::bash_wrap::locate_bash() else { return };
        let dir = std::env::temp_dir().join(format!("amx-gh-fn-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let script = |name: &str, body: &str| {
            let p = dir.join(name);
            std::fs::write(&p, format!("#!/bin/sh\n{body}\n")).unwrap();
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
            }
        };
        script("gh", "echo \"gh GH_TOKEN=[$GH_TOKEN] GITHUB_TOKEN=[$GITHUB_TOKEN] args=$*\"");
        let run = |broker: &str, bashwrap_prints: &str, inherited: &str| {
            // The text guard passes the arguments through and says ok; the token helper prints `bashwrap_prints`.
            script(
                "agentmux-bashwrap",
                &format!("case \"$1\" in github-text-guard) shift; shift; for a in \"$@\"; do printf '%s\\0' \"$a\"; done; printf 'ok\\0';; github-token) printf '%s' '{bashwrap_prints}';; esac"),
            );
            let path = std::env::join_paths(std::iter::once(dir.clone()).chain(std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default()))).unwrap();
            let mut cmd = std::process::Command::new(&bash);
            cmd.args(["-c", "gh pr list"])
                .env(agentmux_common::github_broker_shim::GH_FUNCTION_NAME, agentmux_common::github_broker_shim::GH_FUNCTION_BODY)
                .env("PATH", path)
                .env("AGENTMUX_GITHUB_BROKER", broker)
                .env("GH_TOKEN", inherited);
            cmd.no_window();
            let out = cmd.output().unwrap();
            String::from_utf8_lossy(&out.stdout).trim().to_string()
        };
        // No switch: plain gh, with whatever the environment has.
        assert_eq!(run("", "ghs_X", "mine"), "gh GH_TOKEN=[mine] GITHUB_TOKEN=[] args=pr list");
        // The switch and a token: that token, for both names.
        assert_eq!(run("1", "ghs_X", "mine"), "gh GH_TOKEN=[ghs_X] GITHUB_TOKEN=[ghs_X] args=pr list");
        // The switch and no token: none, not the one the environment carried.
        assert_eq!(run("1", "", "mine"), "gh GH_TOKEN=[] GITHUB_TOKEN=[] args=pr list");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// In a container, a command the `github-container` step does not handle (it answers 3) goes on to `gh` even in a
    /// script run with `set -e`; one it handled (0) or refused (1) stops there with that answer.
    #[test]
    fn a_container_step_that_does_not_handle_a_command_lets_it_run_even_under_errexit() {
        let _guard = crate::test_env_lock::ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let Ok(bash) = crate::bash_wrap::locate_bash() else { return };
        let dir = std::env::temp_dir().join(format!("amx-gh-container-fn-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let script = |name: &str, body: &str| {
            let p = dir.join(name);
            std::fs::write(&p, format!("#!/bin/sh\n{body}\n")).unwrap();
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
            }
        };
        script("gh", "echo \"gh args=$*\"");
        script(
            "agentmux-bashwrap",
            "case \"$1\" in github-container) echo container-step; exit \"$FAKE_CONTAINER_EXIT\";; github-text-guard) shift; shift; for a in \"$@\"; do printf '%s\\0' \"$a\"; done; printf 'ok\\0';; github-token) printf 'ghs_X';; esac",
        );
        let posix_dir = {
            let d = dir.to_string_lossy().replace(std::path::MAIN_SEPARATOR, "/");
            match d.split_once(':') {
                Some((drive, rest)) if drive.len() == 1 => format!("/{}{rest}", drive.to_ascii_lowercase()),
                _ => d,
            }
        };
        let run = |exit: &str| {
            let mut cmd = std::process::Command::new(&bash);
            cmd.args(["-c", &format!("set -e; PATH='{posix_dir}':\"$PATH\"; gh api repos/o/r/pulls; echo after")])
                .env(agentmux_common::github_broker_shim::GH_FUNCTION_NAME, agentmux_common::github_broker_shim::GH_FUNCTION_BODY)
                .env("AGENTMUX_GITHUB_BROKER", "1")
                .env("AGENTMUX_IN_CONTAINER", "1")
                .env("FAKE_CONTAINER_EXIT", exit);
            cmd.no_window();
            let out = cmd.output().unwrap();
            (String::from_utf8_lossy(&out.stdout).replace('\r', ""), out.status.code())
        };
        let (out, code) = run("3");
        assert!(out.contains("gh args=api repos/o/r/pulls") && out.contains("after"), "{out:?} {code:?}");
        let (out, code) = run("0");
        assert!(out.contains("container-step") && !out.contains("gh args="), "{out:?} {code:?}");
        let (out, code) = run("1");
        assert!(!out.contains("gh args=") && !out.contains("after"), "{out:?} {code:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A repository flag in front of the command word (`gh -R o/r pr merge 7`) does not hide the command from the container
    /// step or from the text check: both read the command word after it.
    #[test]
    fn a_repository_flag_in_front_of_the_command_still_reaches_the_container_step_and_the_text_check() {
        let _guard = crate::test_env_lock::ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let Ok(bash) = crate::bash_wrap::locate_bash() else { return };
        let dir = std::env::temp_dir().join(format!("amx-gh-lead-repo-fn-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let script = |name: &str, body: &str| {
            let p = dir.join(name);
            std::fs::write(&p, format!("#!/bin/sh\n{body}\n")).unwrap();
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
            }
        };
        script("gh", "echo \"gh args=$*\"");
        // The container step handles every command it is asked about; the text check refuses a body it is shown.
        script(
            "agentmux-bashwrap",
            "case \"$1\" in github-container) echo container-step; exit 0;; github-text-guard) shift; shift; case \"$*\" in *SECRET*) echo text-refused >&2; printf 'refused\\0'; exit 1;; esac; for a in \"$@\"; do printf '%s\\0' \"$a\"; done; printf 'ok\\0';; github-token) printf 'ghs_X';; esac",
        );
        let posix_dir = {
            let d = dir.to_string_lossy().replace(std::path::MAIN_SEPARATOR, "/");
            match d.split_once(':') {
                Some((drive, rest)) if drive.len() == 1 => format!("/{}{rest}", drive.to_ascii_lowercase()),
                _ => d,
            }
        };
        let run = |command: &str| {
            let mut cmd = std::process::Command::new(&bash);
            cmd.args(["-c", &format!("PATH='{posix_dir}':\"$PATH\"; {command}")])
                .env(agentmux_common::github_broker_shim::GH_FUNCTION_NAME, agentmux_common::github_broker_shim::GH_FUNCTION_BODY)
                .env("AGENTMUX_GITHUB_BROKER", "1")
                .env("AGENTMUX_IN_CONTAINER", "1");
            cmd.no_window();
            let out = cmd.output().unwrap();
            (String::from_utf8_lossy(&out.stdout).replace('\r', ""), out.status.code())
        };
        for lead in ["-R o/r", "--repo o/r", "--repo=o/r", "-Ro/r"] {
            let (out, _) = run(&format!("gh {lead} pr merge 7 --squash"));
            assert!(out.contains("container-step") && !out.contains("gh args="), "{lead}: {out:?}");
            let (out, _) = run(&format!("gh {lead} release create v1"));
            assert!(out.contains("container-step"), "{lead}: {out:?}");
            // `gh push-workflows` is not gh's: the container step takes it, and real gh never sees it.
            let (out, _) = run(&format!("gh {lead} push-workflows --reason 'fix the cron'"));
            assert!(out.contains("container-step") && !out.contains("gh args="), "{lead}: {out:?}");
            // The text check sees the body whichever way the repository is named.
            let (out, code) = run(&format!("gh {lead} issue create --body SECRET"));
            assert!(!out.contains("gh args=") && code != Some(0), "{lead}: {out:?} {code:?}");
            // A command the container step does not take runs as before.
            let (out, _) = run(&format!("gh {lead} pr list"));
            assert!(!out.contains("container-step") && out.contains("gh args="), "{lead}: {out:?}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The `git` function asks `git-env` before a push or a commit: a refusal stops git, what it
    /// prints becomes the command's environment, and every other git command is plain `git`. The
    /// `gh` function gives `gh pr create` the arguments `github-owner-tag` prints.
    #[test]
    fn the_git_function_follows_git_env_and_the_gh_function_takes_the_owner_tag_arguments() {
        let _guard = crate::test_env_lock::ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let Ok(bash) = crate::bash_wrap::locate_bash() else { return };
        let dir = std::env::temp_dir().join(format!("amx-git-fn-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let script = |name: &str, body: &str| {
            let p = dir.join(name);
            std::fs::write(&p, format!("#!/bin/sh\n{body}\n")).unwrap();
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
            }
        };
        script("git", "echo \"git AUTHOR=[$GIT_AUTHOR_NAME] OWNER=[$AGENTMUX_OWNER_GITHUB_ID] args=$*\"");
        script("gh", "echo \"gh args=$*\"");
        // What the real helper prints: the refusal, the environment lines, the arguments with a NUL after each.
        script(
            "agentmux-bashwrap",
            r#"case "$1" in
git-env)
  if [ -n "$FAKE_REFUSE" ]; then echo 'agentmux: refused' >&2; exit 1; fi
  if [ -n "$FAKE_ENV" ]; then printf 'GIT_AUTHOR_NAME=muxagent[bot]\nAGENTMUX_OWNER_GITHUB_ID=42\n'; fi;;
github-owner-tag)
  shift; shift
  for a in "$@"; do printf '%s\0' "$a"; done
  printf '%s\0' --tagged;;
github-text-guard)
  shift; shift
  # The real helper decides which commands send text; this one refuses those with a body or `api`.
  case "$*" in
  *--body*|api\ *)
    if [ "$FAKE_TEXT" = refuse ]; then echo 'agentmux: text refused' >&2; printf 'refused\0'; exit 1; fi
    if [ "$FAKE_TEXT" = silent ]; then exit 0; fi;;
  esac
  for a in "$@"; do printf '%s\0' "$a"; done
  if [ "$FAKE_TEXT" = rewrite ]; then printf '%s\0' --rewritten; fi
  printf 'ok\0';;
github-token) printf 'ghs_X';;
esac"#,
        );
        let path = std::env::join_paths(std::iter::once(dir.clone()).chain(std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default()))).unwrap();
        // The stand-ins go first on the shell's own PATH: on Windows a bash started with a PATH of
        // Windows paths puts Git's `mingw64/bin` (the real `git`) ahead of it.
        let posix_dir = {
            let d = dir.to_string_lossy().replace(std::path::MAIN_SEPARATOR, "/");
            match d.split_once(':') {
                Some((drive, rest)) if drive.len() == 1 => format!("/{}{rest}", drive.to_ascii_lowercase()),
                _ => d,
            }
        };
        let run = |command: &str, broker: &str, refuse: &str, env: &str| {
            let mut cmd = std::process::Command::new(&bash);
            cmd.args(["-c", &format!("PATH='{posix_dir}':\"$PATH\"; {command}")])
                .env(agentmux_common::github_broker_shim::GIT_FUNCTION_NAME, agentmux_common::github_broker_shim::GIT_FUNCTION_BODY)
                .env(agentmux_common::github_broker_shim::GH_FUNCTION_NAME, agentmux_common::github_broker_shim::GH_FUNCTION_BODY)
                .env("PATH", &path)
                .env("AGENTMUX_GITHUB_BROKER", broker)
                .env("FAKE_REFUSE", refuse)
                .env("FAKE_ENV", env)
                // This test may itself run under an agent's git setup.
                .env_remove("GIT_AUTHOR_NAME")
                .env_remove("AGENTMUX_OWNER_GITHUB_ID");
            cmd.no_window();
            let out = cmd.output().unwrap();
            // Shown when an assertion below fails.
            eprintln!("`{command}` (broker {broker:?}) exited {:?}, stderr: {}", out.status.code(), String::from_utf8_lossy(&out.stderr));
            (String::from_utf8_lossy(&out.stdout).trim().to_string(), out.status.code())
        };
        // A commit with the switch runs with what git-env printed.
        assert_eq!(run("git commit -m 'a b'", "1", "", "1").0, "git AUTHOR=[muxagent[bot]] OWNER=[42] args=commit -m a b");
        // git-env printing nothing leaves the commit as it is.
        assert_eq!(run("git commit -m x", "1", "", "").0, "git AUTHOR=[] OWNER=[] args=commit -m x");
        // A refusal stops git, and its status is the command's.
        assert_eq!(run("git push --no-verify", "1", "1", ""), (String::new(), Some(1)));
        // Other git commands, and every command without the switch, are plain git.
        assert_eq!(run("git status", "1", "1", "1").0, "git AUTHOR=[] OWNER=[] args=status");
        assert_eq!(run("git commit -m x", "", "1", "1").0, "git AUTHOR=[] OWNER=[] args=commit -m x");
        // `gh pr create` runs with the arguments the owner-tag helper gave; `gh pr list` with its own.
        assert_eq!(run("gh pr create --body x", "1", "", "").0, "gh args=pr create --body x --tagged");
        assert_eq!(run("gh pr list", "1", "", "").0, "gh args=pr list");
        // What a gh command sends goes through the text guard first: a refusal stops gh (nothing
        // runs, its status is the command's), arguments the guard rewrote (a stdin body handed on as
        // a file) are the ones gh gets, and a guard that says nothing means the text was not checked.
        assert_eq!(run("FAKE_TEXT=refuse gh pr comment 3 --body x", "1", "", ""), (String::new(), Some(1)));
        assert_eq!(run("FAKE_TEXT=refuse gh api repos/o/r/issues", "1", "", ""), (String::new(), Some(1)));
        assert_eq!(run("FAKE_TEXT=rewrite gh issue comment 3 --body x", "1", "", "").0, "gh args=issue comment 3 --body x --rewritten");
        // pr create gets the rewritten arguments and then the owner tag.
        assert_eq!(run("FAKE_TEXT=rewrite gh pr create --body x", "1", "", "").0, "gh args=pr create --body x --rewritten --tagged");
        let (said, code) = run("FAKE_TEXT=silent gh pr comment 3 --body x", "1", "", "");
        assert_eq!((said.as_str(), code), ("", Some(1)));
        // An empty argument and one with a newline arrive whole.
        assert_eq!(run("gh issue comment 3 --body '' --title $'a
b'", "1", "", "").0, "gh args=issue comment 3 --body  --title a
b");
        // Commands that send no text, and every command without the switch, skip the guard.
        assert_eq!(run("FAKE_TEXT=refuse gh pr view 3", "1", "", "").0, "gh args=pr view 3");
        assert_eq!(run("FAKE_TEXT=refuse gh repo view", "1", "", "").0, "gh args=repo view");
        assert_eq!(run("FAKE_TEXT=refuse gh pr comment 3 --body x", "", "", "").0, "gh args=pr comment 3 --body x");
        // `gh auth status` says how gh is signed in, not "not logged in"; without the switch it is plain gh.
        let (said, code) = run("gh auth status", "1", "", "");
        assert!(said.starts_with("github.com") && said.contains("per repository") && !said.contains("gh args="), "{said}");
        assert_eq!(code, Some(0));
        assert_eq!(run("gh auth status", "", "", "").0, "gh args=auth status");
        // With flags it is gh's own output, which a caller may parse.
        assert_eq!(run("gh auth status --json hosts", "1", "", "").0, "gh args=auth status --json hosts");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A variable set with `std::env::set_var` under the name bash uses for exported functions
    /// reaches a bash started afterwards as a function (the mechanism `export` relies on).
    #[test]
    fn an_exported_function_variable_reaches_a_child_bash() {
        let _guard = crate::test_env_lock::ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let Ok(bash) = crate::bash_wrap::locate_bash() else { return };
        std::env::set_var("BASH_FUNC_agentmux_probe%%", "() {  echo from-function \"$@\"\n}");
        let mut cmd = std::process::Command::new(bash);
        cmd.args(["-c", "agentmux_probe a b"]);
        cmd.no_window();
        let out = cmd.output().unwrap();
        std::env::remove_var("BASH_FUNC_agentmux_probe%%");
        assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "from-function a b");
    }
}
