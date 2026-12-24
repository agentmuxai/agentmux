// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What the server says after a Windows desktop upgrade that did not finish
//! (`docs/specs/SPEC_UNATTENDED_UPGRADES_NEVER_WAIT_ON_A_PERSON_2026_12_20.md` §4).
//!
//! The hand-off script of a `setup.exe` upgrade writes a record to `upgrade/` in the channel's instance folder
//! (`agentmux_common::desktop_upgrade`) and starts the version the person had, if it can. The server that starts next reads
//! the record here, the way Headless's `handover::recover` reads its own, and keeps one notice for the update chip and the
//! version panel (`AppUpdateStatus::upgrade_notice`). Nothing in it waits on a person: the notice stays until it is dismissed or
//! an upgrade to that version, or a newer one, has worked.
//!
//! One failure outlives "the version runs": setup refused because a file of an installed version differs while another channel
//! runs it, and the shared launcher then starts that very version. That notice goes when setup next finishes there
//! (`desktop_upgrade::SETUP_DONE`), or when a newer version runs.

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use agentmux_common::desktop_upgrade::{self, Record, Starting};
use agentmux_common::headless_upgrade::Outcome;
use serde::{Deserialize, Serialize};

use super::check::version_core;
use super::install::InstallKind;

/// Try again is offered again this long after the failed try.
pub const TRY_AGAIN_AFTER_SECS: u64 = 60;

/// The notice of an upgrade that did not finish, as every window shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct UpgradeNotice {
    /// `still_on_old` (the version the person had runs again: Try again and Dismiss) or `not_updated` (nothing could be started
    /// when it failed: the installer's own download link and Dismiss).
    pub kind: String,
    /// The version the upgrade was for.
    pub to: String,
    /// The version the person had.
    pub from: String,
    /// What the notice says, in one line.
    pub line: String,
    /// Try again is offered from this time (unix seconds): a minute after the failed try.
    #[ts(type = "number")]
    pub retry_after_unix: u64,
}

/// What to do with a record found at start.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Found {
    /// Say this.
    Say(UpgradeNotice),
    /// The record is over (the upgrade, or a later one, worked; or it is about another version): take it away.
    Drop,
}

/// The sentence for `reason`: a capital, and a full stop.
fn sentence(reason: &str) -> String {
    let reason = reason.trim().trim_end_matches('.');
    let mut chars = reason.chars();
    let first = chars.next().map(|c| c.to_uppercase().collect::<String>()).unwrap_or_default();
    format!("{first}{}.", chars.as_str())
}

/// The installer's own line: it stopped because AgentMux runs from the folder.
fn refused_while_running(reason: &str) -> bool {
    reason.trim_start().to_ascii_lowercase().starts_with("agentmux is running")
}

/// Whether `running` is the very version the record's upgrade was for.
fn runs_what_was_asked_for(record: &Record, running: &str) -> bool {
    version_core(running).is_some() && version_core(running) == version_core(&record.to)
}

