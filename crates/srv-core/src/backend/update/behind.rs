// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Other instances of this install that still run an older version (docs/specs/SPEC_HEADLESS_UPGRADES_ITSELF_2026_12_03.md section
//! 8.1): channels share one install folder and one `current` link, so an upgrade moves `current` for all of them and restarts only the
//! one asked. The others keep their old version's program until they restart. `agentmux update --check` says which, so the person can
//! move them (`agentmux --channel <name> restart`).

use std::path::{Path, PathBuf};

use super::prune::{current_name, in_use, resolved, running_processes};

/// What one instance's `server.json` says that matters here.
struct Record {
    pid: u32,
    version: String,
    srv: PathBuf,
}

fn read(dir: &Path) -> Option<Record> {
    let value: serde_json::Value = serde_json::from_slice(&std::fs::read(dir.join("server.json")).ok()?).ok()?;
    Some(Record { pid: u32::try_from(value.get("pid")?.as_u64()?).ok()?, version: value.get("version")?.as_str()?.to_string(), srv: PathBuf::from(value.get("srv")?.as_str()?) })
}

/// The instances beside `own_dir` (its sibling channel folders) that run a program of the install in `base` at a version other than
/// `installed`, as `<channel> runs <version>`, by channel name. An instance counts only while the process its record names is running
/// the program the record names (a record a crash left behind names nothing, even when another channel runs the same program), and
/// only when that program is in `base` (another install's channel is not moved by a restart here). `running` is the processes
/// running now, with the program each runs from.
pub(crate) fn behind_in(base: &Path, own_dir: &Path, installed: &str, running: &[(u32, PathBuf)]) -> Vec<String> {
    let Some(channels) = own_dir.parent() else { return Vec::new() };
    let own = own_dir.file_name().map(|n| n.to_os_string());
    let mut behind: Vec<(String, String)> = std::fs::read_dir(channels)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|entry| Some(entry.file_name()) != own)
        .filter_map(|entry| {
            let record = read(&entry.path())?;
            let alive = running.iter().any(|(pid, program)| *pid == record.pid && resolved(program) == resolved(&record.srv));
            (alive && in_use(base, std::slice::from_ref(&record.srv)) && record.version != installed)
                .then(|| (entry.file_name().to_string_lossy().into_owned(), record.version))
        })
        .collect();
    behind.sort();
    behind.into_iter().map(|(channel, version)| format!("{channel} runs {version}")).collect()
}

/// [`behind_in`] against the version the install's `current` link leads to (what a restart would run), which is not always the version
/// this server runs; empty when the link is not there.
fn behind_current(base: &Path, own_dir: &Path, running: &[(u32, PathBuf)]) -> Vec<String> {
    match current_name(base) {
        Some(installed) => behind_in(base, own_dir, &installed, running),
        None => Vec::new(),
    }
}

/// [`behind_current`] for this server's own instance folder; empty when it is not known.
pub fn behind_now(base: &Path) -> Vec<String> {
    match std::env::var_os("AGENTMUX_INSTANCE_DIR").filter(|d| !d.is_empty()) {
        Some(own) => behind_current(base, Path::new(&own), &running_processes()),
        None => Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn instance(channels: &Path, name: &str, pid: u32, version: &str, srv: &Path) {
        let dir = channels.join(name);
        std::fs::create_dir_all(&dir).unwrap();
        let record = serde_json::json!({ "pid": pid, "version": version, "channel": name, "srv": srv });
        std::fs::write(dir.join("server.json"), record.to_string()).unwrap();
    }

    fn program(base: &Path, version: &str) -> PathBuf {
        let path = base.join(version).join("bin").join("agentmux-srv");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, b"x").unwrap();
        path
    }

    #[test]
    fn an_instance_still_running_an_older_program_of_this_install_is_named() {
        let dir = tempfile::tempdir().unwrap();
        let base = dir.path().join("headless");
        let channels = dir.path().join("channels");
        let (old, new) = (program(&base, "0.60.54"), program(&base, "0.60.57"));
        instance(&channels, "headless", 10, "0.60.57", &new);
        instance(&channels, "work", 20, "0.60.54", &old);
        instance(&channels, "play", 30, "0.60.54", &old);
        let running = [(20, old.clone()), (30, old), (10, new)];
        assert_eq!(behind_in(&base, &channels.join("headless"), "0.60.57", &running), ["play runs 0.60.54", "work runs 0.60.54"]);
    }

    #[cfg(unix)]
    #[test]
    fn instances_are_compared_with_the_installed_version_not_the_one_this_server_runs() {
        let dir = tempfile::tempdir().unwrap();
        let base = dir.path().join("headless");
        let channels = dir.path().join("channels");
        let (old, new) = (program(&base, "0.60.54"), program(&base, "0.60.57"));
        std::os::unix::fs::symlink(base.join("0.60.57"), base.join("current")).unwrap();
        // This server still runs 0.60.54; the others already run what `current` leads to.
        instance(&channels, "headless", 10, "0.60.54", &old);
        instance(&channels, "work", 20, "0.60.57", &new);
        let running = [(10, old), (20, new)];
        assert!(behind_current(&base, &channels.join("headless"), &running).is_empty());
        assert!(behind_current(&dir.path().join("no-install"), &channels.join("headless"), &running).is_empty());
    }

    #[test]
    fn an_instance_on_the_installed_version_a_dead_one_and_another_installs_are_not() {
        let dir = tempfile::tempdir().unwrap();
        let base = dir.path().join("headless");
        let other_base = dir.path().join("elsewhere");
        let channels = dir.path().join("channels");
        let (old, new) = (program(&base, "0.60.54"), program(&base, "0.60.57"));
        let foreign = program(&other_base, "0.60.54");
        instance(&channels, "headless", 10, "0.60.57", &new);
        instance(&channels, "same", 20, "0.60.57", &new);
        instance(&channels, "dead", 30, "0.60.54", &old);
        instance(&channels, "foreign", 40, "0.60.54", &foreign);
        std::fs::create_dir_all(channels.join("empty")).unwrap();
        let running = [(10, new.clone()), (20, new), (40, foreign)]; // the old program of this install is not running
        assert!(behind_in(&base, &channels.join("headless"), "0.60.57", &running).is_empty());
    }

    #[test]
    fn a_record_a_crash_left_is_not_alive_because_another_channel_runs_the_same_program() {
        let dir = tempfile::tempdir().unwrap();
        let base = dir.path().join("headless");
        let channels = dir.path().join("channels");
        let (old, new) = (program(&base, "0.60.54"), program(&base, "0.60.57"));
        instance(&channels, "headless", 10, "0.60.57", &new);
        instance(&channels, "work", 20, "0.60.54", &old); // really running
        instance(&channels, "crashed", 99, "0.60.54", &old); // its process is gone; pid 99 runs nothing, or another program
        let running = [(10, new.clone()), (20, old.clone()), (99, new)];
        assert_eq!(behind_in(&base, &channels.join("headless"), "0.60.57", &running), ["work runs 0.60.54"]);
    }
}
