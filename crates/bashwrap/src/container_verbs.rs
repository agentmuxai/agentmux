// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The `gh` commands a container agent cannot run with its own token, and what it does instead.
//!
//! A container's GitHub token reads contents and writes pull requests, issues and the rest; it cannot write contents.
//! Two kinds of `gh` command need that:
//!
//! - `gh pr merge` merges a pull request. srv does it for the container (`POST /api/v1/github/pr-merge`) with the
//!   host's `gh-agent`, from a repository, a number and three options. Anything else a merge takes is refused here,
//!   with what to do.
//! - A raw `gh api` write that changes a ref, a tag, a release or a file (`DELETE .../git/refs/heads/x`, `PUT
//!   .../contents/f`, `POST .../releases`) would only fail at GitHub with "Resource not accessible by integration". It
//!   is refused here instead, naming the command that does the job: `git push`, `gh pr merge --delete-branch`.
//!
//! - `gh push-workflows --reason "<why>"` is not a `gh` command: it asks srv (`POST /api/v1/github/workflow-grant`) to let this
//!   agent's `git push` change `.github/workflows` in one repository for ten minutes. GitHub refuses such a push for a token
//!   without workflows write, which is every agent's unless the person listed it; this is the reasoned, recorded way to ask
//!   for the one push, like `gh-agent sudo`. `--end` ends it early.
//!
//! `github-container -- <gh args>` is what the `gh` function calls for a container's command. It exits 0 when it did the
//! job, 1 when it refused or failed (the reason on stderr), and 3 when the command is not one of these and `gh` should
//! run as usual.

use std::time::Duration;

use serde_json::{json, Value};

use crate::github::{default_repo_source, owner_repo_of_path, repo_of_default, repo_of_spec};
use crate::mps_client::WpsClient;

/// srv runs the merge on the host and may wait on GitHub and a merge queue.
const MERGE_TIMEOUT: Duration = Duration::from_secs(100);

/// Exit status meaning "not for this command: run `gh` as usual".
pub const NOT_HANDLED: i32 = 3;

/// A merge as the container asked for it.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Merge {
    pub repo: Option<(String, String)>,
    pub number: u64,
    pub method: Option<&'static str>,
    pub auto: bool,
    pub delete_branch: bool,
}

/// What `gh pr merge <args>` means: a merge srv can do, `Help` for `--help`, or why it cannot be done here.
#[derive(Debug, PartialEq, Eq)]
pub enum Parsed {
    Merge(Merge),
    Help,
}

fn unsupported(flag: &str) -> String {
    format!(
        "srv merges for a container with a fixed set of options (--squash, --merge, --rebase, --auto, --delete-branch, -R); {flag} is not one of them. \
         Merge the pull request without it, or ask your leader"
    )
}

const BY_NUMBER: &str = "name the pull request by its number: gh pr merge <number> (a branch name or the current branch cannot be merged from a container)";

