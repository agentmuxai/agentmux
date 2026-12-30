// Copyright 2025-2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Platform host-supervision loops. The Windows and Unix supervisors are
//! fully `#[cfg]`-gated in separate files; only the flow spine
//! (`launcher_main`) lives at the crate root.

/// Phase 1 host supervision (spec
/// `docs/specs/SPEC_SERVICE_SUPERVISION_AND_RECOVERY_2026_05_20.md`): on an
/// abnormal host exit the launcher relaunches the host, but at most
/// `HOST_RESTART_BUDGET` times within `HOST_RESTART_WINDOW` — a crash budget
/// so a deterministic crash cannot spin forever (spec §10-A). Shared by
/// the Windows (`run_windows`) and Unix (`run_unix`) supervisors.
pub(crate) const HOST_RESTART_BUDGET: usize = 3;
pub(crate) const HOST_RESTART_WINDOW: std::time::Duration = std::time::Duration::from_secs(60);

/// A host that exits with code 0 though nobody asked it to quit is not crashing: it is ending, and what ends it
/// is mostly the person closing the app. It is relaunched at most `CLEAN_EXIT_RELAUNCH_BUDGET` times within
/// `CLEAN_EXIT_RELAUNCH_WINDOW`, a longer memory than the crash budget (which forgets after a minute and so lets a
/// person who keeps closing the app be undone for as long as they keep at it); past it the exit is taken as the close.
pub(crate) const CLEAN_EXIT_RELAUNCH_BUDGET: usize = 2;
pub(crate) const CLEAN_EXIT_RELAUNCH_WINDOW: std::time::Duration = std::time::Duration::from_secs(600);

/// The relaunches after a clean exit this launcher has made, for [`another_clean_exit_relaunch`].
static CLEAN_EXIT_RELAUNCHES: std::sync::Mutex<Vec<std::time::Instant>> = std::sync::Mutex::new(Vec::new());

/// Whether a host that exited with code 0 unasked may be relaunched once more, now. When it may not, the exit is
/// the person closing the app, and the log says so.
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) fn another_clean_exit_relaunch() -> bool {
    let allowed = match CLEAN_EXIT_RELAUNCHES.lock() {
        Ok(mut history) => clean_exit_relaunch_allowed(&mut history, std::time::Instant::now()),
        Err(_) => true,
    };
    if !allowed {
        crate::log("CEF host exited with code 0 again though nobody asked it to quit — taking it as the person closing the app; not relaunching");
    }
    allowed
}

/// Whether one more relaunch after a clean exit is allowed at `now`; records it when it is.
pub(crate) fn clean_exit_relaunch_allowed(history: &mut Vec<std::time::Instant>, now: std::time::Instant) -> bool {
    history.retain(|t| now.saturating_duration_since(*t) < CLEAN_EXIT_RELAUNCH_WINDOW);
    if history.len() >= CLEAN_EXIT_RELAUNCH_BUDGET {
        return false;
    }
    history.push(now);
    true
}

/// Whether a host exit ends the launcher instead of relaunching the host.
///
/// A confirmed upgrade (`upgrade_pending`) ends the launcher on a clean exit even when `finished`
/// has not settled yet: the old host must not be respawned in place of the upgrade. A non-zero
/// exit still takes the crash path, and without an upgrade a clean exit keeps the finish and
/// relaunch-budget rules.
pub(crate) async fn clean_exit_ends_launcher<F, Fut>(
    code: i32,
    upgrade_pending: bool,
    finished: F,
    another_clean_exit_relaunch: impl FnOnce() -> bool,
) -> bool
where
    F: FnOnce() -> Fut,
    Fut: std::future::Future<Output = bool>,
{
    if code != 0 {
        return false;
    }
    if upgrade_pending {
        return true;
    }
    if finished().await {
        return true;
    }
    !another_clean_exit_relaunch()
}

/// SPEC_SRV_SUPERVISION_RECYCLE_2026_07_11 (#942 Phase 2) — srv gets its
/// own crash budget: an unexpected srv exit respawns srv and recycles the
/// host through the existing supervised-restart path (crash-reproject
/// restores the session), at most this many times per window. A wider
/// window than the host's: each srv recycle also costs a host restart, so
/// a crash-looping srv burns both budgets and gives up loudly either way.
pub(crate) const SRV_RESTART_BUDGET: usize = 3;
pub(crate) const SRV_RESTART_WINDOW: std::time::Duration = std::time::Duration::from_secs(120);

