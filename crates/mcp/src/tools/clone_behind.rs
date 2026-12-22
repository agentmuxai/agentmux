// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! One line in a `Tasks` claim answer: whether the agent's own clone of the task's repository is behind
//! GitHub. A remote-tracking ref moves only when someone fetches, so an agent can start a task from an old
//! `origin/main` and nothing shows the gap (Wishlist 53). The check is read-only: it finds the clone in the
//! agent's own workspace, asks the remote for its default branch's tip with one `git ls-remote`, and compares
//! it with the clone's `refs/remotes/origin/<branch>`. It never fetches, pulls or changes anything, never
//! looks outside the agent's workspace, and never fails the claim: every outcome is one line of words.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// All of the check, clone search included. The claim waits no longer than this for it.
pub(super) const BUDGET: Duration = Duration::from_secs(3);
/// Folders looked at in the workspace's first level, so a workspace of many folders stays cheap.
const MAX_FOLDERS: usize = 60;

/// The line for a claim of a task of `repo` (`owner/name`), looked for under `workdir`. Runs `git`, so it is
/// moved off the async runtime; the whole of it ends within [`BUDGET`] (plus the time to kill a child).
pub(super) async fn clone_line(repo: &str, workdir: PathBuf) -> String {
    let repo = repo.to_string();
    let r = repo.clone();
    tokio::task::spawn_blocking(move || behind_line(&r, &workdir, Deadline::in_(BUDGET)))
        .await
        .unwrap_or_else(|_| could_not(&repo, "the check stopped"))
}

/// The claim's own words about a clone of `repo` under `workdir`, within `deadline`.
pub(super) fn behind_line(repo: &str, workdir: &Path, deadline: Deadline) -> String {
    let Some(want) = normalise_repo(repo) else { return String::new() };
    let Some(clone) = find_clone(workdir, &want, &deadline) else {
        return if deadline.passed() {
            could_not(repo, "timed out looking for it")
        } else {
            format!("No clone of {repo} found in your workspace, so it was not checked against GitHub.")
        };
    };
    match compare(&clone, &deadline) {
        Ok(Standing::UpToDate { branch }) => {
            format!("Your clone of {repo} is up to date with GitHub's {branch} (origin/{branch} matches).")
        }
        Ok(Standing::Behind { branch, by }) => {
            let how = match by {
                Some(1) => "1 commit behind".to_string(),
                Some(n) => format!("{n} commits behind"),
                None => "behind".to_string(),
            };
            format!(
                "Your clone's origin/{branch} is {how} GitHub's {branch} ({}): git fetch origin first.",
                clone.display()
            )
        }
        Err(why) => could_not(repo, &why),
    }
}

fn could_not(repo: &str, why: &str) -> String {
    format!("Could not check whether your clone of {repo} is behind GitHub ({why}).")
}

#[derive(Debug, PartialEq, Eq)]
enum Standing {
    UpToDate { branch: String },
    /// `by`: how many commits, when the tip's objects are already in the clone; else not counted.
    Behind { branch: String, by: Option<u64> },
}

fn compare(clone: &Path, deadline: &Deadline) -> Result<Standing, String> {
    let out = git(clone, &["ls-remote", "--symref", "origin", "HEAD"], deadline)?;
    let (branch, remote) = parse_head(&out).ok_or_else(|| "GitHub named no default branch".to_string())?;
    let local = git(clone, &["rev-parse", "--verify", "--quiet", &format!("refs/remotes/origin/{branch}")], deadline)
        .map(|s| s.trim().to_string())
        .map_err(|_| format!("the clone has no origin/{branch}"))?;
    if local == remote {
        return Ok(Standing::UpToDate { branch });
    }
    // The remote tip's objects are in the clone only when something fetched them (a branch of its own, say):
    // then the count is one cheap command, else it is not counted (counting would need a fetch).
    let by = git(clone, &["cat-file", "-e", &format!("{remote}^{{commit}}")], deadline)
        .ok()
        .and_then(|_| git(clone, &["rev-list", "--count", &format!("{local}..{remote}")], deadline).ok())
        .and_then(|n| n.trim().parse::<u64>().ok());
    if by == Some(0) {
        // The clone is ahead of, or level with, what GitHub has: not behind.
        return Ok(Standing::UpToDate { branch });
    }
    Ok(Standing::Behind { branch, by })
}

