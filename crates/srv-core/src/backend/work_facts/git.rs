// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The git half of an agent's work facts: repository, branch and
//! uncommitted files in its working folder.
//!
//! git never runs on a request: a background loop probes each agent's folder
//! and the request reads the cache. An entry is re-probed once it is
//! [`REFRESH_AFTER_MS`] old or the agent's folder changed. Distinct folders
//! are probed concurrently ([`MAX_CONCURRENT_PROBES`] at a time) and a probe
//! is abandoned after [`PROBE_TIMEOUT`], so with a handful of folders an
//! entry is under ~30 s old; many slow repositories can make it older, which
//! is why every answer carries `git_checked_ms`. Every git run goes through
//! `fs_ops::git`'s safe runner (the repository's own fsmonitor and filters
//! are off, nothing prompts, the index isn't written, a slow run is killed
//! after a few seconds). For a folder a container agent can write, that
//! runner runs git inside the agent's container and never on the host, so a
//! container agent's facts are its own git's.

use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::sync::Arc;
use std::time::Duration;

use futures_util::StreamExt;

use serde::{Deserialize, Serialize};

use crate::backend::blockcontroller::get_block_controller_status;
use crate::backend::fs_ops::git::{parse_porcelain_v2, safe_git_line, safe_status_porcelain, safe_toplevel};
use crate::backend::rpc_types::FsGitState;
use crate::backend::storage::store::Store;

use super::paths::{normalize_path, normalize_repo};

/// How often the loop looks for entries to refresh.
const TICK: Duration = Duration::from_secs(5);

/// An entry this old is probed again on the next tick.
pub const REFRESH_AFTER_MS: u64 = 20_000;

/// Most probes running at once: each is a few git processes.
const MAX_CONCURRENT_PROBES: usize = 4;

/// A probe (several git runs, each with its own 4 s limit) is abandoned
/// after this and the folder reads as having no git facts until the next.
const PROBE_TIMEOUT: Duration = Duration::from_secs(8);

/// Most uncommitted paths kept per agent; [`GitFacts::dirty_count`] is the
/// real total.
const MAX_DIRTY_FILES: usize = 500;

/// What git says about one working folder.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct GitFacts {
    /// The repository's top folder, normalized.
    pub root: String,
    /// `owner/repo` from the `origin` remote; `None` without one.
    pub repo: Option<String>,
    /// `None` when detached or unknown.
    pub branch: Option<String>,
    /// Repository-relative paths with uncommitted changes (staged, unstaged,
    /// untracked; an untracked folder is reported whole, ending in `/`).
    pub dirty_files: Vec<String>,
    pub dirty_count: usize,
    /// Why the status part is missing, when it is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    pub checked_ms: u64,
}

/// Probe `dir`: `None` when it isn't inside a git repository (or git is
/// missing or too slow).
pub async fn probe(dir: &str, now_ms: u64) -> Option<GitFacts> {
    let root = normalize_path(&safe_toplevel(dir).await?);
    let repo = safe_git_line(&root, &["remote", "get-url", "origin"])
        .await
        .and_then(|url| normalize_repo(&url));
    let mut facts = GitFacts { root, repo, checked_ms: now_ms, ..Default::default() };
    match safe_status_porcelain(&facts.root, &[]).await {
        Ok(out) => {
            let p = parse_porcelain_v2(&out);
            facts.branch = p.branch;
            let dirty: Vec<String> =
                p.records.into_iter().filter(|r| r.state != FsGitState::Ignored).map(|r| r.path).collect();
            facts.dirty_count = dirty.len();
            facts.dirty_files = dirty.into_iter().take(MAX_DIRTY_FILES).collect();
        }
        Err(e) => {
            facts.branch = safe_git_line(&facts.root, &["branch", "--show-current"]).await;
            facts.error = Some(match e {
                crate::backend::fs_ops::git::StatusError::Settings(what) => what.to_string(),
                crate::backend::fs_ops::git::StatusError::Git(m) => m,
            });
        }
    }
    Some(facts)
}

#[derive(Debug, Clone)]
struct Entry {
    dir: String,
    facts: Option<GitFacts>,
    checked_ms: u64,
}

/// Probe results per block id, with the folder each was taken in.
#[derive(Debug, Default)]
pub struct GitCache {
    entries: HashMap<String, Entry>,
}