/// Whether this abnormal host exit repeats the previous one closely enough to
/// be the same fault twice in a row — what the retry ladder answers with
/// `--disable-gpu` (issue #3666).
///
/// A manual kill of a hung host also exits with code 1 (`TerminateProcess`,
/// `taskkill /F`), so the code alone pairs two unrelated kills and the degraded
/// relaunch sticks for the rest of the launcher's life. Two things pair an exit
/// instead:
///   - a Windows fault code (an NTSTATUS exception, negative as `i32`): a real
///     crash that repeats is deterministic however long the host ran between;
///   - the same code as an exit within [`HOST_RESTART_WINDOW`] of the previous
///     one: a crash soon after a relaunch, which is the case software rendering
///     actually helps. A host that ran for minutes and was then killed is
///     neither, so it degrades nothing.
pub(crate) fn repeats_crash(last: Option<(i32, std::time::Instant)>, code: i32, now: std::time::Instant) -> bool {
    match last {
        Some((last_code, at)) => last_code == code && (is_fault_code(code) || now.saturating_duration_since(at) < HOST_RESTART_WINDOW),
        None => false,
    }
}

/// Whether a host exit is the one that says "the browser sandbox is blocked by system policy and nobody can answer
/// the dialog" (`agentmux_common::process::HOST_EXIT_SANDBOX_UNAVAILABLE`, set by `agentmux-cef` for a start made
/// from an agent's environment). The same stop would come again at every relaunch, so the supervisor ends with
/// that code at once instead of spending its crash budget on it.
#[cfg_attr(not(unix), allow(dead_code))]
pub(crate) fn is_sandbox_unavailable_exit(code: i32) -> bool {
    code == agentmux_common::process::HOST_EXIT_SANDBOX_UNAVAILABLE
}

/// The log line for a host exit that ends the launcher without a relaunch: a clean exit, or the stop for a blocked
/// sandbox (#610), which says why where the person or agent reading this log looks.
#[cfg_attr(not(unix), allow(dead_code))]
pub(crate) fn final_host_exit_line(code: i32) -> String {
    if is_sandbox_unavailable_exit(code) {
        format!(
            "CEF host stopped at start-up (code {code}): the browser sandbox is blocked by system policy and this start came \
             from an agent's environment, so nobody can answer the dialog. Not relaunching. The host's stderr says why; \
             AGENTMUX_UNSAFE_NOSANDBOX=1 is the explicit opt-out (docs/linux.md)."
        )
    } else {
        format!("CEF host exited cleanly (code {code}) — shutting down")
    }
}

/// `STATUS_CONTROL_C_EXIT`: the console interrupted the process (Ctrl+C or a
/// close) — a shutdown, not a fault, whatever its NTSTATUS-looking value.
const STATUS_CONTROL_C_EXIT: i32 = 0xC000_013A_u32 as i32;

/// Whether an exit code is cast as a Windows fault: an NTSTATUS exception
/// (negative as `i32`), except the console's own control-C exit.
fn is_fault_code(code: i32) -> bool {
    code < 0 && code != STATUS_CONTROL_C_EXIT
}

/// Resolve + create the launcher's data dirs (shared by both supervisors).
#[cfg(any(target_os = "windows", unix))]
pub(super) fn prepare_launcher_paths(
    launcher_exe_dir: &std::path::Path,
    version: &str,
) -> crate::data_dir::DataPaths {
    use crate::logging::log;
    let paths = match crate::data_dir::resolve_paths(launcher_exe_dir, version) {
        Ok(p) => p,
        Err(e) => {
            crate::install_gate::end_the_start(1, &format!("Failed to resolve AgentMux data directories: {e}"));
        }
    };
    // What the user is told after a recovery (SPEC_RECOVERY_NOTICES_AND_TOASTS §4.4).
    crate::incidents::init(&paths.data_dir);
    log(&format!(
        "paths resolved: data={} config={} user_home={} portable={}",
        paths.data_dir.display(),
        paths.config_dir.display(),
        paths.user_home_dir.display(),
        paths.portable_root.is_some(),
    ));
    if let Err(e) = crate::data_dir::ensure_dirs(&paths) {
        crate::install_gate::end_the_start(1, &format!("AgentMux could not create its data folders: {e}"));
    }
    #[cfg(target_os = "linux")]
    crate::incidents::take_left(&paths.common.instance_dir, &paths.data_dir);
    paths
}