/// `ref: refs/heads/main\tHEAD` and `<sha>\tHEAD` (`git ls-remote --symref origin HEAD`) → (`main`, sha).
fn parse_head(out: &str) -> Option<(String, String)> {
    let mut branch = None;
    let mut sha = None;
    for line in out.lines() {
        if let Some(rest) = line.strip_prefix("ref: refs/heads/") {
            branch = rest.split('\t').next().map(str::to_string);
        } else if let Some((s, name)) = line.split_once('\t') {
            if name == "HEAD" && s.len() >= 40 && s.bytes().all(|b| b.is_ascii_hexdigit()) {
                sha = Some(s.to_ascii_lowercase());
            }
        }
    }
    let branch = branch.filter(|b| !b.is_empty() && !b.contains(char::is_whitespace))?;
    Some((branch, sha?))
}

/// `owner/name` of a GitHub address in any of its forms, lower case, else `None`: a remote on any other
/// host is not matched (the task names a GitHub repository).
pub(super) fn github_repo_of(url: &str) -> Option<String> {
    let url = url.trim();
    let rest = ["https://", "http://", "ssh://", "git://"]
        .iter()
        .find_map(|p| url.strip_prefix(p))
        .map(|r| r.split_once('@').map_or(r, |(_, host)| host)) // user@ or user:token@ before the host
        .map(|r| r.replacen('/', "\u{0}", 1))
        .or_else(|| url.split_once('@').map(|(_, r)| r.replacen(':', "\u{0}", 1)))?; // git@github.com:o/r
    let (host, path) = rest.split_once('\u{0}')?;
    if !host.eq_ignore_ascii_case("github.com") && !host.eq_ignore_ascii_case("www.github.com") {
        return None;
    }
    normalise_repo(path.trim_end_matches('/').trim_end_matches(".git"))
}

/// `Owner/Name` or `owner/name.git` → `owner/name`; `None` unless it is exactly two clean parts.
fn normalise_repo(s: &str) -> Option<String> {
    let s = s.trim().trim_end_matches(".git");
    let (owner, name) = s.split_once('/')?;
    let ok = |p: &str| !p.is_empty() && p.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'));
    (ok(owner) && ok(name)).then(|| format!("{}/{}", owner.to_ascii_lowercase(), name.to_ascii_lowercase()))
}

/// The agent's clone of `want` (`owner/name`): `workdir` itself, else a folder one level under it, whose
/// `origin` is that GitHub repository. The first in name order, so the answer is the same each time.
fn find_clone(workdir: &Path, want: &str, deadline: &Deadline) -> Option<PathBuf> {
    let is_clone = |dir: &Path| {
        dir.join(".git").exists()
            && git(dir, &["config", "--get", "remote.origin.url"], deadline)
                .ok()
                .and_then(|u| github_repo_of(&u))
                .is_some_and(|r| r == want)
    };
    if is_clone(workdir) {
        return Some(workdir.to_path_buf());
    }
    let mut folders: Vec<PathBuf> = std::fs::read_dir(workdir)
        .ok()?
        .filter_map(|e| e.ok())
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
        .map(|e| e.path())
        .collect();
    folders.sort();
    folders.into_iter().take(MAX_FOLDERS).find(|d| !deadline.passed() && is_clone(d))
}

/// A point in time the whole check must end by.
#[derive(Clone, Copy)]
pub(super) struct Deadline(Instant);