/// `gh pr merge`'s arguments (`args` start with `pr merge`).
pub fn parse_merge(args: &[String]) -> Result<Parsed, String> {
    let mut m = Merge::default();
    let mut positional: Option<&str> = None;
    let mut it = args.iter().skip(2);
    while let Some(a) = it.next() {
        let a = a.as_str();
        let set_method = |m: &mut Merge, name: &'static str| match m.method {
            Some(prev) if prev != name => Err("choose one of --squash, --merge, --rebase".to_string()),
            _ => {
                m.method = Some(name);
                Ok(())
            }
        };
        match a {
            "-h" | "--help" => return Ok(Parsed::Help),
            "--squash" | "-s" => set_method(&mut m, "squash")?,
            "--merge" | "-m" => set_method(&mut m, "merge")?,
            "--rebase" | "-r" => set_method(&mut m, "rebase")?,
            "--auto" => m.auto = true,
            "--delete-branch" | "-d" => m.delete_branch = true,
            "--admin" => {
                return Err("--admin is not available to a container agent: the repository's own rules (a review, the checks, the merge queue) decide".to_string());
            }
            "-R" | "--repo" => m.repo = Some(repo_of_flag(it.next().map(String::as_str))?),
            _ if a.starts_with("--repo=") => m.repo = Some(repo_of_flag(Some(&a["--repo=".len()..]))?),
            _ if a.starts_with("-R") && a.len() > 2 => m.repo = Some(repo_of_flag(Some(a[2..].trim_start_matches('=')))?),
            _ if a.starts_with('-') => return Err(unsupported(a)),
            _ => {
                if positional.replace(a).is_some() {
                    return Err("gh pr merge from a container takes one pull request".to_string());
                }
            }
        }
    }
    let target = positional.ok_or_else(|| BY_NUMBER.to_string())?;
    if let Some(rest) = target.strip_prefix("https://github.com/") {
        // https://github.com/OWNER/REPO/pull/N
        let parts: Vec<&str> = rest.trim_end_matches('/').split('/').collect();
        match parts.as_slice() {
            [owner, repo, "pull", n] if n.bytes().all(|b| b.is_ascii_digit()) && !n.is_empty() => {
                m.number = n.parse().map_err(|_| BY_NUMBER.to_string())?;
                m.repo = m.repo.or_else(|| owner_repo_of_path(&format!("{owner}/{repo}")));
            }
            _ => return Err(BY_NUMBER.to_string()),
        }
    } else if !target.is_empty() && target.bytes().all(|b| b.is_ascii_digit()) {
        m.number = target.parse().map_err(|_| BY_NUMBER.to_string())?;
    } else {
        return Err(BY_NUMBER.to_string());
    }
    Ok(Parsed::Merge(m))
}

/// The repository a `-R`/`--repo`/`GH_REPO` value names. The whole spec must be `OWNER/REPO` or `github.com/OWNER/REPO`:
/// another host, or a longer path, names a repository this step cannot merge on, and is never cut down to its first two
/// parts (that would merge on a different repository than the one named).
fn repo_of_flag(value: Option<&str>) -> Result<(String, String), String> {
    let spec = value.ok_or_else(|| "-R needs OWNER/REPO".to_string())?;
    repo_of_spec(spec).ok_or_else(|| format!("{spec} is not OWNER/REPO or github.com/OWNER/REPO"))
}

/// The repository a merge is on: the one the merge names, else a leading `-R`, else `GH_REPO`, else the working
/// directory's. A `GH_REPO` that is not a plain repository is refused, not replaced by the working directory's.
fn merge_repo(merge: &Merge, lead_repo: Option<(String, String)>) -> Result<(String, String), String> {
    resolve_repo(merge.repo.clone(), lead_repo)
}

/// [`merge_repo`] for any command: `named` is the command's own repository, `lead_repo` a `-R` in front of it.
fn resolve_repo(named: Option<(String, String)>, lead_repo: Option<(String, String)>) -> Result<(String, String), String> {
    if let Some(found) = named.or(lead_repo) {
        return Ok(found);
    }
    if let Some(env) = std::env::var("GH_REPO").ok().filter(|r| !r.is_empty()) {
        return repo_of_flag(Some(&env)).map_err(|why| format!("GH_REPO: {why}"));
    }
    default_repo_source(None)
        .and_then(|s| repo_of_default(&s))
        .ok_or_else(|| "no repository: pass -R OWNER/REPO, or run it in a clone of the repository".to_string())
}

/// The refusal for a raw `gh api` write a container's token cannot make, with the command that does the job; `None` for
/// every other `gh` command. `args` are `gh`'s own, starting with `api`.
pub fn refused_command(args: &[String]) -> Option<String> {
    match args.first().map(String::as_str)? {
        "api" => refused_api(args),
        "release" => match args.get(1).map(String::as_str)? {
            "create" | "edit" | "delete" | "delete-asset" | "upload" => Some(RELEASE.to_string()),
            _ => None,
        },
        _ => None,
    }
}

const RELEASE: &str = "a container agent cannot create or change a release: the API call needs a credential that writes contents. \
Push the tag with git (git push origin <tag>, which is checked first), or ask your leader for the release workflow";