/// Read-only detection of older AgentMux instances still running, off the
/// async workers (blocking pool) once this launcher holds the single instance.
#[cfg(any(target_os = "windows", unix))]
pub(super) fn log_older_instances(paths: &crate::data_dir::DataPaths, version: &str) {
    let channels_root = paths.common.home_dir.join("channels");
    let own_channel = paths.common.channel.clone();
    let own_version = version.to_string();
    tokio::task::spawn_blocking(move || {
        crate::other_instances::log_older_running_instances(&channels_root, &own_channel, &own_version);
    });
}

/// Create the in-memory saga log and best-effort clean the legacy durable files.
#[cfg(any(target_os = "windows", unix))]
pub(super) fn new_saga_log_with_cleanup(
    paths: &crate::data_dir::DataPaths,
) -> std::sync::Arc<crate::saga::LauncherSagaLog> {
    use crate::logging::log;
    let saga_log = std::sync::Arc::new(crate::saga::LauncherSagaLog::new());
    for legacy in [
        paths.data_dir.join("db").join("launcher-sagas.db"),
        paths.data_dir.join("launcher-sagas.db"),
    ] {
        for suffix in ["", "-wal", "-shm"] {
            let p = std::path::PathBuf::from(format!("{}{}", legacy.display(), suffix));
            if p.exists() && std::fs::remove_file(&p).is_ok() {
                log(&format!(
                    "[saga] removed legacy durable saga log file {:?} (Step 6: registry is in-memory)",
                    p
                ));
            }
        }
    }
    saga_log
}

