// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Which agents the user has let use which SSH hosts (spec §8.2 of
//! SPEC_REMOTE_TERMINALS_AND_DURABLE_SESSIONS_2026_10_02.md).
//!
//! An agent on another machine uses the user's SSH identity, so access is
//! opt-in per agent and host: the first time, the user is asked (which agent,
//! which host, what it wants to run) and answers once or always. "Always" is
//! remembered here, in `ssh-agent-access.json` under AgentMux's config dir;
//! "once" is not stored at all. A host is its connection name, trimmed and
//! compared exactly (an ssh config alias is case-sensitive); an agent id
//! ignores case.

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde::{Deserialize, Serialize};

const FILE_NAME: &str = "ssh-agent-access.json";

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
struct Grants {
    #[serde(default)]
    always: Vec<Grant>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Grant {
    agent: String,
    connection: String,
}

/// Serializes read-modify-write of the file within this srv.
static LOCK: Mutex<()> = Mutex::new(());

fn path_in(config_home: &Path) -> PathBuf {
    config_home.join(FILE_NAME)
}

/// The grants in `path`: none when the file is missing, an error when it is there and can't be read or understood. An unreadable file
/// is not an empty one: a save on top of it would keep only the one new grant and lose the rest.
fn read_checked(path: &Path) -> std::io::Result<Grants> {
    match std::fs::read_to_string(path) {
        Ok(text) => serde_json::from_str(&text)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, format!("{} can't be understood ({e})", path.display()))),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Grants::default()),
        Err(e) => Err(e),
    }
}

/// [`read_checked`] to look something up: an unreadable file grants nothing (the agent is asked again) and lists nothing, and says
/// why in the log. Nothing is written.
fn read(path: &Path) -> Grants {
    read_checked(path).unwrap_or_else(|e| {
        tracing::warn!(error = %e, "ssh access: the file of \"always\" grants could not be read; none is honoured, and none is changed");
        Grants::default()
    })
}

/// Whether the user said "always" for `agent` on `connection`.
pub fn always_allowed_in(config_home: &Path, agent: &str, connection: &str) -> bool {
    let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    read(&path_in(config_home))
        .always
        .iter()
        .any(|g| g.agent.eq_ignore_ascii_case(agent) && g.connection == connection.trim())
}

/// Remember "always" for `agent` on `connection`.
pub fn remember_in(config_home: &Path, agent: &str, connection: &str) -> std::io::Result<()> {
    let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let path = path_in(config_home);
    let mut grants = read_checked(&path)?;
    let grant = Grant {
        agent: agent.to_ascii_lowercase(),
        connection: connection.trim().to_string(),
    };
    if !grants.always.contains(&grant) {
        grants.always.push(grant);
    }
    std::fs::create_dir_all(config_home)?;
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, serde_json::to_vec_pretty(&grants).unwrap_or_default())?;
    std::fs::rename(&tmp, &path)
}

/// [`always_allowed_in`] under this instance's config dir.
pub fn always_allowed(agent: &str, connection: &str) -> bool {
    always_allowed_in(
        &crate::backend::base::get_mux_config_dir(),
        agent,
        connection,
    )
}

/// Forget "always" for `agent` on `connection` (Remotes' Revoke,
/// SPEC_REMOTES_PANE_2026_10_05.md §4.10): the agent is asked again on its
/// next use of the host. `false` if there was no such grant.
pub fn revoke_in(config_home: &Path, agent: &str, connection: &str) -> std::io::Result<bool> {
    let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let path = path_in(config_home);
    let mut grants = read_checked(&path)?;
    let before = grants.always.len();
    grants
        .always
        .retain(|g| !(g.agent.eq_ignore_ascii_case(agent) && g.connection == connection.trim()));
    if grants.always.len() == before {
        return Ok(false);
    }
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, serde_json::to_vec_pretty(&grants).unwrap_or_default())?;
    std::fs::rename(&tmp, &path)?;
    Ok(true)
}