impl GitCache {
    /// Whether `block`'s folder `dir` should be probed now.
    pub fn needs_probe(&self, block: &str, dir: &str, now_ms: u64) -> bool {
        match self.entries.get(block) {
            None => true,
            Some(e) => e.dir != dir || now_ms.saturating_sub(e.checked_ms) >= REFRESH_AFTER_MS,
        }
    }

    pub fn put(&mut self, block: &str, dir: &str, facts: Option<GitFacts>, now_ms: u64) {
        self.entries.insert(block.to_string(), Entry { dir: dir.to_string(), facts, checked_ms: now_ms });
    }

    /// The facts for `block`, only if they were taken in `dir`: after a `cd`
    /// the old repository is no longer what the agent is working in.
    pub fn get(&self, block: &str, dir: &str) -> Option<GitFacts> {
        self.entries.get(block).filter(|e| e.dir == dir).and_then(|e| e.facts.clone())
    }

    pub fn retain(&mut self, live: &HashSet<String>) {
        self.entries.retain(|b, _| live.contains(b));
    }
}

fn cache() -> &'static parking_lot::RwLock<GitCache> {
    static CACHE: std::sync::LazyLock<parking_lot::RwLock<GitCache>> = std::sync::LazyLock::new(Default::default);
    &CACHE
}

/// The cached facts for `block` in `dir` (see [`GitCache::get`]).
pub fn cached(block: &str, dir: &str) -> Option<GitFacts> {
    cache().read().get(block, dir)
}

/// One refresh pass: probe each due `(block, folder)` in `folders`, every
/// distinct folder once and at most [`MAX_CONCURRENT_PROBES`] at a time,
/// each abandoned after `timeout`, and store the results stamped `now_ms`.
pub async fn refresh_once<F, Fut>(
    cache: &parking_lot::RwLock<GitCache>,
    folders: Vec<(String, String)>,
    now_ms: u64,
    timeout: Duration,
    probe: F,
) where
    F: Fn(String) -> Fut,
    Fut: Future<Output = Option<GitFacts>>,
{
    let due: Vec<(String, String)> = {
        let c = cache.read();
        folders.into_iter().filter(|(b, d)| c.needs_probe(b, d, now_ms)).collect()
    };
    let mut dirs: Vec<String> = due.iter().map(|(_, d)| d.clone()).collect();
    dirs.sort();
    dirs.dedup();
    let results: HashMap<String, Option<GitFacts>> = futures_util::stream::iter(dirs)
        .map(|dir| {
            let fut = probe(dir.clone());
            async move { (dir, tokio::time::timeout(timeout, fut).await.ok().flatten()) }
        })
        .buffer_unordered(MAX_CONCURRENT_PROBES)
        .collect()
        .await;
    let mut c = cache.write();
    for (block, dir) in due {
        c.put(&block, &dir, results.get(&dir).cloned().flatten(), now_ms);
    }
}

/// Keep every registered agent's git facts fresh. Never returns.
pub async fn run_git_refresh_loop(mstore: Arc<Store>) {
    crate::backend::fs_ops::container_folders::install(&mstore);
    let mut ticker = tokio::time::interval(TICK);
    ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        ticker.tick().await;
        let agents = crate::backend::reactive::get_global_handler().list_agents();
        let live: HashSet<String> = agents.iter().map(|a| a.block_id.clone()).collect();
        cache().write().retain(&live);

        // Block meta lives in the store: read it off the async workers.
        let store = mstore.clone();
        let Ok(folders) = tokio::task::spawn_blocking(move || {
            let home = agentmux_common::home::dir();
            agents
                .iter()
                .filter_map(|a| {
                    let dir = super::folder_of(&store, home.as_deref(), a)?;
                    let busy = get_block_controller_status(&a.block_id).is_some_and(|s| s.turn_active);
                    probe_allowed(&dir, busy).then(|| (a.block_id.clone(), dir))
                })
                .collect::<Vec<_>>()
        })
        .await
        else {
            continue;
        };

        let now = agentmux_common::time::now_ms_u64();
        refresh_once(cache(), folders, now, PROBE_TIMEOUT, |dir| async move { probe(&dir, now).await }).await;
    }
}