/// What `record` means for the server that runs `running`.
pub(crate) fn found(record: &Record, running: &str) -> Found {
    if record.outcome != Outcome::Failed {
        return Found::Drop;
    }
    // The version asked for runs, yet setup refused: a setup that finds it installed whole succeeds (installed-whole.iss), so a
    // file of it is missing or differs. `recover` takes this away once setup has finished there since. One rare case says so
    // wrongly: a setup that could not read its own file list goes the ordinary way, and can be refused with every file whole.
    // The person may have updated from inside the app and have no installer at hand, so the line names it and where it is.
    if runs_what_was_asked_for(record, running) && refused_while_running(&record.reason) {
        return Found::Say(UpgradeNotice {
            kind: "not_updated".into(),
            to: record.to.clone(),
            from: record.from.clone(),
            line: format!(
                "A file of AgentMux v{0} is missing or differs. Download AgentMux-{0}-x64-setup.exe from agentmux.ai/downloads, close every AgentMux, then run it.",
                record.to
            ),
            retry_after_unix: record.finished_unix.saturating_add(TRY_AGAIN_AFTER_SECS),
        });
    }
    // An upgrade to that version or a newer one has worked since: the record never shows over a newer success.
    if version_core(running) >= version_core(&record.to) && version_core(running).is_some() {
        return Found::Drop;
    }
    let reason = if record.reason.trim().is_empty() { "No reason was recorded.".to_string() } else { sentence(&record.reason) };
    // The one cause the person can act on: another AgentMux is still running from the folder.
    let hint = if refused_while_running(&record.reason) { " Close it, then try again." } else { "" };
    let retry_after_unix = record.finished_unix.saturating_add(TRY_AGAIN_AFTER_SECS);
    match record.starting {
        // They are back on the version they had: it is what runs, so say so. Anything else running (an install of another version
        // since) makes the record about something else.
        Starting::Old if record.from == running => Found::Say(UpgradeNotice {
            kind: "still_on_old".into(),
            to: record.to.clone(),
            from: record.from.clone(),
            line: format!("AgentMux could not update to v{}. You are still on v{}. {reason}{hint}", record.to, record.from),
            retry_after_unix,
        }),
        // What was started again is newer than the version they had: another channel had moved the shared launcher on. The update
        // they asked for still did not happen, so say what runs.
        Starting::Old if version_core(running) > version_core(&record.from) => Found::Say(UpgradeNotice {
            kind: "still_on_old".into(),
            to: record.to.clone(),
            from: record.from.clone(),
            line: format!("AgentMux could not update to v{}. v{running} is running. {reason}{hint}", record.to),
            retry_after_unix,
        }),
        Starting::Old => Found::Drop,
        Starting::Nothing => Found::Say(UpgradeNotice {
            kind: "not_updated".into(),
            to: record.to.clone(),
            from: record.from.clone(),
            line: format!("AgentMux was not updated to v{}. {reason}{hint}", record.to),
            retry_after_unix,
        }),
    }
}

/// What the record of the channel at `instance_dir` says for `running`, and takes a record that is over away. `setup_done` is
/// when setup last finished in the running version's folder (unix seconds), where it left its mark.
pub(crate) fn recover(instance_dir: &Path, running: &str, setup_done: Option<u64>) -> Option<UpgradeNotice> {
    let record = desktop_upgrade::read(instance_dir)?;
    // Setup finished in the folder of the version asked for after this try: what it refused to repair is repaired.
    let repaired = runs_what_was_asked_for(&record, running) && setup_done.is_some_and(|at| at > record.finished_unix);
    match found(&record, running) {
        Found::Say(notice) if !repaired => Some(notice),
        _ => {
            desktop_upgrade::clear(instance_dir);
            None
        }
    }
}

/// When setup last finished in this server's own folder.
fn setup_done_unix() -> Option<u64> {
    let mark = std::env::current_exe().ok()?.parent()?.join(desktop_upgrade::SETUP_DONE);
    let at = std::fs::metadata(mark).ok()?.modified().ok()?;
    at.duration_since(std::time::UNIX_EPOCH).ok().map(|d| d.as_secs())
}

/// The notice now, if there is one.
static NOTICE: Mutex<Option<UpgradeNotice>> = Mutex::new(None);