fn refused_api(args: &[String]) -> Option<String> {
    let mut method: Option<String> = None;
    let mut fields = false;
    let mut endpoint: Option<&str> = None;
    let mut it = args.iter().skip(1);
    while let Some(a) = it.next() {
        match a.as_str() {
            "-X" | "--method" => method = it.next().map(|v| v.to_ascii_uppercase()),
            a if a.starts_with("-X") && a.len() > 2 => method = Some(a[2..].to_ascii_uppercase()),
            "-H" | "--header" | "-q" | "--jq" | "-t" | "--template" | "--hostname" | "--cache" | "-p" | "--preview" => {
                it.next();
            }
            "-f" | "--raw-field" | "-F" | "--field" | "--input" => {
                fields = true;
                it.next();
            }
            a if a.starts_with("--method=") => method = Some(a["--method=".len()..].to_ascii_uppercase()),
            a if a.starts_with("--input=") || a.starts_with("--field=") || a.starts_with("--raw-field=") => fields = true,
            a if a.starts_with('-') => {}
            a => {
                endpoint.get_or_insert(a);
            }
        }
    }
    let method = method.unwrap_or_else(|| if fields { "POST".to_string() } else { "GET".to_string() });
    if method == "GET" || method == "HEAD" {
        return None;
    }
    let path = endpoint?.trim_start_matches('/');
    let rest = path.strip_prefix("repos/")?;
    let mut parts = rest.splitn(3, '/');
    let (_owner, _repo, tail) = (parts.next()?, parts.next()?, parts.next()?);
    let in_group = |prefix: &str| tail == prefix || tail.starts_with(&format!("{prefix}/"));
    if in_group("git/refs") && method == "DELETE" {
        return Some(
            "a container agent cannot delete a branch or tag through the API: the call needs a credential that writes contents. \
             Use gh pr merge --delete-branch, or git push origin --delete <branch>"
                .to_string(),
        );
    }
    if in_group("git/refs") || in_group("git/tags") || in_group("git/commits") || in_group("git/blobs") || in_group("git/trees") {
        return Some(
            "a container agent cannot create or move refs, tags or commits through the API: the call needs a credential that writes contents. \
             Use git (git commit, git push, git push origin <tag>); a push is checked before it publishes"
                .to_string(),
        );
    }
    if tail == "merges" {
        return Some("a container agent cannot merge branches through the API: use git merge and git push, or gh pr merge for a pull request".to_string());
    }
    if tail.starts_with("pulls/") && tail.ends_with("/merge") && method == "PUT" {
        return Some("use gh pr merge <number> (srv does the merge for a container); the API merge call needs a credential that writes contents".to_string());
    }
    if tail.starts_with("contents/") || in_group("contents") {
        return Some(
            "a container agent cannot change a file through the contents API: the call needs a credential that writes contents. \
             Change the file in the clone and push with git (git push), which is checked before it publishes"
                .to_string(),
        );
    }
    if in_group("releases") {
        return Some(RELEASE.to_string());
    }
    None
}

/// Whether this container's machine narrows its GitHub tokens: it has a gh-agent (`AGENTMUX_PUBLISH_GUARD` is `1`, or
/// `older-gh-agent` where it is installed but too old to narrow, which srv then says out loud). With `0`, no value or any
/// other value there is no gh-agent on the machine, the container's token comes from the person's own GitHub connection,
/// and its `gh` commands run as they always did.
pub fn narrowing_machine(marker: Option<&str>) -> bool {
    matches!(marker, Some("1" | "older-gh-agent"))
}

/// A repository flag in front of the command word (`gh -R o/r pr merge 7`, which `gh` accepts): the repository it names, and
/// the arguments without it. `None` for a command that does not start with one, or whose flag is not `OWNER/REPO` (then
/// `gh` itself says what is wrong).
pub fn lead_repo_flag(args: &[String]) -> Option<(Option<(String, String)>, &[String])> {
    let first = args.first()?.as_str();
    let (value, used) = match first {
        "-R" | "--repo" => (args.get(1)?.as_str(), 2),
        _ if first.starts_with("--repo=") => (&first["--repo=".len()..], 1),
        _ if first.starts_with("-R") && first.len() > 2 => (first[2..].trim_start_matches('='), 1),
        _ => return Some((None, args)),
    };
    Some((Some(repo_of_flag(Some(value)).ok()?), &args[used..]))
}