/// Construct and spawn the platform-neutral saga coordinator.
#[cfg(any(target_os = "windows", unix))]
pub(super) fn start_saga_coordinator(
    events_tx: &tokio::sync::broadcast::Sender<agentmux_common::ipc::Event>,
    state: &std::sync::Arc<tokio::sync::Mutex<crate::state::State>>,
    saga_log: &std::sync::Arc<crate::saga::LauncherSagaLog>,
    host_pipe: &std::sync::Arc<crate::host_pipe::HostPipe>,
) -> std::sync::Arc<crate::saga::SagaCoordinator> {
    use crate::logging::log;
    let saga_coord_inner = crate::saga::SagaCoordinator::new(events_tx.clone(), std::sync::Arc::clone(state))
        .with_log(std::sync::Arc::clone(saga_log))
        .unwrap_or_else(|e| {
            log(&format!("[main] FATAL: failed to seed saga_id allocator: {}", e));
            std::process::exit(1);
        })
        .with_host_pipe(std::sync::Arc::clone(host_pipe));
    let saga_coord = std::sync::Arc::new(saga_coord_inner);
    let saga_rx = events_tx.subscribe();
    tokio::spawn(crate::saga::run_coordinator(std::sync::Arc::clone(&saga_coord), saga_rx));
    saga_coord
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    #[test]
    fn the_final_exit_line_says_which_stop_it_is() {
        assert_eq!(final_host_exit_line(0), "CEF host exited cleanly (code 0) — shutting down");
        let l = final_host_exit_line(agentmux_common::process::HOST_EXIT_SANDBOX_UNAVAILABLE);
        assert!(l.contains("code 78") && l.contains("Not relaunching") && l.contains("AGENTMUX_UNSAFE_NOSANDBOX=1"), "{l}");
    }

    #[test]
    fn only_the_sandbox_unavailable_code_ends_the_launcher_without_a_relaunch() {
        assert!(is_sandbox_unavailable_exit(agentmux_common::process::HOST_EXIT_SANDBOX_UNAVAILABLE));
        for ordinary in [0, 1, 2, -1, 101] {
            assert!(!is_sandbox_unavailable_exit(ordinary), "{ordinary} keeps the crash-budget relaunch");
        }
    }

    #[tokio::test]
    async fn a_confirmed_upgrade_clean_exit_ends_the_launcher_without_relaunching_the_old_host() {
        let consumed = std::cell::Cell::new(false);
        let ends = clean_exit_ends_launcher(
            0,
            true,
            || async { false },
            || {
                consumed.set(true);
                true
            },
        )
        .await;
        assert!(ends, "an upgrade quit is never turned into a relaunch of the old host");
        assert!(!consumed.get(), "the clean-exit relaunch budget is not consumed during an upgrade");
    }

    #[tokio::test]
    async fn a_clean_exit_without_an_upgrade_keeps_the_finish_and_relaunch_rules() {
        assert!(clean_exit_ends_launcher(0, false, || async { true }, || false).await);
        assert!(!clean_exit_ends_launcher(0, false, || async { false }, || true).await, "a vanish may be relaunched");
        assert!(clean_exit_ends_launcher(0, false, || async { false }, || false).await, "past the budget it ends the launcher");
        assert!(
            !clean_exit_ends_launcher(
                1,
                true,
                || async { panic!("finished is not asked for a non-zero exit") },
                || -> bool { panic!("relaunch budget is not asked for a non-zero exit") }
            )
            .await,
            "a non-zero exit still takes the crash path"
        );
    }

    #[test]
    fn a_manual_kill_after_a_long_run_is_not_a_repeat_crash() {
        let t0 = Instant::now();
        assert!(!repeats_crash(Some((1, t0)), 1, t0 + Duration::from_secs(8 * 60)));
    }

    #[test]
    fn a_host_that_keeps_exiting_cleanly_is_relaunched_twice_and_then_left_closed() {
        let t0 = Instant::now();
        let mut history = Vec::new();
        assert!(clean_exit_relaunch_allowed(&mut history, t0));
        assert!(clean_exit_relaunch_allowed(&mut history, t0 + Duration::from_secs(30)));
        // The crash budget has forgotten the first by now (a minute); this one has not.
        let past_a_crash_window = t0 + HOST_RESTART_WINDOW + Duration::from_secs(6);
        assert!(!clean_exit_relaunch_allowed(&mut history, past_a_crash_window), "a third close in minutes is the person closing the app");
        assert_eq!(history.len(), CLEAN_EXIT_RELAUNCH_BUDGET, "a refused one is not recorded");
    }

    #[test]
    fn clean_exit_relaunches_are_forgotten_after_their_window() {
        let t0 = Instant::now();
        let mut history = vec![t0, t0 + Duration::from_secs(1)];
        assert!(!clean_exit_relaunch_allowed(&mut history, t0 + Duration::from_secs(2)));
        assert!(clean_exit_relaunch_allowed(&mut history, t0 + CLEAN_EXIT_RELAUNCH_WINDOW + Duration::from_secs(2)));
        assert_eq!(history.len(), 1, "only the new one is kept");
    }

    #[test]
    fn two_startup_crashes_with_the_same_code_are_a_repeat_crash() {
        let t0 = Instant::now();
        assert!(repeats_crash(Some((1, t0)), 1, t0 + Duration::from_secs(5)));
        assert!(!repeats_crash(Some((1, t0)), 2, t0 + Duration::from_secs(5)), "a different code is a different fault");
        assert!(!repeats_crash(None, 1, t0), "the first crash has nothing to repeat");
    }

    #[test]
    fn the_window_is_the_host_restart_window_and_it_is_exclusive() {
        let t0 = Instant::now();
        assert!(repeats_crash(Some((1, t0)), 1, t0 + HOST_RESTART_WINDOW - Duration::from_millis(1)));
        assert!(!repeats_crash(Some((1, t0)), 1, t0 + HOST_RESTART_WINDOW), "exactly a window later is not a repeat");
    }

    #[test]
    fn a_repeated_windows_fault_code_is_deterministic_however_long_between() {
        // An NTSTATUS exception (0xC0000005 as i32) is a real crash, not a
        // TerminateProcess(1) kill: it still steps the ladder down after a
        // long run, as before.
        let access_violation = 0xC0000005u32 as i32;
        let t0 = Instant::now();
        assert!(access_violation < 0, "precondition: the exception code is negative as i32");
        assert!(repeats_crash(Some((access_violation, t0)), access_violation, t0 + Duration::from_secs(8 * 60)));
        // A console interrupt is a shutdown, not a fault, even though its
        // NTSTATUS value looks like one.
        assert!(!repeats_crash(Some((STATUS_CONTROL_C_EXIT, t0)), STATUS_CONTROL_C_EXIT, t0 + Duration::from_secs(8 * 60)));
    }
}

#[cfg(target_os = "windows")]
mod windows;
#[cfg(target_os = "windows")]
pub(crate) use windows::run_windows;

#[cfg(not(target_os = "windows"))]
mod srv_exit;
#[cfg(not(target_os = "windows"))]
mod unix;
#[cfg(not(target_os = "windows"))]
pub(crate) use unix::run_unix;