/// [`revoke_in`] under this instance's config dir.
pub fn revoke(agent: &str, connection: &str) -> std::io::Result<bool> {
    revoke_in(&crate::backend::base::get_mux_config_dir(), agent, connection)
}

/// Every "always" grant, as `(agent, connection)` (Connectors → Remotes lists them
/// per host, SPEC_REMOTES_PANE_2026_10_05.md §4.10).
pub fn all_in(config_home: &Path) -> Vec<(String, String)> {
    let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    read(&path_in(config_home))
        .always
        .into_iter()
        .map(|g| (g.agent, g.connection))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn always_is_remembered_per_agent_and_host() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path();
        assert!(
            !always_allowed_in(home, "korp", "area54"),
            "nothing until the user says so"
        );
        remember_in(home, "Korp", "area54").unwrap();
        remember_in(home, "korp", "area54").unwrap();
        assert!(always_allowed_in(home, "korp", "area54"));
        assert!(
            always_allowed_in(home, "KORP", " area54 "),
            "agent ids ignore case"
        );
        assert!(
            !always_allowed_in(home, "korp", "Area54"),
            "host names are exact"
        );
        assert!(
            !always_allowed_in(home, "agentx", "area54"),
            "another agent is asked"
        );
        assert!(
            !always_allowed_in(home, "korp", "nas"),
            "another host is asked"
        );
        let text = std::fs::read_to_string(home.join(FILE_NAME)).unwrap();
        assert_eq!(text.matches("area54").count(), 1, "stored once: {text}");
    }

    #[test]
    fn revoking_asks_again_and_leaves_the_others() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path();
        remember_in(home, "korp", "area54").unwrap();
        remember_in(home, "korp", "nas").unwrap();
        remember_in(home, "agentx", "area54").unwrap();
        assert!(revoke_in(home, "KORP", " area54 ").unwrap());
        assert!(!always_allowed_in(home, "korp", "area54"));
        assert!(always_allowed_in(home, "korp", "nas"), "another host keeps its grant");
        assert!(always_allowed_in(home, "agentx", "area54"), "another agent keeps its grant");
        assert!(!revoke_in(home, "korp", "area54").unwrap(), "nothing left to revoke");
    }

    #[test]
    fn an_unreadable_file_grants_nothing() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join(FILE_NAME), "not json").unwrap();
        assert!(!always_allowed_in(dir.path(), "korp", "area54"));
    }

    #[test]
    fn a_file_that_cannot_be_read_is_never_saved_over() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path();
        remember_in(home, "korp", "area54").unwrap();
        remember_in(home, "korp", "nas").unwrap();
        let path = home.join(FILE_NAME);
        // Damaged: the grants in it are lost to the reader, but not to the person who can repair the file.
        std::fs::write(&path, b"{\"always\": [ {\"agent\": \"korp\", ").unwrap();
        let before = std::fs::read(&path).unwrap();
        assert!(remember_in(home, "agentx", "area54").is_err(), "a grant is not saved on top of a file that can't be read");
        assert!(revoke_in(home, "korp", "nas").is_err(), "and nothing is revoked or reported as absent");
        assert_eq!(std::fs::read(&path).unwrap(), before, "the original bytes survive");
        assert!(!always_allowed_in(home, "korp", "area54") && all_in(home).is_empty(), "nothing is honoured while it is unreadable");
        assert!(!path.with_extension("json.tmp").exists(), "no temporary file is left");
    }

    #[test]
    fn a_missing_file_is_an_empty_list_and_the_first_grant_creates_it() {
        let dir = tempfile::tempdir().unwrap();
        assert!(all_in(dir.path()).is_empty());
        assert!(!revoke_in(dir.path(), "korp", "area54").unwrap());
        remember_in(dir.path(), "korp", "area54").unwrap();
        assert!(always_allowed_in(dir.path(), "korp", "area54"));
    }
}