/// The notice to carry in the status.
pub fn current() -> Option<UpgradeNotice> {
    NOTICE.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

fn set(notice: Option<UpgradeNotice>) -> bool {
    let mut held = NOTICE.lock().unwrap_or_else(|e| e.into_inner());
    let changed = *held != notice;
    *held = notice;
    changed
}

/// The channel's instance folder, which the launcher gave this server.
fn instance_dir() -> Option<PathBuf> {
    agentmux_common::DataPaths::from_env().map(|p| p.instance_dir)
}

/// Read the last upgrade's record when the server starts. A Headless install keeps its own record elsewhere
/// (`update::handover`); every other install may have one from the hand-off script.
pub fn recover_at_start() {
    if matches!(super::check::install_kind(), InstallKind::HeadlessUser { .. } | InstallKind::HeadlessService { .. }) {
        return;
    }
    let Some(dir) = instance_dir() else { return };
    let running = env!("CARGO_PKG_VERSION").to_string();
    // A file read, off the start's path.
    tokio::task::spawn_blocking(move || {
        if let Some(notice) = recover(&dir, &running, setup_done_unix()) {
            tracing::warn!(to = %notice.to, "{}", notice.line);
            if set(Some(notice)) {
                super::check::notice_changed();
            }
        }
    });
}

/// Dismiss the notice: the record goes, so it does not come back at the next start. `false` when there was none.
pub fn dismiss() -> bool {
    let had = set(None);
    if let Some(dir) = instance_dir() {
        desktop_upgrade::clear(&dir);
    }
    if had {
        super::check::notice_changed();
    }
    had
}

#[cfg(test)]
pub(crate) fn set_for_test(notice: Option<UpgradeNotice>) {
    set(notice);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(starting: Starting) -> Record {
        Record { outcome: Outcome::Failed, from: "0.60.88".into(), to: "0.60.89".into(), finished_unix: 1_000, reason: "the installer ended with code 7".into(), starting }
    }

    fn say(found: Found) -> UpgradeNotice {
        match found {
            Found::Say(n) => n,
            Found::Drop => panic!("expected a notice"),
        }
    }

    #[test]
    fn a_record_speaks_only_when_from_is_the_running_version_or_nothing_started() {
        let n = say(found(&record(Starting::Old), "0.60.88"));
        assert_eq!(n.kind, "still_on_old");
        assert_eq!(n.line, "AgentMux could not update to v0.60.89. You are still on v0.60.88. The installer ended with code 7.");
        assert_eq!((n.to.as_str(), n.from.as_str()), ("0.60.89", "0.60.88"));
        assert_eq!(n.retry_after_unix, 1_000 + TRY_AGAIN_AFTER_SECS);
        // Another version runs (an install of one since): the record is about something else.
        assert_eq!(found(&record(Starting::Old), "0.60.87"), Found::Drop);
        // A newer version than they had, still older than the one asked for: said, by its own version.
        let n = say(found(&Record { to: "0.60.91".into(), ..record(Starting::Old) }, "0.60.90"));
        assert_eq!(n.line, "AgentMux could not update to v0.60.91. v0.60.90 is running. The installer ended with code 7.");
        // Nothing started: it is said on the first start after, whichever version that is.
        let n = say(found(&record(Starting::Nothing), "0.60.88"));
        assert_eq!(n.kind, "not_updated");
        assert_eq!(n.line, "AgentMux was not updated to v0.60.89. The installer ended with code 7.");
        assert!(matches!(found(&record(Starting::Nothing), "0.60.80"), Found::Say(_)));
    }

    #[test]
    fn an_upgrade_to_that_version_or_a_newer_one_ends_the_record() {
        for starting in [Starting::Old, Starting::Nothing] {
            assert_eq!(found(&record(starting), "0.60.89"), Found::Drop);
            assert_eq!(found(&record(starting), "0.60.90"), Found::Drop);
            assert_eq!(found(&record(starting), "0.61.0"), Found::Drop);
        }
        // A record that says it worked is not a failure.
        assert_eq!(found(&Record { outcome: Outcome::Ok, ..record(Starting::Old) }, "0.60.88"), Found::Drop);
    }

    // Another channel installed the version and runs it, one of its files is damaged, and setup refuses this channel's update:
    // the shared launcher then starts the version that was asked for, so "it runs" must not read as "the upgrade worked".
    #[test]
    fn a_refused_setup_is_still_said_when_the_running_version_is_the_one_asked_for() {
        for starting in [Starting::Old, Starting::Nothing] {
            let r = Record { reason: "AgentMux is running from the same install (the stable channel)".into(), ..record(starting) };
            let n = say(found(&r, "0.60.89"));
            assert_eq!(n.kind, "not_updated");
            assert_eq!(
                n.line,
                "A file of AgentMux v0.60.89 is missing or differs. Download AgentMux-0.60.89-x64-setup.exe from agentmux.ai/downloads, close every AgentMux, then run it."
            );
            // The file it names is the release's own.
            let asset = InstallKind::WindowsSetup.asset_name_on("0.60.89", "windows", "x86_64").unwrap();
            assert!(n.line.contains(&asset), "{}", n.line);
            // A newer version runs: the record is over.
            assert_eq!(found(&r, "0.60.90"), Found::Drop);
        }
    }

    #[test]
    fn what_to_close_is_named_when_another_agentmux_is_running_from_the_folder() {
        let r = Record { reason: "AgentMux is running from the folder: agentmux-0.60.88.exe (process 4242)".into(), ..record(Starting::Nothing) };
        let n = say(found(&r, "0.60.88"));
        assert!(n.line.contains("AgentMux is running from the folder: agentmux-0.60.88.exe (process 4242). Close it, then try again."), "{}", n.line);
        let none = Record { reason: "  ".into(), ..record(Starting::Old) };
        assert!(say(found(&none, "0.60.88")).line.ends_with("No reason was recorded."));
    }

    #[test]
    fn a_stale_record_is_dropped_a_corrupt_or_missing_one_is_nothing_and_dismiss_clears_it() {
        let dir = tempfile::tempdir().unwrap();
        // Missing.
        assert_eq!(recover(dir.path(), "0.60.88", None), None);
        let write = |r: &Record| {
            std::fs::create_dir_all(desktop_upgrade::record_dir(dir.path())).unwrap();
            std::fs::write(desktop_upgrade::record_dir(dir.path()).join("result.json"), serde_json::to_string(r).unwrap()).unwrap();
        };
        write(&record(Starting::Old));
        let notice = recover(dir.path(), "0.60.88", None).expect("said");
        assert_eq!(notice.kind, "still_on_old");
        assert!(desktop_upgrade::read(dir.path()).is_some(), "a record that speaks stays until it is dismissed");
        // The upgrade worked later: the record goes.
        assert_eq!(recover(dir.path(), "0.60.89", None), None);
        assert_eq!(desktop_upgrade::read(dir.path()), None);
        // Corrupt.
        std::fs::create_dir_all(desktop_upgrade::record_dir(dir.path())).unwrap();
        std::fs::write(desktop_upgrade::record_dir(dir.path()).join("result.json"), "{ nope").unwrap();
        assert_eq!(recover(dir.path(), "0.60.88", None), None);
        // A refused update of the version that runs stays through a start, and through a setup that finished before the try
        // (the other channel's install); a setup that finished after it is the repair.
        let refused = Record { reason: "AgentMux is running from the same install (the stable channel)".into(), ..record(Starting::Old) };
        write(&refused);
        assert!(recover(dir.path(), "0.60.89", None).is_some());
        assert!(recover(dir.path(), "0.60.89", Some(999)).is_some());
        assert!(desktop_upgrade::read(dir.path()).is_some());
        assert_eq!(recover(dir.path(), "0.60.89", Some(1_001)), None);
        assert_eq!(desktop_upgrade::read(dir.path()), None);
        // Refused because the launcher was held, and another channel installed the version later: its mark is newer than the
        // try, so this channel, starting on it, is not told that a file differs.
        write(&Record { reason: "AgentMux is running from the same install (another window or channel)".into(), ..record(Starting::Old) });
        assert!(recover(dir.path(), "0.60.88", None).is_some(), "still on the old version, the refusal is said");
        assert_eq!(recover(dir.path(), "0.60.89", Some(2_000)), None);
        assert_eq!(desktop_upgrade::read(dir.path()), None);
        // Still on the old version, a finished setup of that old version says nothing about the one asked for.
        write(&refused);
        assert!(recover(dir.path(), "0.60.88", Some(1_001)).is_some());
    }

    #[test]
    fn the_notice_is_kept_and_taken_away() {
        set_for_test(None);
        assert_eq!(current(), None);
        let n = say(found(&record(Starting::Old), "0.60.88"));
        assert!(set(Some(n.clone())));
        assert!(!set(Some(n.clone())), "the same notice is no change");
        assert_eq!(current(), Some(n));
        assert!(set(None));
        assert_eq!(current(), None);
    }

    // Spec section 8.2: a Headless install and a desktop install on one machine never share a record. Headless's `upgrade/` is
    // inside its own install folder; the desktop's is inside the channel's instance folder; neither is below the other, for the
    // stable channel and for another one, on both layouts Headless uses.
    #[test]
    fn the_desktop_and_headless_records_are_in_different_folders_and_each_side_reads_only_its_own() {
        use agentmux_common::headless_upgrade as headless;
        let home = tempfile::tempdir().unwrap();
        let make_headless = |base: &Path, program: &str| {
            let version = base.join("0.60.89");
            std::fs::create_dir_all(version.join("bin")).unwrap();
            std::fs::create_dir_all(version.join("web")).unwrap();
            std::fs::write(version.join("bin").join(program), b"").unwrap();
            std::fs::write(version.join("web").join("index.html"), b"").unwrap();
            std::fs::create_dir_all(base.join("current")).unwrap();
            version.join("bin").join(program)
        };
        let windows_exe = make_headless(&home.path().join("Local").join("AgentMux").join("Headless"), "agentmux.exe");
        let unix_exe = make_headless(&home.path().join(".agentmux").join("headless"), "agentmux");
        let layouts = [
            super::super::install::headless_base_of(&windows_exe, "windows").expect("the Windows layout"),
            super::super::install::headless_base_of(&unix_exe, "linux").expect("the Unix layout"),
        ];
        // The shape `DataPaths` gives the desktop channel's `instance_dir`: `<root>/channels/<channel>` (stable keeps its user state
        // in the shared folder, as Headless does, and still has its own instance folder).
        for channel in ["stable", "local-feature"] {
            let instance = home.path().join(".agentmux").join("channels").join(channel);
            let desktop_dir = desktop_upgrade::record_dir(&instance);
            for base in &layouts {
                let headless_dir = base.join(headless::UPGRADE_DIR);
                assert_ne!(desktop_dir, headless_dir);
                assert!(!desktop_dir.starts_with(base) && !headless_dir.starts_with(&instance), "{desktop_dir:?} {headless_dir:?}");
                // Each writes its own; each reads only its own.
                std::fs::create_dir_all(&desktop_dir).unwrap();
                std::fs::write(
                    desktop_dir.join("result.json"),
                    serde_json::to_string(&Record { to: "0.60.91".into(), ..record(Starting::Old) }).unwrap(),
                )
                .unwrap();
                assert_eq!(headless::read_report(base), None, "Headless does not see the desktop's record");
                headless::write_report(
                    base,
                    &headless::Report { outcome: Outcome::RolledBack, from: "0.60.88".into(), to: "0.60.92".into(), reason: Some("x".into()), finished_unix: 1 },
                )
                .unwrap();
                assert_eq!(desktop_upgrade::read(&instance).map(|r| r.to), Some("0.60.91".to_string()));
                assert_eq!(headless::read_report(base).map(|r| r.to), Some("0.60.92".to_string()));
                desktop_upgrade::clear(&instance);
                assert_eq!(desktop_upgrade::read(&instance), None);
                assert!(headless::read_report(base).is_some(), "clearing the desktop's record leaves Headless's");
                let _ = std::fs::remove_file(base.join(headless::UPGRADE_DIR).join(headless::RESULT_FILE));
            }
        }
    }
}