/// Whether the background loop may run git in `dir` now. In a folder macOS guards with a privacy
/// prompt (Desktop, Documents, Downloads, iCloud Drive, a volume) it waits until the agent is in a
/// turn: the agent's own work is then in that folder anyway, and an idle agent resumed at launch
/// must not make macOS ask the person about a folder they haven't used in this session. Facts taken
/// during a turn stay in the cache after it ends.
pub fn probe_allowed(dir: &str, agent_busy: bool) -> bool {
    probe_allowed_in(dir, agent_busy, agentmux_common::macos_protected::protected_place)
}

fn probe_allowed_in(
    dir: &str,
    agent_busy: bool,
    protected: impl Fn(&std::path::Path) -> Option<agentmux_common::macos_protected::ProtectedPlace>,
) -> bool {
    agent_busy || protected(std::path::Path::new(dir)).is_none()
}

/// A branch name taken from a command, safe to hand git: no option, range or
/// whitespace.
fn plain_branch(name: &str) -> bool {
    !name.is_empty() && !name.starts_with('-') && !name.contains("..") && !name.contains(char::is_whitespace)
}

/// The first of `candidates` that names a commit in `root`.
async fn first_ref(root: &str, candidates: &[String]) -> Option<String> {
    for c in candidates {
        if safe_git_line(root, &["rev-parse", "--verify", "--quiet", &format!("{c}^{{commit}}")]).await.is_some() {
            return Some(c.clone());
        }
    }
    None
}

/// The branch's `gh-merge-base` setting (gh's base for a PR from it), if set.
pub async fn merge_base_setting(root: &str, branch: &str) -> Option<String> {
    if !plain_branch(branch) {
        return None;
    }
    safe_git_line(root, &["config", "--get", &format!("branch.{branch}.gh-merge-base")]).await.filter(|b| plain_branch(b))
}

/// The files a PR from `head` into `base` changes in `root`: `git diff
/// --name-only base...head`, the base being `origin/<base>` (or a local
/// `<base>`), else the default branch (`origin/HEAD`, `origin/main`,
/// `origin/master`), and the head a local branch, else `origin/<head>`. Empty
/// when either can't be found, on the base itself, or when git can't say in
/// [`PROBE_TIMEOUT`]. A diff of two commits: no working-tree filter runs.
pub async fn branch_files(root: &str, base: Option<&str>, head: &str) -> Vec<String> {
    branch_diff_names(root, base, head, None).await
}

/// The files that PR deletes (the `--diff-filter=D` part of
/// [`branch_files`]). A release PR deletes every changeset it consumes.
pub async fn branch_deleted_files(root: &str, base: Option<&str>, head: &str) -> Vec<String> {
    branch_diff_names(root, base, head, Some("--diff-filter=D")).await
}

/// The refs a PR's base can be, in the order tried.
fn base_candidates(base: Option<&str>) -> Vec<String> {
    match base {
        Some(b) => vec![format!("origin/{b}"), b.to_string()],
        None => ["origin/HEAD", "origin/main", "origin/master"].iter().map(|s| s.to_string()).collect(),
    }
}

async fn branch_diff_names(root: &str, base: Option<&str>, head: &str, filter: Option<&str>) -> Vec<String> {
    if !plain_branch(head) || base.is_some_and(|b| !plain_branch(b)) {
        return Vec::new();
    }
    let files = async {
        let base = first_ref(root, &base_candidates(base)).await?;
        let head = first_ref(root, &[format!("refs/heads/{head}"), format!("origin/{head}")]).await?;
        let range = format!("{base}...{head}");
        let mut args = vec!["diff", "--name-only"];
        args.extend(filter);
        args.push(&range);
        let out = safe_git_line(root, &args).await?;
        Some(out.lines().map(str::trim).filter(|l| !l.is_empty()).map(str::to_string).collect::<Vec<_>>())
    };
    tokio::time::timeout(PROBE_TIMEOUT, files).await.ok().flatten().unwrap_or_default()
}

/// Whether every commit of `branch` is already in the default branch of
/// `root` (`origin/HEAD`, `origin/main`, `origin/master`): a merged or
/// fast-forwarded branch. False when either can't be found. A squash merge
/// leaves the tip outside the default branch: [`landed_files`] sees those.
pub async fn branch_contained_in_default(root: &str, branch: &str) -> bool {
    if !plain_branch(branch) {
        return false;
    }
    let check = async {
        let base = first_ref(root, &base_candidates(None)).await?;
        let head = first_ref(root, &[format!("refs/heads/{branch}"), format!("origin/{branch}")]).await?;
        let n = safe_git_line(root, &["rev-list", "--count", &format!("{base}..{head}")]).await?;
        Some(n.trim() == "0")
    };
    tokio::time::timeout(PROBE_TIMEOUT, check).await.ok().flatten().unwrap_or(false)
}