/// `github-container -- <gh args>`.
pub fn run_github_container(gh_args: &[String]) -> i32 {
    if let Some((lead_repo, rest)) = lead_repo_flag(gh_args) {
        if rest.first().map(String::as_str) == Some("push-workflows") {
            return run_push_workflows(rest, lead_repo);
        }
    }
    if !narrowing_machine(std::env::var("AGENTMUX_PUBLISH_GUARD").ok().as_deref()) {
        return NOT_HANDLED;
    }
    let Some((lead_repo, gh_args)) = lead_repo_flag(gh_args) else { return NOT_HANDLED };
    if let Some(why) = refused_command(gh_args) {
        eprintln!("agentmux: not run: {why}");
        return 1;
    }
    if gh_args.first().map(String::as_str) != Some("pr") || gh_args.get(1).map(String::as_str) != Some("merge") {
        return NOT_HANDLED;
    }
    let merge = match parse_merge(gh_args) {
        Ok(Parsed::Merge(m)) => m,
        Ok(Parsed::Help) => return NOT_HANDLED,
        Err(why) => {
            eprintln!("agentmux: gh pr merge not run: {why}");
            return 1;
        }
    };
    let (owner, repo) = match merge_repo(&merge, lead_repo) {
        Ok(found) => found,
        Err(why) => {
            eprintln!("agentmux: gh pr merge not run: {why}");
            return 1;
        }
    };
    match ask_merge(&owner, &repo, &merge) {
        Ok(said) => {
            if !said.is_empty() {
                println!("{said}");
            }
            0
        }
        Err(why) => {
            eprintln!("agentmux: gh pr merge #{} on {owner}/{repo} was not done: {why}", merge.number);
            1
        }
    }
}

/// What `gh push-workflows` asked for: the repository it names (else the working directory's), the reason, or to end it.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct WorkflowPush {
    pub repo: Option<(String, String)>,
    pub reason: String,
    pub end: bool,
}

const PUSH_WORKFLOWS_USAGE: &str = "gh push-workflows --reason \"<what workflow change you are pushing>\" [-R OWNER/REPO]   (--end to end it early)";

/// `gh push-workflows`'s arguments (`args` start with `push-workflows`).
pub fn parse_push_workflows(args: &[String]) -> Result<WorkflowPush, String> {
    let mut p = WorkflowPush::default();
    let mut it = args.iter().skip(1);
    while let Some(a) = it.next() {
        let a = a.as_str();
        match a {
            "--end" => p.end = true,
            "--reason" | "-m" => p.reason = it.next().cloned().ok_or_else(|| format!("--reason needs the reason. Usage: {PUSH_WORKFLOWS_USAGE}"))?,
            "-R" | "--repo" => p.repo = Some(repo_of_flag(it.next().map(String::as_str))?),
            _ if a.starts_with("--reason=") => p.reason = a["--reason=".len()..].to_string(),
            _ if a.starts_with("--repo=") => p.repo = Some(repo_of_flag(Some(&a["--repo=".len()..]))?),
            _ => return Err(format!("{a} is not an option of push-workflows. Usage: {PUSH_WORKFLOWS_USAGE}")),
        }
    }
    if !p.end && p.reason.trim().is_empty() {
        return Err(format!("say why: {PUSH_WORKFLOWS_USAGE}"));
    }
    Ok(p)
}

fn run_push_workflows(args: &[String], lead_repo: Option<(String, String)>) -> i32 {
    let parsed = parse_push_workflows(args).and_then(|p| resolve_repo(p.repo.clone(), lead_repo).map(|r| (p, r)));
    let (push, (owner, repo)) = match parsed {
        Ok(found) => found,
        Err(why) => {
            eprintln!("agentmux: gh push-workflows not run: {why}");
            return 1;
        }
    };
    match ask_workflow_grant(&owner, &repo, &push) {
        Ok(said) => {
            println!("{said}");
            0
        }
        Err(why) => {
            eprintln!("agentmux: gh push-workflows on {owner}/{repo} was not done: {why}");
            1
        }
    }
}