impl Deadline {
    pub(super) fn in_(d: Duration) -> Self {
        Deadline(Instant::now() + d)
    }
    fn passed(&self) -> bool {
        Instant::now() >= self.0
    }
}

/// `git <args>` in `dir`, its output. Never prompts for a credential; killed at the deadline. The agent's own
/// environment is kept, so a credential helper set there (the container's GitHub sign-in) is the one used.
fn git(dir: &Path, args: &[&str], deadline: &Deadline) -> Result<String, String> {
    let mut cmd = Command::new("git");
    cmd.arg("-C")
        .arg(dir)
        .args(args)
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GCM_INTERACTIVE", "never")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use agentmux_common::win32::NoWindow;
        cmd.no_window();
    }
    let mut child = cmd.spawn().map_err(|e| {
        if e.kind() == std::io::ErrorKind::NotFound { "git is not installed".to_string() } else { format!("can't run git: {e}") }
    })?;
    let status = loop {
        match child.try_wait() {
            Ok(Some(s)) => break s,
            Ok(None) if !deadline.passed() => std::thread::sleep(Duration::from_millis(20)),
            Ok(None) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!("no answer within {} s", BUDGET.as_secs()));
            }
            Err(e) => return Err(format!("git: {e}")),
        }
    };
    use std::io::Read;
    let (mut out, mut err) = (String::new(), String::new());
    if let Some(mut s) = child.stdout.take() {
        let _ = s.read_to_string(&mut out);
    }
    if let Some(mut s) = child.stderr.take() {
        let _ = s.read_to_string(&mut err);
    }
    if status.success() {
        Ok(out)
    } else {
        // The first line git gives, without a path or address that could carry a credential.
        let first = err.lines().next().unwrap_or("").trim();
        Err(if first.is_empty() { format!("git {} failed", args[0]) } else { short_reason(first) })
    }
}