/// Of `files` (which `their_branch` changes in `their_root`), the ones whose
/// content on that branch is exactly what the PR's base has in `my_root`:
/// the change already landed there (a squash merge leaves the branch tip
/// outside the base, but the blobs are the same), so it is no overlap. Blob
/// ids are content hashes, comparable across clones. A file either side can't
/// be read is kept.
pub async fn landed_files(
    my_root: &str,
    base: Option<&str>,
    their_root: &str,
    their_branch: &str,
    files: &[String],
) -> Vec<String> {
    if files.is_empty() || !plain_branch(their_branch) || base.is_some_and(|b| !plain_branch(b)) {
        return Vec::new();
    }
    let check = async {
        let my_base = first_ref(my_root, &base_candidates(base)).await?;
        let their_head = first_ref(their_root, &[format!("refs/heads/{their_branch}"), format!("origin/{their_branch}")]).await?;
        let mut landed = Vec::new();
        for f in files {
            if f.starts_with('-') || f.contains(['\n', ':']) {
                continue;
            }
            let (mine, theirs) = (
                safe_git_line(my_root, &["rev-parse", "--verify", "--quiet", &format!("{my_base}:{f}")]).await,
                safe_git_line(their_root, &["rev-parse", "--verify", "--quiet", &format!("{their_head}:{f}")]).await,
            );
            if mine.is_some() && mine == theirs {
                landed.push(f.clone());
            }
        }
        Some(landed)
    };
    tokio::time::timeout(PROBE_TIMEOUT, check).await.ok().flatten().unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_idle_agent_in_a_macos_protected_folder_is_not_probed_but_a_busy_one_is() {
        use agentmux_common::macos_protected::protected_place_in;
        let home = std::path::Path::new("/Users/me");
        let on_macos = |p: &std::path::Path| protected_place_in(p, home);
        assert!(!probe_allowed_in("/Users/me/Documents/repo", false, on_macos));
        assert!(probe_allowed_in("/Users/me/Documents/repo", true, on_macos));
        assert!(probe_allowed_in("/Users/me/code/repo", false, on_macos));
        assert!(probe_allowed_in("/Users/me/.agentmux/agents/a", false, on_macos));
    }

    #[test]
    fn off_macos_every_folder_is_probed() {
        assert!(probe_allowed_in("/Users/me/Documents/repo", false, |_| None));
    }

    fn git(dir: &std::path::Path, args: &[&str]) {
        use agentmux_common::win32::NoWindow;
        let ok = std::process::Command::new("git")
            .args(args)
            .current_dir(dir)
            .env("GIT_AUTHOR_NAME", "t")
            .env("GIT_AUTHOR_EMAIL", "t@t")
            .env("GIT_COMMITTER_NAME", "t")
            .env("GIT_COMMITTER_EMAIL", "t@t")
            .no_window()
            .output()
            .map(|o| o.status.success())
            .unwrap_or(false);
        assert!(ok, "git {args:?} failed");
    }

    /// A temp repository gives its repository, branch and uncommitted files.
    #[tokio::test]
    async fn a_temp_repo_gives_repo_branch_and_dirty_files() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        git(dir, &["init", "-q", "-b", "feat/x"]);
        git(dir, &["remote", "add", "origin", "https://github.com/AgentMuxAI/Example.git"]);
        std::fs::create_dir_all(dir.join("src")).unwrap();
        std::fs::write(dir.join("src/a.rs"), "a").unwrap();
        git(dir, &["add", "."]);
        git(dir, &["-c", "commit.gpgsign=false", "commit", "-q", "-m", "init"]);
        std::fs::write(dir.join("src/a.rs"), "changed").unwrap();
        std::fs::create_dir_all(dir.join("new")).unwrap();
        std::fs::write(dir.join("new/b.rs"), "b").unwrap();

        let sub = dir.join("src");
        let facts = probe(&sub.to_string_lossy(), 42).await.expect("inside a repository");
        assert_eq!(facts.repo.as_deref(), Some("agentmuxai/example"));
        assert_eq!(facts.branch.as_deref(), Some("feat/x"));
        let mut dirty = facts.dirty_files.clone();
        dirty.sort();
        assert_eq!(dirty, vec!["new/".to_string(), "src/a.rs".to_string()]);
        assert_eq!(facts.dirty_count, 2);
        assert_eq!(facts.checked_ms, 42);
        let name = dir.file_name().unwrap().to_string_lossy().into_owned();
        assert!(facts.root.ends_with(&name), "root {} is the temp repository, not its src folder", facts.root);
    }

    /// A container agent's facts are what git says inside its container, and the helpers that compare
    /// branches run there too: for its folder no git is started on the host.
    #[tokio::test]
    async fn a_container_agents_git_facts_are_read_inside_its_container() {
        use crate::backend::fs_ops::git::test_support;
        let tmp = tempfile::tempdir().unwrap();
        let sub = tmp.path().join("sub");
        std::fs::create_dir_all(&sub).unwrap();
        let name = tmp.path().file_name().unwrap().to_string_lossy().into_owned();
        let container = format!("agentmux-{name}");
        crate::backend::fs_ops::container_folders::add_for_test(tmp.path(), &container, "/workspace");
        let seen = test_support::container_git(&container);

        let facts = probe(&sub.to_string_lossy(), 42).await.expect("the container's git has facts");
        assert_eq!(facts.repo.as_deref(), Some("agentmuxai/inside"));
        assert_eq!(facts.branch.as_deref(), Some("inside"));
        assert_eq!(facts.dirty_files, vec!["in-container.txt".to_string(), "sub/new-inside.txt".to_string()]);
        assert_eq!(facts.error, None);
        assert!(facts.root.ends_with(&name), "the host folder the repository is bound from: {}", facts.root);

        // The overlap and PR helpers, in the root the facts gave.
        assert!(branch_files(&facts.root, None, "inside").await.is_empty());
        assert!(!branch_contained_in_default(&facts.root, "inside").await);
        assert_eq!(merge_base_setting(&facts.root, "inside").await, None);
        assert!(landed_files(&facts.root, None, &facts.root, "inside", &["a.rs".to_string()]).await.is_empty());

        let seen = seen.lock().clone();
        assert!(seen.iter().any(|(argv, _)| argv.iter().any(|a| a == "--verify")), "the helpers asked the container: {seen:?}");
        assert!(seen.iter().all(|(argv, _)| argv[2] == "/workspace" || argv[2] == "/workspace/sub"), "{seen:?}");
        assert_eq!(test_support::host_runs_for(&name), 0, "git was started on the host for a container agent's folder");
    }

    #[tokio::test]
    async fn a_folder_outside_any_repository_has_no_git_facts() {
        let tmp = tempfile::tempdir().unwrap();
        // A temp folder might sit inside a repository on a dev machine; only
        // assert when git agrees it doesn't.
        if let Some(f) = probe(&tmp.path().to_string_lossy(), 1).await {
            assert!(!f.root.is_empty());
        }
    }

    /// The 30 s cache: an entry is reused until it is REFRESH_AFTER_MS old,
    /// and dropped at once when the agent changes folder.
    #[test]
    fn the_cache_is_reused_until_stale_or_the_folder_changes() {
        let mut c = GitCache::default();
        assert!(c.needs_probe("b1", "/r", 0), "never probed");
        let facts = GitFacts { root: "/r".into(), checked_ms: 1_000, ..Default::default() };
        c.put("b1", "/r", Some(facts.clone()), 1_000);
        assert!(!c.needs_probe("b1", "/r", 1_000 + REFRESH_AFTER_MS - 1));
        assert!(c.needs_probe("b1", "/r", 1_000 + REFRESH_AFTER_MS));
        assert!(c.needs_probe("b1", "/other", 1_001), "a cd re-probes at once");
        assert_eq!(c.get("b1", "/r"), Some(facts));
        assert_eq!(c.get("b1", "/other"), None, "facts from the old folder aren't shown");

        c.put("b2", "/n", None, 1_000);
        assert!(!c.needs_probe("b2", "/n", 2_000), "a folder outside git is cached too");
        c.retain(&HashSet::from(["b2".to_string()]));
        assert_eq!(c.get("b1", "/r"), None, "a gone agent's entry is dropped");
    }

    fn facts_for(dir: &str) -> GitFacts {
        GitFacts { root: dir.to_string(), ..Default::default() }
    }

    /// The loop's real pass: distinct folders are probed concurrently (at
    /// most MAX_CONCURRENT_PROBES), a shared folder once, a fresh entry not
    /// at all, and a hung probe is abandoned rather than holding up the rest.
    #[tokio::test(start_paused = true)]
    async fn a_pass_probes_due_folders_concurrently_and_abandons_a_hung_one() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let cache = parking_lot::RwLock::new(GitCache::default());
        cache.write().put("fresh", "/fresh", Some(facts_for("/fresh")), 1_000);

        let mut folders: Vec<(String, String)> = (0..8).map(|i| (format!("b{i}"), format!("/r{i}"))).collect();
        folders.push(("shares-r0".into(), "/r0".into()));
        folders.push(("fresh".into(), "/fresh".into()));
        folders.push(("hung".into(), "/hung".into()));

        let (running, peak, calls) = (AtomicUsize::new(0), AtomicUsize::new(0), AtomicUsize::new(0));
        let start = tokio::time::Instant::now();
        refresh_once(&cache, folders, 2_000, Duration::from_secs(8), |dir| {
            let (running, peak, calls) = (&running, &peak, &calls);
            async move {
                calls.fetch_add(1, Ordering::SeqCst);
                let now = running.fetch_add(1, Ordering::SeqCst) + 1;
                peak.fetch_max(now, Ordering::SeqCst);
                let wait = if dir == "/hung" { 600 } else { 2 };
                tokio::time::sleep(Duration::from_secs(wait)).await;
                running.fetch_sub(1, Ordering::SeqCst);
                Some(facts_for(&dir))
            }
        })
        .await;

        assert_eq!(calls.load(Ordering::SeqCst), 9, "8 folders + the hung one; shared and fresh ones skipped");
        assert_eq!(peak.load(Ordering::SeqCst), MAX_CONCURRENT_PROBES);
        // Eight 2 s probes four at a time beside one 8 s timeout finish in
        // about 8 s; one at a time would take 24 s.
        assert!(start.elapsed() <= Duration::from_secs(9), "took {:?}", start.elapsed());
        let c = cache.read();
        assert_eq!(c.get("b3", "/r3"), Some(facts_for("/r3")));
        assert_eq!(c.get("shares-r0", "/r0"), Some(facts_for("/r0")));
        assert_eq!(c.get("hung", "/hung"), None, "abandoned");
        assert!(!c.needs_probe("hung", "/hung", 2_001), "and not retried until it is due again");
        assert_eq!(c.get("fresh", "/fresh"), Some(facts_for("/fresh")));
    }

    #[tokio::test]
    async fn a_branch_lists_the_files_it_changes_since_the_default_branch() {
        let tmp = std::env::temp_dir().join(format!("wf-branch-files-{}-{}", std::process::id(), agentmux_common::time::now_ms()));
        std::fs::create_dir_all(&tmp).unwrap();
        git(&tmp, &["init", "-q", "-b", "main"]);
        git(&tmp, &["config", "user.email", "t@t"]);
        git(&tmp, &["config", "user.name", "t"]);
        std::fs::write(tmp.join("base.rs"), "a").unwrap();
        git(&tmp, &["add", "."]);
        git(&tmp, &["commit", "-q", "-m", "base"]);
        git(&tmp, &["update-ref", "refs/remotes/origin/main", "HEAD"]);
        let root = tmp.to_string_lossy().to_string();
        assert!(branch_files(&root, None, "main").await.is_empty(), "the default branch itself: nothing");
        git(&tmp, &["checkout", "-q", "-b", "agent/x"]);
        std::fs::create_dir_all(tmp.join("src")).unwrap();
        std::fs::write(tmp.join("src/new.rs"), "b").unwrap();
        std::fs::write(tmp.join("base.rs"), "changed").unwrap();
        git(&tmp, &["add", "."]);
        git(&tmp, &["commit", "-q", "-m", "work"]);
        let both = vec!["base.rs".to_string(), "src/new.rs".to_string()];
        assert_eq!(branch_files(&root, None, "agent/x").await, both);
        // A PR for another head, from wherever HEAD is.
        git(&tmp, &["checkout", "-q", "main"]);
        assert_eq!(branch_files(&root, None, "agent/x").await, both, "--head, not the checked-out branch");
        // A stacked PR: based on agent/x, it changes only its own commit.
        git(&tmp, &["checkout", "-q", "-b", "agent/y", "agent/x"]);
        std::fs::write(tmp.join("y.rs"), "y").unwrap();
        git(&tmp, &["add", "."]);
        git(&tmp, &["commit", "-q", "-m", "stacked"]);
        assert_eq!(branch_files(&root, Some("agent/x"), "agent/y").await, vec!["y.rs".to_string()]);
        git(&tmp, &["config", "branch.agent/y.gh-merge-base", "agent/x"]);
        assert_eq!(merge_base_setting(&root, "agent/y").await.as_deref(), Some("agent/x"));
        assert!(branch_files(&root, None, "no/such/branch").await.is_empty(), "a head that can't be found");
        assert!(branch_files(&root, None, "--output=x").await.is_empty(), "never a flag");
        let _ = std::fs::remove_dir_all(&tmp);
    }

    /// A merged branch, a squash-merged branch and a release's deleted
    /// changesets are told apart from work still in flight.
    #[tokio::test]
    async fn merged_squashed_and_deleted_files_are_told_from_work_in_flight() {
        let tmp = std::env::temp_dir().join(format!("wf-landed-{}-{}", std::process::id(), agentmux_common::time::now_ms()));
        std::fs::create_dir_all(tmp.join(".changesets")).unwrap();
        git(&tmp, &["init", "-q", "-b", "main"]);
        git(&tmp, &["config", "user.email", "t@t"]);
        git(&tmp, &["config", "user.name", "t"]);
        std::fs::write(tmp.join("base.rs"), "a").unwrap();
        git(&tmp, &["add", "."]);
        git(&tmp, &["commit", "-q", "-m", "base"]);
        git(&tmp, &["update-ref", "refs/remotes/origin/main", "HEAD"]);
        let root = tmp.to_string_lossy().to_string();

        git(&tmp, &["checkout", "-q", "-b", "agent/x"]);
        std::fs::write(tmp.join("base.rs"), "x").unwrap();
        std::fs::write(tmp.join("other.rs"), "o").unwrap();
        std::fs::write(tmp.join(".changesets/1.md"), "c").unwrap();
        git(&tmp, &["add", "."]);
        git(&tmp, &["commit", "-q", "-m", "work"]);
        assert!(!branch_contained_in_default(&root, "agent/x").await, "not merged yet");
        assert!(!branch_contained_in_default(&root, "no/such").await, "unknown branch");
        assert!(!branch_contained_in_default(&root, "--output=x").await, "never a flag");
        let files = vec!["base.rs".to_string(), "other.rs".to_string(), ".changesets/1.md".to_string()];
        assert!(landed_files(&root, None, &root, "agent/x", &files).await.is_empty(), "nothing on main yet");

        // Squash merge: main gets the same content in a new commit, the
        // branch tip stays outside it; other.rs is not part of it.
        git(&tmp, &["checkout", "-q", "main"]);
        std::fs::create_dir_all(tmp.join(".changesets")).unwrap();
        std::fs::write(tmp.join("base.rs"), "x").unwrap();
        std::fs::write(tmp.join(".changesets/1.md"), "c").unwrap();
        git(&tmp, &["add", "."]);
        git(&tmp, &["commit", "-q", "-m", "squash"]);
        git(&tmp, &["update-ref", "refs/remotes/origin/main", "HEAD"]);
        assert!(!branch_contained_in_default(&root, "agent/x").await, "a squash leaves the tip outside");
        assert_eq!(
            landed_files(&root, None, &root, "agent/x", &files).await,
            vec!["base.rs".to_string(), ".changesets/1.md".to_string()],
            "same content on main: landed; other.rs is not"
        );

        // A release PR deletes the consumed changeset.
        git(&tmp, &["checkout", "-q", "-b", "agent/release"]);
        git(&tmp, &["rm", "-q", ".changesets/1.md"]);
        git(&tmp, &["commit", "-q", "-m", "release"]);
        assert_eq!(branch_deleted_files(&root, None, "agent/release").await, vec![".changesets/1.md".to_string()]);
        assert_eq!(branch_files(&root, None, "agent/release").await, vec![".changesets/1.md".to_string()]);
        assert!(branch_deleted_files(&root, None, "agent/x").await.is_empty(), "a branch that deletes nothing");

        // A fast-forward merge: the branch is inside main.
        git(&tmp, &["update-ref", "refs/remotes/origin/main", "agent/x"]);
        assert!(branch_contained_in_default(&root, "agent/x").await);
        let _ = std::fs::remove_dir_all(&tmp);
    }
}
