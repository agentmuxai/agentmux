// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A start of an agent whose ended session files this same server is removing.
//!
//! The removal holds the agent's single-live-instance lease, so that the agent cannot start in the middle of it
//! (`provider_sessions`). It is not the agent running somewhere: a start asks the removal to stop at its next file,
//! waits for it, and goes on. A lease of any other holder, in another server or in another pane of this one, is not
//! known here and is refused as before.

use std::collections::HashMap;
use std::sync::{LazyLock, Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// How long a start waits for the removal to let go. It looks before each file, so this is the time for one file.
const LET_GO_WAIT: Duration = Duration::from_secs(10);
/// How long after a start asked no removal begins: the start checks first and takes the lease only later, after the
/// agent's environment is made. A start that takes longer asks again when it takes the lease.
const START_TIME: Duration = Duration::from_secs(60);
const LOOK_EVERY: Duration = Duration::from_millis(20);

#[derive(Default)]
struct Agents {
    /// Removals under way, by agent uid.
    removing: HashMap<String, usize>,
    /// When a start last asked, by agent uid.
    starting: HashMap<String, Instant>,
}

impl Agents {
    fn is_starting(&self, uid: &str) -> bool {
        self.starting.get(uid).is_some_and(|at| at.elapsed() < START_TIME)
    }
}

static AGENTS: LazyLock<Mutex<Agents>> = LazyLock::new(Default::default);

fn agents() -> MutexGuard<'static, Agents> {
    AGENTS.lock().unwrap_or_else(|e| e.into_inner())
}

/// A removal under way. Drop it after the lease was let go.
pub struct Removal(String);

impl Removal {
    /// `None` while the agent is starting: its files are left for the next pass.
    pub fn begin(uid: &str) -> Option<Self> {
        let mut agents = agents();
        if agents.is_starting(uid) {
            return None;
        }
        *agents.removing.entry(uid.to_string()).or_default() += 1;
        Some(Self(uid.to_string()))
    }

    /// Whether the agent wants to start: the removal stops before it touches another file.
    pub fn is_asked_to_stop(&self) -> bool {
        agents().is_starting(&self.0)
    }
}

impl Drop for Removal {
    fn drop(&mut self) {
        let mut agents = agents();
        if let Some(n) = agents.removing.get_mut(&self.0) {
            *n -= 1;
            if *n == 0 {
                agents.removing.remove(&self.0);
            }
        }
    }
}

/// Says that `uid` is starting. From here on no removal begins, and one under way stops at its next file.
fn ask(uid: &str) {
    let mut agents = agents();
    agents.starting.retain(|_, at| at.elapsed() < START_TIME);
    agents.starting.insert(uid.to_string(), Instant::now());
}

fn is_removing(uid: &str) -> bool {
    agents().removing.contains_key(uid)
}

fn refusal(uid: &str, agent: &str) -> String {
    tracing::warn!(agent, uid, "agent_admission.denied: this server is still removing the agent's ended session files");
    let agent = if agent.is_empty() { "this agent" } else { agent };
    format!("AgentMux is still clearing away files of {agent}'s ended sessions. Try again in a moment.")
}

/// Before a start of `uid`: this server's own removal of its files, if there is one, has ended when this returns.
/// `Err` is the refusal a user sees when it did not end in time.
pub async fn make_way(uid: &str, agent: &str) -> Result<(), String> {
    ask(uid);
    let since = Instant::now();
    while is_removing(uid) {
        if since.elapsed() >= LET_GO_WAIT {
            return Err(refusal(uid, agent));
        }
        tokio::time::sleep(LOOK_EVERY).await;
    }
    Ok(())
}

/// [`make_way`] for a caller that takes the lease and cannot await. An early check has nearly always waited before it.
pub fn make_way_blocking(uid: &str, agent: &str) -> Result<(), String> {
    make_way_within(uid, agent, LET_GO_WAIT)
}

fn make_way_within(uid: &str, agent: &str, limit: Duration) -> Result<(), String> {
    ask(uid);
    let since = Instant::now();
    while is_removing(uid) {
        if since.elapsed() >= limit {
            return Err(refusal(uid, agent));
        }
        std::thread::sleep(LOOK_EVERY);
    }
    Ok(())
}

#[cfg(test)]
#[path = "cleanup_hold_tests.rs"]
mod tests;