/// A git error line cut to what is safe and short to show an agent: nothing git quotes (an address or a
/// path, which may carry a token or a user name) and no word that looks like one.
fn short_reason(line: &str) -> String {
    let unquoted: String = line
        .split('\'')
        .enumerate()
        .map(|(i, part)| if i % 2 == 1 { "<address>" } else { part })
        .collect();
    let words: Vec<&str> = unquoted
        .split_whitespace()
        .map(|w| if w.contains("://") || w.contains('@') { "<address>" } else { w })
        .collect();
    words.join(" ").chars().take(120).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(dir: &Path, args: &[&str]) -> String {
        let o = Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(["-c", "user.name=t", "-c", "user.email=t@example.invalid", "-c", "commit.gpgsign=false", "-c", "init.defaultBranch=main"])
            .args(args)
            .output()
            .unwrap();
        assert!(o.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&o.stderr));
        String::from_utf8_lossy(&o.stdout).trim().to_string()
    }

    fn fwd(p: &Path) -> String {
        p.to_string_lossy().replace('\\', "/")
    }

    /// A bare "GitHub" with one commit, and a workspace holding a clone of it whose origin is written as the
    /// GitHub address `https://github.com/Own/Repo.git` (rewritten to the bare folder by `insteadOf`).
    struct World {
        _tmp: tempfile::TempDir,
        bare: PathBuf,
        work: PathBuf,
        clone: PathBuf,
    }

    fn world() -> World {
        let tmp = tempfile::tempdir().unwrap();
        let bare = tmp.path().join("github.git");
        let seed = tmp.path().join("seed");
        let work = tmp.path().join("workspace");
        std::fs::create_dir_all(&work).unwrap();
        run(tmp.path(), &["init", "-q", "--bare", "-b", "main", &fwd(&bare)]);
        run(tmp.path(), &["init", "-q", "-b", "main", &fwd(&seed)]);
        std::fs::write(seed.join("a"), "1").unwrap();
        run(&seed, &["add", "a"]);
        run(&seed, &["commit", "-q", "-m", "one"]);
        run(&seed, &["push", "-q", &fwd(&bare), "main"]);
        run(&bare, &["symbolic-ref", "HEAD", "refs/heads/main"]);
        let clone = work.join("repo");
        run(tmp.path(), &["clone", "-q", &fwd(&bare), &fwd(&clone)]);
        let web = "https://github.com/Own/Repo.git";
        run(&clone, &["remote", "set-url", "origin", web]);
        run(&clone, &["config", &format!("url.{}.insteadOf", fwd(&bare)), web]);
        World { _tmp: tmp, bare, work, clone }
    }

    /// GitHub gets a commit the clone has not fetched.
    fn advance(w: &World) {
        let other = w.work.parent().unwrap().join("other");
        run(w.work.parent().unwrap(), &["clone", "-q", &fwd(&w.bare), &fwd(&other)]);
        std::fs::write(other.join("b"), "2").unwrap();
        run(&other, &["add", "b"]);
        run(&other, &["commit", "-q", "-m", "two"]);
        run(&other, &["push", "-q", "origin", "main"]);
    }

    fn line(w: &World, repo: &str) -> String {
        behind_line(repo, &w.work, Deadline::in_(Duration::from_secs(20)))
    }

    #[test]
    fn github_addresses_in_every_form_name_one_repository_and_others_name_none() {
        for url in [
            "https://github.com/Own/Repo.git",
            "https://github.com/own/repo",
            "https://github.com/own/repo/",
            "https://user:tok@github.com/own/repo.git",
            "git@github.com:own/repo.git",
            "ssh://git@github.com/own/repo.git",
            "https://www.github.com/own/repo",
        ] {
            assert_eq!(github_repo_of(url).as_deref(), Some("own/repo"), "{url}");
        }
        for url in ["https://gitlab.com/own/repo.git", "git@bitbucket.org:own/repo.git", "/srv/git/repo.git", "C:/x/repo", "", "https://github.com/own", "https://github.com/a/b/c"] {
            assert_eq!(github_repo_of(url), None, "{url}");
        }
    }

    #[test]
    fn the_default_branch_and_tip_are_read_from_ls_remote() {
        let out = "ref: refs/heads/trunk\tHEAD\n0123456789abcdef0123456789abcdef01234567\tHEAD\n";
        assert_eq!(parse_head(out), Some(("trunk".to_string(), "0123456789abcdef0123456789abcdef01234567".to_string())));
        assert_eq!(parse_head(""), None, "an empty remote");
        assert_eq!(parse_head("0123456789abcdef0123456789abcdef01234567\tHEAD\n"), None, "no branch named");
    }

    #[test]
    fn a_git_error_shown_to_the_agent_carries_no_address() {
        let s = short_reason("fatal: unable to access 'https://user:tok@github.com/o/r.git/': Could not resolve host");
        assert!(!s.contains("tok") && !s.contains("github"), "{s}");
        let p = short_reason("fatal: '/home/me/secret dir/x.git' does not appear to be a git repository");
        assert_eq!(p, "fatal: <address> does not appear to be a git repository");
    }

    #[test]
    fn a_clone_that_has_what_github_has_is_up_to_date() {
        let w = world();
        let l = line(&w, "own/repo");
        assert!(l.contains("up to date") && l.contains("main"), "{l}");
        assert!(line(&w, "Own/Repo").contains("up to date"), "the repository name is not case sensitive");
    }

    #[test]
    fn a_clone_that_has_not_fetched_is_told_to_fetch_and_nothing_is_fetched() {
        let w = world();
        advance(&w);
        let before = run(&w.clone, &["rev-parse", "origin/main"]);
        let l = line(&w, "own/repo");
        assert!(l.contains("origin/main is behind GitHub's main") && l.contains("git fetch origin first"), "{l}");
        assert_eq!(run(&w.clone, &["rev-parse", "origin/main"]), before, "the check changed the clone");
        assert_eq!(run(&w.clone, &["rev-list", "--all", "--count"]), "1", "no objects were fetched");
    }

    #[test]
    fn the_commits_are_counted_when_their_objects_are_already_in_the_clone() {
        let w = world();
        advance(&w);
        // Objects come in on a branch of their own; origin/main stays where it was.
        run(&w.clone, &["fetch", "-q", &fwd(&w.bare), "+refs/heads/main:refs/heads/seen"]);
        let l = line(&w, "own/repo");
        assert!(l.contains("origin/main is 1 commit behind GitHub's main"), "{l}");
    }

    #[test]
    fn a_clone_ahead_of_github_is_not_behind() {
        let w = world();
        std::fs::write(w.clone.join("c"), "3").unwrap();
        run(&w.clone, &["add", "c"]);
        run(&w.clone, &["commit", "-q", "-m", "local"]);
        run(&w.clone, &["update-ref", "refs/remotes/origin/main", "HEAD"]); // as if it had pushed
        let l = line(&w, "own/repo");
        assert!(l.contains("up to date"), "{l}");
    }

    #[test]
    fn a_diverged_clone_is_counted_by_what_it_lacks() {
        let w = world();
        std::fs::write(w.clone.join("c"), "3").unwrap();
        run(&w.clone, &["add", "c"]);
        run(&w.clone, &["commit", "-q", "-m", "local"]);
        run(&w.clone, &["update-ref", "refs/remotes/origin/main", "HEAD"]);
        advance(&w);
        run(&w.clone, &["fetch", "-q", &fwd(&w.bare), "+refs/heads/main:refs/heads/seen"]);
        let l = line(&w, "own/repo");
        assert!(l.contains("origin/main is 1 commit behind GitHub's main"), "{l}");
    }

    #[test]
    fn no_clone_of_that_repository_is_said_so() {
        let w = world();
        let l = line(&w, "own/other");
        assert!(l.starts_with("No clone of own/other found in your workspace"), "{l}");
    }

    #[test]
    fn a_clone_of_a_remote_that_is_not_github_is_not_taken_for_it() {
        let w = world();
        run(&w.clone, &["remote", "set-url", "origin", "https://gitlab.com/own/repo.git"]);
        let l = line(&w, "own/repo");
        assert!(l.starts_with("No clone of own/repo found"), "{l}");
    }

    #[test]
    fn the_workspace_may_itself_be_the_clone() {
        let w = world();
        let l = behind_line("own/repo", &w.clone, Deadline::in_(Duration::from_secs(20)));
        assert!(l.contains("up to date"), "{l}");
    }

    #[test]
    fn an_unreachable_remote_is_could_not_check_with_a_reason_and_no_address() {
        let w = world();
        run(&w.clone, &["config", "--unset-all", &format!("url.{}.insteadOf", fwd(&w.bare))]);
        run(&w.clone, &["config", "url./no/such/place.git.insteadOf", "https://github.com/Own/Repo.git"]);
        let l = line(&w, "own/repo");
        assert!(l.starts_with("Could not check whether your clone of own/repo is behind GitHub ("), "{l}");
        assert!(!l.contains("github.com") && !l.contains("/no/such"), "{l}");
    }

    #[test]
    fn a_check_past_its_deadline_gives_up_with_a_reason() {
        let w = world();
        let gone = Deadline(Instant::now() - Duration::from_secs(1));
        let l = behind_line("own/repo", &w.work, gone);
        assert!(l.starts_with("Could not check") && l.contains("timed out"), "{l}");
    }

    #[test]
    fn a_task_with_no_repository_adds_nothing() {
        let w = world();
        assert_eq!(behind_line("", &w.work, Deadline::in_(Duration::from_secs(5))), "");
        assert_eq!(behind_line("not a repo", &w.work, Deadline::in_(Duration::from_secs(5))), "");
    }
}
