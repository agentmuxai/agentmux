// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A short, reasoned grant to push one repository's workflow files.
//!
//! An agent's GitHub push token writes contents but not `.github/workflows`, unless the person listed the agent in the
//! account's `workflows_agents` (`github_connect::workflows_allowed`). Without that, a branch that touches a workflow file
//! is refused by GitHub, and a container agent had no way to say "I need this one push": it handed a patch to another agent.
//!
//! This is that way, shaped like `gh-agent sudo`: the agent states a reason, for one repository, and for the next
//! [`TTL`] the `git` push tokens it is newly given for that repository (and only those) carry workflows write. The call is recorded as the
//! agent, with its reason. The grant limits when workflows-write tokens are *issued*: one issued in that time works until GitHub
//! expires it (about an hour), and ending a grant does not recall it. Nothing else widens: the token is still one repository's, `gh` calls never get it, the publish guard
//! still scans the push, and the repository's own rules (a protected `main`, a review) still decide what merges.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

/// How long a grant lasts: long enough to commit and push, short enough that it is not a standing permission.
pub const TTL: Duration = Duration::from_secs(10 * 60);

/// The longest reason kept, and the shortest accepted (a word is not a reason).
const REASON_MAX: usize = 300;
const REASON_MIN: usize = 8;

/// What a request for a grant was turned down for.
#[derive(Debug, PartialEq, Eq)]
pub enum Refused {
    Repo,
    Reason,
}

impl std::fmt::Display for Refused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Refused::Repo => f.write_str("not a GitHub repository"),
            Refused::Reason => write!(f, "say why in a few words (at least {REASON_MIN} characters): what workflow change this push carries"),
        }
    }
}

#[derive(Default)]
pub struct Grants {
    /// (agent, owner/repo lowercase) → when it ends.
    until: HashMap<(String, String), Instant>,
}

fn key(agent: &str, owner: &str, repo: &str) -> (String, String) {
    (agent.to_ascii_lowercase(), format!("{owner}/{repo}").to_ascii_lowercase())
}

impl Grants {
    /// Grant `agent` workflows write on `owner/repo` until `now + TTL`. Returns the cleaned reason, for the record.
    pub fn grant(&mut self, now: Instant, agent: &str, owner: &str, repo: &str, reason: &str) -> Result<String, Refused> {
        if !super::gh_agent_token::is_name(owner) || !super::gh_agent_token::is_name(repo) {
            return Err(Refused::Repo);
        }
        let reason: String = reason.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(REASON_MAX).collect();
        if reason.chars().count() < REASON_MIN {
            return Err(Refused::Reason);
        }
        self.until.retain(|_, end| *end > now);
        self.until.insert(key(agent, owner, repo), now + TTL);
        Ok(reason)
    }

    /// Whether `agent`'s push tokens for `owner/repo` carry workflows write at `now`.
    pub fn active(&self, now: Instant, agent: &str, owner: &str, repo: &str) -> bool {
        self.until.get(&key(agent, owner, repo)).is_some_and(|end| *end > now)
    }

    /// End a grant early (the agent is done, or says so). `true` when there was one.
    pub fn revoke(&mut self, agent: &str, owner: &str, repo: &str) -> bool {
        self.until.remove(&key(agent, owner, repo)).is_some()
    }
}

fn global() -> &'static Mutex<Grants> {
    static G: OnceLock<Mutex<Grants>> = OnceLock::new();
    G.get_or_init(|| Mutex::new(Grants::default()))
}

/// Grant on this srv's own record.
pub fn grant(agent: &str, owner: &str, repo: &str, reason: &str) -> Result<String, Refused> {
    global().lock().unwrap_or_else(|e| e.into_inner()).grant(Instant::now(), agent, owner, repo, reason)
}

/// Whether a grant is in force on this srv's own record.
pub fn active(agent: &str, owner: &str, repo: &str) -> bool {
    global().lock().unwrap_or_else(|e| e.into_inner()).active(Instant::now(), agent, owner, repo)
}

/// End a grant on this srv's own record.
pub fn revoke(agent: &str, owner: &str, repo: &str) -> bool {
    global().lock().unwrap_or_else(|e| e.into_inner()).revoke(agent, owner, repo)
}

#[cfg(test)]
mod tests {
    use super::*;

    const WHY: &str = "fix the nightly workflow's cron";

    #[test]
    fn a_grant_is_for_one_agent_one_repository_and_ten_minutes() {
        let t0 = Instant::now();
        let mut g = Grants::default();
        g.grant(t0, "Winny", "agentmuxai", "agentmux", WHY).unwrap();
        assert!(g.active(t0 + Duration::from_secs(1), "winny", "AgentMuxAI", "agentmux"), "names compare without case");
        assert!(!g.active(t0, "tansy", "agentmuxai", "agentmux"), "another agent has none");
        assert!(!g.active(t0, "winny", "agentmuxai", "agentmux-docs"), "another repository has none");
        assert!(!g.active(t0 + TTL, "winny", "agentmuxai", "agentmux"), "it ends");
    }

    #[test]
    fn a_grant_needs_a_real_repository_and_a_reason() {
        let t0 = Instant::now();
        let mut g = Grants::default();
        assert_eq!(g.grant(t0, "w", "--x", "r", WHY), Err(Refused::Repo));
        assert_eq!(g.grant(t0, "w", "o", "a/b", WHY), Err(Refused::Repo));
        assert_eq!(g.grant(t0, "w", "o", "r", "ci"), Err(Refused::Reason));
        assert_eq!(g.grant(t0, "w", "o", "r", "        \n  "), Err(Refused::Reason));
        assert!(!g.active(t0, "w", "o", "r"), "a refused request grants nothing");
    }

    #[test]
    fn the_reason_is_kept_short_and_on_one_line() {
        let mut g = Grants::default();
        let long = format!("line one\nline two {}", "x".repeat(1000));
        let kept = g.grant(Instant::now(), "w", "o", "r", &long).unwrap();
        assert!(kept.starts_with("line one line two ") && kept.chars().count() == REASON_MAX, "{}", kept.len());
    }

    #[test]
    fn a_grant_can_be_ended_early() {
        let t0 = Instant::now();
        let mut g = Grants::default();
        g.grant(t0, "w", "o", "r", WHY).unwrap();
        assert!(g.revoke("W", "o", "R"));
        assert!(!g.active(t0, "w", "o", "r"));
        assert!(!g.revoke("w", "o", "r"));
    }
}