/// The request srv gets: a repository and a reason (or to end), nothing else.
pub fn workflow_grant_body(owner: &str, repo: &str, p: &WorkflowPush) -> Value {
    if p.end {
        json!({ "owner": owner, "repo": repo, "revoke": true })
    } else {
        json!({ "owner": owner, "repo": repo, "reason": p.reason })
    }
}

fn ask_workflow_grant(owner: &str, repo: &str, p: &WorkflowPush) -> Result<String, String> {
    let client = WpsClient::from_env().ok_or_else(|| "AGENTMUX_LOCAL_URL / AGENTMUX_AUTH_KEY aren't set: run this from an agent's own shell".to_string())?;
    let agent_token = std::env::var("AGENTMUX_AGENT_TOKEN").ok();
    let rt = tokio::runtime::Runtime::new().map_err(|e| format!("couldn't start: {e}"))?;
    match rt.block_on(client.post_json_status("/api/v1/github/workflow-grant", agent_token.as_deref(), &workflow_grant_body(owner, repo, p), Duration::from_secs(20))) {
        Ok((status, answer)) if (200..300).contains(&status) => Ok(answer.get("message").and_then(Value::as_str).unwrap_or_default().to_string()),
        Ok((status, answer)) => Err(answer.get("error").and_then(Value::as_str).map(str::to_string).unwrap_or_else(|| format!("AgentMux refused ({status})"))),
        Err(e) => Err(format!("couldn't reach AgentMux: {e}")),
    }
}

/// The request srv gets: the repository, the number and the three options, nothing else.
pub fn merge_body(owner: &str, repo: &str, m: &Merge) -> Value {
    let mut body = json!({ "owner": owner, "repo": repo, "number": m.number, "auto": m.auto, "delete_branch": m.delete_branch });
    if let Some(method) = m.method {
        body["method"] = json!(method);
    }
    body
}

