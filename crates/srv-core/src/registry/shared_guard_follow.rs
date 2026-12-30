// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A srv that is about to give the shared folder up to an older AgentMux Headless brings that Headless to its own version.
//!
//! The desktop's version moves on its own (the installer, the store), and a Headless install keeps the version it was
//! on until someone updates it. The shared-folder guard then has two versions at once, and the one that started second
//! ran without the person's accounts. So the second one asks the Headless to update, the way `agentmux update --yes` does:
//! it proves the key to that server, and the server decides whether the run is the person's own (`confirm_peer` in
//! `agentmux-srv`), downloads, verifies and switches. Nothing here changes who may upgrade what. On Linux a run that another
//! server started is not shown to be the person's: the Headless starts nothing, the update ends at once, and the person is told
//! to run `agentmux update` for it.
//!
//! The answer to "who is the owner, and where is its server" comes from the owner's own record, `server.json` in its channel's
//! folder (`agentmux`'s `state.rs` writes it). It is a hint: the pid and the version must still match the guard's file.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use serde::Deserialize;

use super::Writer;

/// How long a srv that has started the Headless's update waits for that Headless to leave, instead of the usual wait. The Headless
/// first waits for its agents to finish their turns, then downloads, switches and restarts.
pub(super) const UPDATE_WAIT: Duration = Duration::from_secs(120);

/// What a srv does about the Headless that holds the shared folder.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Follow {
    /// Ask this Headless server to update to this srv's version.
    Update(Target),
    /// Nothing can be done from here; the person is told what to do.
    Nothing(Why),
}

/// Why this srv does not ask for an update.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Why {
    /// The owner is a desktop: the person updates it.
    Desktop,
    /// The owner is a Headless on this srv's version or a newer one: this srv is the one to update.
    NotOlder,
    /// The owner is an older Headless, but its server's record or program cannot be found.
    NoRecord,
}

/// The Headless server `agentmux-srv update` is run against.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Target {
    pub srv: PathBuf,
    pub port: u16,
    pub key_file: PathBuf,
    /// The server's own record: the client finds the new key there after the server restarts onto the new version.
    pub state_file: PathBuf,
}

/// `server.json`, as far as this reads it.
#[derive(Debug, Deserialize)]
struct Record {
    pid: u32,
    version: String,
    web_port: u16,
    key_file: PathBuf,
    srv: PathBuf,
}

/// The numbers of a version (`0.60.59`, with anything after a `-` or `+` left off), or `None` when it has none.
fn core(version: &str) -> Option<Vec<u64>> {
    let head = version.split(['-', '+']).next()?;
    let numbers: Option<Vec<u64>> = head.split('.').map(|p| p.parse().ok()).collect();
    numbers.filter(|n| !n.is_empty())
}

/// Is `a` an older version than `b`? Only the numbers are compared, as the updater does.
pub(super) fn older(a: &str, b: &str) -> bool {
    matches!((core(a), core(b)), (Some(a), Some(b)) if a < b)
}