fn ask_merge(owner: &str, repo: &str, m: &Merge) -> Result<String, String> {
    let client = WpsClient::from_env().ok_or_else(|| "AGENTMUX_LOCAL_URL / AGENTMUX_AUTH_KEY aren't set: run this from an agent's own shell".to_string())?;
    let agent_token = std::env::var("AGENTMUX_AGENT_TOKEN").ok();
    let rt = tokio::runtime::Runtime::new().map_err(|e| format!("couldn't start: {e}"))?;
    match rt.block_on(client.post_json_status("/api/v1/github/pr-merge", agent_token.as_deref(), &merge_body(owner, repo, m), MERGE_TIMEOUT)) {
        Ok((status, answer)) if (200..300).contains(&status) => Ok(answer.get("message").and_then(Value::as_str).unwrap_or_default().to_string()),
        Ok((status, answer)) => Err(answer.get("error").and_then(Value::as_str).map(str::to_string).unwrap_or_else(|| format!("AgentMux refused ({status})"))),
        Err(e) => Err(format!("couldn't reach AgentMux: {e}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(a: &[&str]) -> Vec<String> {
        a.iter().map(|s| s.to_string()).collect()
    }

    fn merge(a: &[&str]) -> Merge {
        match parse_merge(&args(a)) {
            Ok(Parsed::Merge(m)) => m,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn a_merge_by_number_with_its_few_options() {
        let m = merge(&["pr", "merge", "42", "--squash", "--auto", "-d", "-R", "agentmuxai/agentmux"]);
        assert_eq!((m.number, m.method, m.auto, m.delete_branch), (42, Some("squash"), true, true));
        assert_eq!(m.repo, Some(("agentmuxai".into(), "agentmux".into())));
        let m = merge(&["pr", "merge", "https://github.com/octo/hello/pull/7"]);
        assert_eq!((m.number, m.repo, m.method), (7, Some(("octo".into(), "hello".into())), None));
        assert_eq!(merge(&["pr", "merge", "9", "--repo=octo/hello", "--rebase"]).method, Some("rebase"));
    }

    #[test]
    fn what_srv_does_not_do_is_refused_and_says_what_to_do() {
        let no = |a: &[&str]| parse_merge(&args(a)).unwrap_err();
        assert!(no(&["pr", "merge", "42", "--admin"]).contains("--admin is not available"));
        assert!(no(&["pr", "merge", "42", "--body", "x"]).contains("is not one of them"));
        assert!(no(&["pr", "merge", "42", "--match-head-commit", "abc"]).contains("--match-head-commit"));
        assert!(no(&["pr", "merge", "my-branch"]).contains("by its number"));
        assert!(no(&["pr", "merge"]).contains("by its number"));
        assert!(no(&["pr", "merge", "1", "2"]).contains("one pull request"));
        assert!(no(&["pr", "merge", "1", "--squash", "--rebase"]).contains("choose one"));
        assert!(no(&["pr", "merge", "https://github.com/o/r/issues/3"]).contains("by its number"));
        assert_eq!(parse_merge(&args(&["pr", "merge", "--help"])), Ok(Parsed::Help));
    }

    #[test]
    fn push_workflows_takes_a_reason_a_repository_and_nothing_else() {
        let p = parse_push_workflows(&args(&["push-workflows", "--reason", "fix the cron", "-R", "o/r"])).unwrap();
        assert_eq!((p.reason.as_str(), p.repo, p.end), ("fix the cron", Some(("o".to_string(), "r".to_string())), false));
        let p = parse_push_workflows(&args(&["push-workflows", "--reason=fix the cron", "--repo=o/r"])).unwrap();
        assert_eq!(p.reason, "fix the cron");
        assert!(parse_push_workflows(&args(&["push-workflows", "--end"])).unwrap().end);
        let bad: [&[&str]; 5] = [&["push-workflows"], &["push-workflows", "--reason"], &["push-workflows", "--reason", "  "], &["push-workflows", "--reason", "x", "--admin"], &["push-workflows", "-R", "o/r/x", "--reason", "x"]];
        for case in bad {
            assert!(parse_push_workflows(&args(case)).is_err(), "{case:?}");
        }
    }

    #[test]
    fn the_workflow_request_to_srv_is_a_repository_and_a_reason() {
        let body = workflow_grant_body("o", "r", &WorkflowPush { repo: None, reason: "fix the cron".into(), end: false });
        assert_eq!(body, json!({ "owner": "o", "repo": "r", "reason": "fix the cron" }));
        let end = workflow_grant_body("o", "r", &WorkflowPush { repo: None, reason: String::new(), end: true });
        assert_eq!(end, json!({ "owner": "o", "repo": "r", "revoke": true }));
    }

    #[test]
    fn the_request_to_srv_carries_nothing_but_the_merge() {
        let m = merge(&["pr", "merge", "42", "--squash", "-d"]);
        let body = merge_body("o", "r", &m);
        assert_eq!(body, json!({ "owner": "o", "repo": "r", "number": 42, "auto": false, "delete_branch": true, "method": "squash" }));
        assert!(merge_body("o", "r", &merge(&["pr", "merge", "5"])).get("method").is_none(), "no method leaves the choice to the repository");
    }

    #[test]
    fn a_raw_api_write_that_needs_contents_write_names_the_command_that_does_the_job() {
        let said = |a: &[&str]| refused_command(&args(a));
        let del = said(&["api", "-X", "DELETE", "repos/o/r/git/refs/heads/x"]).unwrap();
        assert!(del.contains("gh pr merge --delete-branch") && del.contains("git push origin --delete"), "{del}");
        assert!(said(&["api", "--method", "DELETE", "/repos/o/r/git/refs/tags/v1"]).is_some());
        assert!(said(&["api", "repos/o/r/git/refs", "-f", "ref=refs/heads/x", "-f", "sha=abc"]).unwrap().contains("git push"));
        assert!(said(&["api", "-X", "PATCH", "repos/o/r/git/refs/heads/x", "-f", "sha=abc"]).is_some());
        assert!(said(&["api", "-X", "POST", "repos/o/r/git/tags"]).is_some());
        assert!(said(&["api", "-X", "POST", "repos/o/r/merges", "-f", "base=a", "-f", "head=b"]).unwrap().contains("git merge"));
        assert!(said(&["api", "-X", "PUT", "repos/o/r/pulls/3/merge"]).unwrap().contains("gh pr merge <number>"));
        assert!(said(&["api", "-X", "PUT", "repos/o/r/contents/docs/a.md", "-f", "message=m"]).unwrap().contains("git push"));
        assert!(said(&["api", "-X", "POST", "repos/o/r/releases", "-f", "tag_name=v1"]).unwrap().contains("release workflow"));
        assert!(said(&["release", "create", "v1"]).unwrap().contains("release workflow"));
        assert!(said(&["release", "upload", "v1", "a.zip"]).is_some());
    }

    #[test]
    fn only_a_machine_with_gh_agent_gets_these_steps() {
        assert!(narrowing_machine(Some("1")));
        assert!(narrowing_machine(Some("older-gh-agent")));
        for off in [None, Some("0"), Some(""), Some("true"), Some("yes")] {
            assert!(!narrowing_machine(off), "{off:?}");
        }
    }

    #[test]
    fn without_the_marker_every_command_runs_as_before() {
        let _guard = crate::test_env_lock::ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        for value in [None, Some("0")] {
            match value {
                Some(v) => std::env::set_var("AGENTMUX_PUBLISH_GUARD", v),
                None => std::env::remove_var("AGENTMUX_PUBLISH_GUARD"),
            }
            for cmd in [&["pr", "merge", "7", "--admin"][..], &["release", "create", "v1"], &["api", "-X", "DELETE", "repos/o/r/git/refs/heads/x"]] {
                assert_eq!(run_github_container(&args(cmd)), NOT_HANDLED, "{value:?} {cmd:?}");
            }
        }
        std::env::set_var("AGENTMUX_PUBLISH_GUARD", "1");
        assert_eq!(run_github_container(&args(&["release", "create", "v1"])), 1, "on a machine with gh-agent it is refused");
        assert_eq!(run_github_container(&args(&["issue", "list"])), NOT_HANDLED);
        std::env::remove_var("AGENTMUX_PUBLISH_GUARD");
    }

    #[test]
    fn a_repository_flag_in_front_of_the_command_is_read_and_set_aside() {
        let rest = |a: &[&str]| lead_repo_flag(&args(a)).map(|(r, rest)| (r, rest.to_vec()));
        let repo = Some(("octo".to_string(), "hello".to_string()));
        let tail = args(&["pr", "merge", "7"]);
        for lead in [&["-R", "octo/hello"][..], &["--repo", "octo/hello"], &["--repo=octo/hello"], &["-Rocto/hello"], &["-R=octo/hello"], &["--repo", "github.com/octo/hello"]] {
            let mut a = lead.to_vec();
            a.extend(["pr", "merge", "7"]);
            assert_eq!(rest(&a), Some((repo.clone(), tail.clone())), "{lead:?}");
        }
        // No flag in front: the arguments as they are. A flag that is not OWNER/REPO or has no value: not ours, gh says what is wrong.
        assert_eq!(rest(&["pr", "merge", "7"]), Some((None, tail.clone())));
        assert_eq!(rest(&["-R", "not-a-repo", "pr", "merge", "7"]), None);
        assert_eq!(rest(&["-R"]), None);
    }

    #[test]
    fn a_repository_that_is_not_owner_repo_is_never_cut_down_to_its_first_two_parts() {
        let repo = |v: &str| repo_of_flag(Some(v)).ok();
        let octo = Some(("octo".to_string(), "hello".to_string()));
        assert_eq!(repo("octo/hello"), octo);
        assert_eq!(repo("github.com/octo/hello"), octo);
        assert_eq!(repo("GitHub.com/octo/hello"), octo);
        for bad in ["enterprise/team/project", "github.com/octo/hello/extra", "ghe.example.com/octo/hello", "octo", "octo/", "/hello", "octo/hello/", ""] {
            assert_eq!(repo(bad), None, "{bad:?}");
        }
        // A merge that names such a repository is refused, whichever way it is written, rather than sent for another repository.
        for flag in [&["-R", "enterprise/team/project"][..], &["--repo=enterprise/team/project"], &["-Renterprise/team/project"], &["-R=ghe.example.com/octo/hello"]] {
            let mut a = vec!["pr", "merge", "7"];
            a.extend(flag);
            assert!(matches!(parse_merge(&args(&a)), Err(why) if why.contains("OWNER/REPO")), "{flag:?}");
        }
        let attached = parse_merge(&args(&["pr", "merge", "7", "-Rocto/hello"]));
        assert!(matches!(attached, Ok(Parsed::Merge(m)) if m.repo == octo && m.number == 7));
        // In front of the command it is left to gh.
        assert_eq!(lead_repo_flag(&args(&["-R", "enterprise/team/project", "pr", "merge", "7"])), None);
    }

    #[test]
    fn a_github_repo_that_is_not_owner_repo_is_refused_not_replaced_by_the_working_directory() {
        let _guard = crate::test_env_lock::ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let merge = Merge { number: 7, ..Merge::default() };
        std::env::set_var("GH_REPO", "enterprise/team/project");
        let why = merge_repo(&merge, None).unwrap_err();
        assert!(why.contains("GH_REPO") && why.contains("OWNER/REPO"), "{why}");
        std::env::set_var("GH_REPO", "octo/hello");
        assert_eq!(merge_repo(&merge, None), Ok(("octo".to_string(), "hello".to_string())));
        // A repository the merge or a leading flag names wins over GH_REPO.
        let lead = Some(("lead".to_string(), "repo".to_string()));
        assert_eq!(merge_repo(&merge, lead.clone()), Ok(("lead".to_string(), "repo".to_string())));
        std::env::remove_var("GH_REPO");
    }

    #[test]
    fn a_leading_repository_flag_does_not_hide_a_command_from_the_container_steps() {
        let _guard = crate::test_env_lock::ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        std::env::set_var("AGENTMUX_PUBLISH_GUARD", "1");
        for cmd in [&["-R", "o/r", "release", "create", "v1"][..], &["--repo=o/r", "release", "delete", "v1"], &["-Ro/r", "api", "-X", "DELETE", "repos/o/r/git/refs/heads/x"]] {
            assert_eq!(run_github_container(&args(cmd)), 1, "{cmd:?}");
        }
        assert_eq!(run_github_container(&args(&["-R", "o/r", "issue", "list"])), NOT_HANDLED);
        assert_eq!(run_github_container(&args(&["-R", "o/r", "pr", "list"])), NOT_HANDLED);
        assert_eq!(run_github_container(&args(&["-R", "not-a-repo", "pr", "merge", "7"])), NOT_HANDLED);
        std::env::remove_var("AGENTMUX_PUBLISH_GUARD");
    }

    #[test]
    fn a_method_written_attached_to_the_flag_is_read() {
        let a = args(&["api", "-XDELETE", "repos/o/r/git/refs/heads/x"]);
        assert!(refused_command(&a).is_some());
    }

    #[test]
    fn reads_and_the_writes_a_container_can_make_are_left_alone() {
        let said = |a: &[&str]| refused_command(&args(a));
        for ok in [
            &["api", "repos/o/r/git/refs/heads/x"][..],
            &["api", "repos/o/r/contents/README.md"],
            &["api", "repos/o/r/releases/latest"],
            &["api", "-X", "GET", "repos/o/r/git/refs"],
            &["api", "-X", "POST", "repos/o/r/issues/3/comments", "-f", "body=hi"],
            &["api", "-X", "PATCH", "repos/o/r/pulls/3", "-f", "title=t"],
            &["api", "-X", "PUT", "repos/o/r/pulls/3/update-branch"],
            &["api", "graphql", "-f", "query=query{viewer{login}}"],
            &["release", "list"],
            &["release", "view", "v1"],
            &["pr", "create", "--fill"],
            &["issue", "close", "3"],
        ] {
            assert_eq!(said(ok), None, "{ok:?}");
        }
    }

    #[test]
    fn a_header_value_or_a_field_name_is_not_taken_for_the_endpoint() {
        let a = args(&["api", "-H", "Accept: application/vnd.github+json", "-X", "DELETE", "repos/o/r/git/refs/heads/x"]);
        assert!(refused_command(&a).is_some());
        let b = args(&["api", "--jq", ".sha", "repos/o/r/git/refs/heads/x"]);
        assert_eq!(refused_command(&b), None);
    }
}