/// A channel name that is one plain folder name.
fn plain(channel: &str) -> bool {
    !channel.is_empty() && channel.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

fn record_of(shared_root: &Path, owner: &Writer) -> Option<(Record, PathBuf)> {
    if !plain(&owner.channel) {
        return None;
    }
    let file = shared_root.parent()?.join("channels").join(&owner.channel).join("server.json");
    let record: Record = serde_json::from_slice(&std::fs::read(&file).ok()?).ok()?;
    // A record left by a server that is gone, or one that is another server's, is not this owner's.
    (record.pid == owner.pid && record.version == owner.version && record.srv.is_file() && record.key_file.is_file()).then_some((record, file))
}

/// The web port the Headless `owner` answers on, from its own record; `None` when there is no record that is this owner's.
pub(super) fn web_port_of(shared_root: &Path, owner: &Writer) -> Option<u16> {
    record_of(shared_root, owner).map(|(record, _)| record.web_port)
}

/// What `me_version` does about `owner`, which holds the folder `shared_root` belongs to.
pub(super) fn decide(shared_root: &Path, owner: &Writer, me_version: &str) -> Follow {
    if !owner.headless {
        return Follow::Nothing(Why::Desktop);
    }
    if !older(&owner.version, me_version) {
        return Follow::Nothing(Why::NotOlder);
    }
    match record_of(shared_root, owner) {
        Some((r, state_file)) => Follow::Update(Target { srv: r.srv, port: r.web_port, key_file: r.key_file, state_file }),
        None => Follow::Nothing(Why::NoRecord),
    }
}

/// The arguments of `agentmux-srv update` that bring the server to `version` without asking.
pub(super) fn update_args(target: &Target, version: &str) -> Vec<String> {
    let mut args = vec!["update".to_string(), "--port".to_string(), target.port.to_string(), "--key-file".to_string()];
    args.push(target.key_file.to_string_lossy().into_owned());
    args.extend(["--yes".to_string(), "--version".to_string(), version.to_string()]);
    args
}

/// Start the update and leave it running: it follows the Headless's restart for as long as that takes. The child is returned so
/// that its end can be seen: an update that ends while the Headless is still there did not work.
pub(super) fn start(target: &Target, version: &str) -> Option<std::process::Child> {
    let mut command = Command::new(&target.srv);
    command.args(update_args(target, version)).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    // This srv's own instance identity is not the client's to carry; the client is told where the server's record is, as
    // `agentmux update` tells it.
    crate::backend::pane_env::sanitize_external_std_command(&mut command);
    command.env("AGENTMUX_SERVER_STATE_FILE", &target.state_file);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(agentmux_common::win32::CREATE_NO_WINDOW);
    }
    match command.spawn() {
        Ok(child) => {
            tracing::info!(pid = child.id(), %version, "shared guard: asked the Headless that holds the shared folder to update to this version");
            Some(child)
        }
        Err(e) => {
            tracing::warn!(error = %e, srv = %target.srv.display(), "shared guard: couldn't start the Headless's update");
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn headless(pid: u32, version: &str, channel: &str) -> Writer {
        Writer { pid, started_s: 1, start_mark: None, version: version.into(), channel: channel.into(), headless: true }
    }

    #[test]
    fn only_a_lower_number_is_older() {
        assert!(older("0.60.58", "0.60.59"));
        assert!(older("0.9.0", "0.60.0"), "numbers, not text");
        assert!(!older("0.60.59", "0.60.59"));
        assert!(!older("0.60.60", "0.60.59"));
        assert!(!older("local", "0.60.59"), "a version with no numbers is never called older");
        assert!(older("0.60.58-beta.1", "0.60.59"));
    }

    /// `<home>/shared` and `<home>/channels/headless/server.json` with a program and a key beside it.
    fn install(home: &Path, pid: u32, version: &str) -> PathBuf {
        let chan = home.join("channels").join("headless");
        std::fs::create_dir_all(&chan).unwrap();
        std::fs::create_dir_all(home.join("shared")).unwrap();
        let (srv, key) = (chan.join("agentmux-srv"), chan.join("key"));
        std::fs::write(&srv, "").unwrap();
        std::fs::write(&key, "").unwrap();
        let json = serde_json::json!({
            "pid": pid, "version": version, "channel": "headless", "web_port": 7380, "ws_port": 7381, "started_unix": 1,
            "key_file": key, "data_dir": chan, "srv": srv,
        });
        std::fs::write(chan.join("server.json"), json.to_string()).unwrap();
        home.join("shared")
    }

    #[test]
    fn an_older_headless_with_a_record_is_asked_to_update() {
        let home = tempfile::tempdir().unwrap();
        let shared = install(home.path(), 10, "0.60.58");
        let Follow::Update(t) = decide(&shared, &headless(10, "0.60.58", "headless"), "0.60.59") else { panic!("an older Headless is updated") };
        assert_eq!(t.port, 7380);
        let args = update_args(&t, "0.60.59");
        assert_eq!(args[0], "update");
        assert!(args.windows(2).any(|w| w == ["--version", "0.60.59"]) && args.contains(&"--yes".to_string()), "{args:?}");
        assert!(!args.contains(&"--now".to_string()), "its agents finish their turns first");
    }

    #[test]
    fn a_desktop_a_newer_headless_or_a_record_that_does_not_match_is_left_alone() {
        let home = tempfile::tempdir().unwrap();
        let shared = install(home.path(), 10, "0.60.58");
        let desktop = Writer { headless: false, ..headless(10, "0.60.58", "stable") };
        assert_eq!(decide(&shared, &desktop, "0.60.59"), Follow::Nothing(Why::Desktop));
        assert_eq!(decide(&shared, &headless(10, "0.60.60", "headless"), "0.60.59"), Follow::Nothing(Why::NotOlder));
        assert_eq!(decide(&shared, &headless(10, "0.60.59", "headless"), "0.60.59"), Follow::Nothing(Why::NotOlder));
        // The record names another process or another version: a server that is gone left it.
        assert_eq!(decide(&shared, &headless(11, "0.60.58", "headless"), "0.60.59"), Follow::Nothing(Why::NoRecord));
        assert_eq!(decide(&shared, &headless(10, "0.60.57", "headless"), "0.60.59"), Follow::Nothing(Why::NoRecord));
        // A channel name is one folder name, never a path.
        assert_eq!(decide(&shared, &headless(10, "0.60.58", "../headless"), "0.60.59"), Follow::Nothing(Why::NoRecord));
        assert_eq!(decide(&shared, &headless(10, "0.60.58", ""), "0.60.59"), Follow::Nothing(Why::NoRecord));
    }
}
