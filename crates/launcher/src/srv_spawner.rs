// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Spawn the agentmux-srv backend sidecar from the LAUNCHER (Phase B.1).
//
// Today's flow (pre-Phase-B): launcher spawns host; host spawns srv;
// host owns a Job Object J1 wrapping srv; renderers inherit launcher's
// J0 via host. Result: when host crashes, J1 closes and srv dies.
//
// Phase B.1 flow: launcher spawns BOTH srv and host as siblings,
// assigns BOTH to launcher's J0 directly. Host's J1 on srv is
// deleted (it would actively defeat "srv survives host crash" if
// kept). Renderers continue to inherit J0 via host as before.
//
// The launcher passes srv's endpoints to the host via env vars
// (AGENTMUX_BACKEND_WS, _WEB, _PID). Host detects them and skips
// its own spawn_backend path (which is preserved for `task dev`
// fallback where launcher isn't in the loop).
//
// Adapted from `crates/cef/src/sidecar.rs::spawn_backend` —
// kept structurally similar so divergence is auditable. Key
// differences:
//   * Tokio process API (not std::process)
//   * CREATE_SUSPENDED + assign-to-job + ResumeThread (PR #570 race
//     pattern, applied to srv too)
//   * No separate Job Object on srv; launcher's J0 covers it
//   * Auth key generated here, not consumed from a shared AppState
//   * stderr ESTART parsing returns the result via tokio mpsc

use std::path::{Path, PathBuf};
use std::process::Stdio;

use agentmux_common::srv_estart_wait::{wait_for_estart, EstartChannels, EstartWait};
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::{Child, Command};
use tokio::sync::mpsc;

use crate::data_dir::DataPaths;

/// The credential of the launcher's own notification client: made here and given to srv only, with the same lifetime as `auth_key`.
fn new_client_key() -> String {
    format!("{}{}", uuid::Uuid::new_v4(), uuid::Uuid::new_v4())
}

/// What the launcher learns about srv after it signals ready.
/// Held by the launcher and used to populate env vars the host reads.
#[derive(Debug, Clone)]
pub struct SrvSpawnResult {
    pub pid: u32,
    pub ws_endpoint: String,
    pub web_endpoint: String,
    pub instance_id: String,
    pub auth_key: String,
    /// Shared secret proving to srv that a `host_ipc.Register` call really
    /// comes from the paired host, not an agent process (agents share
    /// `auth_key` too — see `crates/srv/src/server/service/host_ipc.rs`).
    /// Minted once per `spawn_srv` call (same lifetime as `auth_key`) and
    /// given to both host and srv's spawn env — see `host_spawn.rs`'s
    /// `AGENTMUX_HOST_REG_SECRET` env line and this file's own
    /// `AGENTMUX_HOST_REG_SECRET` env line below. Survives every host-only
    /// crash-restart automatically, exactly like `auth_key` does (this
    /// struct is held in the launcher's own stack frame across restarts —
    /// see `SrvSpawnResult`'s own doc comment above).
    pub host_reg_secret: String,
    /// The credential of the launcher's own notification client, made here with the other start-up secrets and given to srv alone
    /// (not to the host): srv admits it on its websocket route. Same lifetime as `auth_key`.
    pub client_key: String,
    /// Number of data migrations still pending after the in-process startup run.
    /// Counted by srv at ESTART time (`count_pending_migrations`). Since
    /// SPEC_MIGRATION_SYSTEM_HARDENING Phase 1 a migration *failure* never
    /// reaches ESTART at all (srv exits 1 with `MigrationFailed`), so a
    /// non-zero value here means the count and the run disagree — e.g. the
    /// fresh-install ordering case runner.rs documents — and the status-bar
    /// shows its retry message for that.
    pub pending_migrations: usize,
    /// RFC3339 timestamp captured when ESTART arrived. Carried on the
    /// result for `--diag` / debug observability; not currently
    /// propagated into env. F.7 cleanup audit: keep with allow + this
    /// note rather than delete — a future `--diag srv` printer is the
    /// natural reader.
    #[allow(dead_code)]
    pub started_at: String,
}

/// Errors during srv spawn — granular enough that the launcher can
/// log the right diagnostic.
#[derive(Debug)]
pub enum SrvSpawnError {
    BinaryNotFound(String),
    SpawnFailed(String),
    #[cfg(target_os = "windows")]
    JobAssignFailed(String),
    #[cfg(target_os = "windows")]
    ResumeFailed(String),
    EstartTimeout,
    EstartChannelClosed,
    /// srv reported `AGENTMUXSRV-MIGRATION-FAILED` and exited 1 before ESTART
    /// (SPEC_MIGRATION_SYSTEM_HARDENING_2026_08_03 Phase 1). Carries the
    /// reason srv gave. Distinct from `EstartTimeout` so the supervisor can
    /// show the user a real message instead of "timeout (30s)" — and so it
    /// can do it immediately rather than 30s later.
    MigrationFailed(String),
    /// srv found data that needs `agentmux-srv migrate --prepare` and exited
    /// before writing anything (`AGENTMUXSRV-NEEDS-PREPARE`). [`spawn_srv`]
    /// handles it itself; it reaches a caller only if srv still asks after a
    /// prepare, which `spawn_srv` turns into `MigrationFailed`.
    NeedsPrepare(String),
    /// Another srv already holds this data folder's `srv.lock`, and this one exited before starting
    /// (`DATA_DIR_HELD_EXIT`): a desktop app opened while a headless server runs on the same channel, or
    /// two servers started at once. The supervisor says so plainly instead of letting the splash fail.
    DataDirHeld,
    /// Another version of AgentMux holds the shared folder and this version's data needs preparing first
    /// (`SHARED_FOLDER_HELD_EXIT`, from srv or from `migrate --prepare`): it does not clear until that AgentMux is
    /// closed. Carries who holds it, empty when srv did not say.
    SharedFolderHeld(String),
    /// An AgentMux Headless server of this person is running on this computer, and this desktop's srv exited before starting
    /// (`HEADLESS_RUNNING_EXIT`, from srv or from `migrate --prepare`): one AgentMux per machine. Carries who it is and the address
    /// it answers on, each empty when srv did not say.
    HeadlessRunning { owner: String, url: String },
}

impl std::fmt::Display for SrvSpawnError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::BinaryNotFound(s) => write!(f, "srv binary not found: {}", s),
            Self::SpawnFailed(s) => write!(f, "spawn failed: {}", s),
            #[cfg(target_os = "windows")]
            Self::JobAssignFailed(s) => write!(f, "AssignProcessToJobObject failed: {}", s),
            #[cfg(target_os = "windows")]
            Self::ResumeFailed(s) => write!(f, "ResumeThread failed: {}", s),
            Self::EstartTimeout => write!(f, "timeout waiting for AGENTMUXSRV-ESTART (30s)"),
            Self::EstartChannelClosed => {
                write!(f, "ESTART channel closed before srv signalled ready")
            }
            Self::MigrationFailed(s) => write!(f, "database migration failed: {}", s),
            Self::NeedsPrepare(s) => write!(f, "srv's data needs preparing: {}", s),
            Self::DataDirHeld => write!(f, "another AgentMux server is already using this data folder"),
            Self::SharedFolderHeld(_) => write!(f, "another version of AgentMux is using the shared folder"),
            Self::HeadlessRunning { .. } => write!(f, "AgentMux Headless is already running on this computer"),
        }
    }
}

/// Title for the fatal dialog both supervisors show on `DataDirHeld`.
pub const DATA_DIR_HELD_DIALOG_TITLE: &str = "AgentMux is already running";

/// Body for that dialog: another server (a headless one, or another launch) holds this channel's data
/// folder, and this one cannot start beside it. Kept here so Windows and Unix say the same words.
pub fn data_dir_held_dialog_body(data_dir: &std::path::Path) -> String {
    format!(
        "AgentMux is already running for this channel on this computer, so this copy stopped.\n\n\
         Its data folder is:\n{}\n\n\
         If AgentMux has a window open, use that one. If it is running without a window, open it in your \
         browser with `agentmux open`, or stop it with `agentmux stop` and then open AgentMux again. Only \
         one AgentMux can use a data folder at a time.",
        data_dir.display()
    )
}

/// Title for the fatal dialog both supervisors show on `HeadlessRunning`.
pub const HEADLESS_RUNNING_DIALOG_TITLE: &str = "AgentMux Headless is already running";

/// Body for that dialog: one AgentMux per computer, so the desktop app did not start its own. Where to use the one that runs, and
/// how to switch. Kept here so Windows and Unix say the same words.
pub fn headless_running_dialog_body(url: &str) -> String {
    let open = if url.is_empty() { "Open it in your browser with `agentmux open`.".to_string() } else { format!("Open it in your browser at {url} (`agentmux open` gives the sign-in link).") };
    format!(
        "AgentMux Headless is already running on this computer, so the desktop app did not start a second AgentMux.\n\n\
         {open}\n\n\
         To use the desktop app instead, stop AgentMux Headless first (`agentmux stop`, or stop its service), then open AgentMux again."
    )
}

/// Title for the fatal dialog both supervisors show on `SharedFolderHeld`.
pub const SHARED_FOLDER_HELD_DIALOG_TITLE: &str = "AgentMux cannot start yet";

/// Body for that dialog: another version uses the shared agents, accounts and history, and this one has to
/// update them before it starts. Says who and what to do, never the splash's bare "interrupted".
pub fn shared_folder_held_dialog_body(owner: &str) -> String {
    let (who, other) = if owner.is_empty() {
        ("Another version of AgentMux".to_string(), "the other AgentMux".to_string())
    } else {
        (owner.to_string(), owner.to_string())
    };
    format!(
        "{who} is running and using your shared agents, accounts and history. This version has to update them \
         before it starts, and cannot while that one is open.\n\n\
         Close {other}, then open AgentMux again."
    )
}

/// Title for the fatal dialog both supervisors show on `MigrationFailed`.
pub const MIGRATION_FAILED_DIALOG_TITLE: &str = "AgentMux — database migration failed";

/// Body for that dialog. Kept here (not in each supervisor) so Windows and
/// Unix show the same words.
///
/// Every sentence is something the launcher actually knows:
/// - Restart-to-retry: srv re-runs every unapplied migration on the next
///   launch (`run_pending_migrations` filters on `migration_is_applied`).
/// - The backup ordering: `runner.rs::run_pending_migrations` calls
///   `backup_stores` (→ `~/.agentmux/shared/backups/pre-migration-<ver>-<ts>/`)
///   BEFORE applying anything, and returns `Err("... backup failed: ...")`
///   without running a migration if that copy fails. So the reason text
///   itself tells the user which case they are in; we state the ordering
///   and let it do so, rather than asserting a backup exists.
///
/// We deliberately do NOT claim "your data has not been changed" or "a
/// snapshot was taken": the backup step is one of the things that can be
/// the failure, and bootstrap/stores.rs's separate
/// `maybe_snapshot_pre_migration` is best-effort (non-fatal on error,
/// `Ok(None)` when it decides none is needed). An earlier revision of this
/// text made that claim unconditionally (#3043).
pub fn migration_failed_dialog_body(reason: &str) -> String {
    format!(
        "AgentMux could not update its data store and will not start.\n\n\
         {}\n\n\
         Nothing is lost. Restart AgentMux to retry, or get the newest AgentMux \
         from agentmux.ai and start that.\n\n\
         Migrations only run after a copy of the \
         store is written to ~/.agentmux/shared/backups/pre-migration-*/ — \
         if the error above is about writing that copy, nothing was changed. \
         Run `muxlog srv` for the full log.",
        reason
    )
}

/// One of srv's progress lines (a data-preparation step or a migration, in
/// the `agentmux_common::srv_stderr` protocol) as a splash sub-row of `stage`.
/// `false` if `line` is not one. Shared by srv's own startup ("backend") and
/// `migrate --prepare` ("prepare").
fn forward_progress_line(line: &str, stage: &'static str, sink: &crate::startup_events::StartupEventSink) -> bool {
    use agentmux_common::srv_stderr as p;
    let ok = crate::startup_events::StartupStatus::Ok;
    if let Some(b) = p::parse_step_begin_line(line) {
        sink.sub_begin(stage, b.id, b.label);
    } else if let Some(e) = p::parse_step_end_line(line) {
        if e.ok {
            sink.sub_end(stage, e.id, e.duration_ms, ok, None);
        } else {
            let failed = crate::startup_events::StartupStatus::Error;
            sink.sub_end(stage, e.id, e.duration_ms, failed, Some("failed".to_string()));
        }
    } else if let Some(b) = p::parse_migration_begin_line(line) {
        sink.sub_begin(stage, b.id, b.description);
    } else if let Some(e) = p::parse_migration_end_line(line) {
        sink.sub_end(stage, e.id, e.duration_ms, ok, None);
    } else {
        return false;
    }
    true
}

/// Spawn `cmd` (an srv process: the daemon, or `migrate --prepare`) so it
/// lives and dies with the launcher, before any of its code runs. Returns the
/// child and its pid.
///
/// - Windows: started suspended, assigned to the launcher's Job Object J0,
///   then resumed (PR #570's race pattern): srv opens files and sockets only
///   once it is in the job, so nothing it holds survives the launcher. With
///   no J0 (the degraded mode `main.rs` logs) it is only resumed. A failure
///   kills the suspended child, which `kill_on_drop(false)` would otherwise
///   leave as a zombie holding the data dir's lockfile (#571).
/// - Linux: `PR_SET_PDEATHSIG` → SIGKILL, so it is reaped even if the
///   launcher dies abnormally (A0); async-signal-safe only, as for the host.
/// - Unix: its own process group, for the teardown backstop's
///   `kill_process_group_forcefully` (SPEC_LAUNCHER_TEARDOWN_BACKSTOP_2026_07_11).
fn spawn_in_launcher_tree(
    cmd: &mut Command,
    #[cfg(target_os = "windows")] job_handle: windows_sys::Win32::Foundation::HANDLE,
) -> Result<(Child, u32), SrvSpawnError> {
    spawn_tree(
        cmd,
        #[cfg(target_os = "windows")]
        job_handle,
        #[cfg(target_os = "windows")]
        false,
    )
}

/// [`spawn_in_launcher_tree`] for the daemon: on Windows the Vault key service is told its pid before it runs.
fn spawn_daemon_in_launcher_tree(
    cmd: &mut Command,
    data_dir: &Path,
    #[cfg(target_os = "windows")] job_handle: windows_sys::Win32::Foundation::HANDLE,
) -> Result<(Child, u32), SrvSpawnError> {
    #[cfg(target_os = "windows")]
    {
        crate::quit_keep::name_job(cmd);
        crate::quit_keep::name_list(cmd);
    }
    let spawned = spawn_tree(
        cmd,
        #[cfg(target_os = "windows")]
        job_handle,
        #[cfg(target_os = "windows")]
        true,
    )?;
    // Recorded for a fault (`fault_stop`); on Windows the job holds it.
    #[cfg(unix)]
    crate::fault_stop::STARTED.server(spawned.1, data_dir);
    #[cfg(not(unix))]
    let _ = data_dir;
    Ok(spawned)
}

fn spawn_tree(
    cmd: &mut Command,
    #[cfg(target_os = "windows")] job_handle: windows_sys::Win32::Foundation::HANDLE,
    #[cfg(target_os = "windows")] tell_key_service: bool,
) -> Result<(Child, u32), SrvSpawnError> {
    #[cfg(target_os = "windows")]
    cmd.creation_flags(agentmux_common::win32::CREATE_SUSPENDED | agentmux_common::win32::CREATE_NO_WINDOW);
    #[cfg(target_os = "linux")]
    unsafe {
        cmd.pre_exec(|| {
            libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL, 0, 0, 0);
            Ok(())
        });
    }
    #[cfg(not(target_os = "windows"))]
    cmd.process_group(0);

    let mut child = cmd.spawn().map_err(|e| SrvSpawnError::SpawnFailed(e.to_string()))?;
    let pid = child.id().ok_or_else(|| SrvSpawnError::SpawnFailed("child has no PID".to_string()))?;
    #[cfg(target_os = "windows")]
    {
        if !job_handle.is_null() {
            if let Err(e) = assign_pid_to_job(pid, job_handle) {
                let _ = child.start_kill();
                return Err(SrvSpawnError::JobAssignFailed(e));
            }
        }
        if tell_key_service {
            crate::key_service::register_and_log(pid);
        }
        if let Err(e) = agentmux_common::win32::resume_main_thread(pid) {
            let _ = child.start_kill();
            return Err(SrvSpawnError::ResumeFailed(e));
        }
    }
    Ok((child, pid))
}

/// Run `agentmux-srv migrate --prepare` while srv is stopped, as the splash's
/// "Updating data" stage: copy the previous version's data forward,
/// back up, run the pending migrations, each a sub-row. The upgrade step of
/// `docs/specs/SPEC_FAST_STARTUP_UPGRADE_OWNS_MIGRATIONS_AND_UPDATES_2026_09_15.md`
/// §10, run by [`spawn_srv`] when srv reports `AGENTMUXSRV-NEEDS-PREPARE`.
async fn run_prepare(
    launcher_exe_dir: &Path,
    paths: &DataPaths,
    #[cfg(target_os = "windows")] job_handle: windows_sys::Win32::Foundation::HANDLE,
    sink: &crate::startup_events::StartupEventSink,
) -> Result<(), SrvSpawnError> {
    sink.stage_begin("prepare", "Updating data");
    let t = std::time::Instant::now();
    let backend_path = resolve_srv_binary(launcher_exe_dir)?;
    let mut cmd = Command::new(&backend_path);
    cmd.args(["--wavedata", &paths.data_dir.to_string_lossy(), "migrate", "--prepare"])
        .envs(paths.common.to_env_vars())
        // Argument parsing wants an auth key; migrate never uses it.
        .env("AGENTMUX_AUTH_KEY", "migrate-placeholder")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    // In the launcher's process tree like srv itself: a launcher that dies
    // mid-update must not leave a migration writing the stores unsupervised.
    let (mut child, _pid) = spawn_in_launcher_tree(
        &mut cmd,
        #[cfg(target_os = "windows")]
        job_handle,
    )
    .map_err(|e| SrvSpawnError::SpawnFailed(format!("migrate --prepare: {e}")))?;

    // stdout carries only the NDJSON summary: logged.
    if let Some(stdout) = child.stdout.take() {
        tokio::spawn(async move {
            let mut lines = BufReader::new(stdout).lines();
            while let Ok(Some(line)) = lines.next_line().await {
                crate::log(&format!("[prepare] {line}"));
            }
        });
    }
    let mut failure = None;
    let (mut held, mut headless) = (None, None);
    let mut handle_line = |line: String| {
        if let Some(reason) = agentmux_common::srv_stderr::parse_migration_failed_line(&line) {
            failure = Some(reason);
        } else if let Some(running) = agentmux_common::srv_stderr::parse_headless_running_line(&line) {
            headless = Some(running);
        } else if let Some((owner, _)) = agentmux_common::srv_stderr::parse_shared_folder_held_line(&line) {
            crate::log(&format!("[prepare] the shared folder is held by {owner}"));
            held = Some(owner);
        } else if !forward_progress_line(&line, "prepare", sink) {
            crate::log(&format!("[prepare stderr] {line}"));
        }
    };
    // Wait for the process, not for stderr's EOF: a grandchild that inherited
    // stderr would hold it open after migrate exits and leave the splash on
    // "Updating data" forever (ANALYSIS_MIGRATE_STDOUT_HANG_2026_06_26).
    // The process itself gets no deadline: it may wait up to 30 minutes for
    // another instance's migration lock, and the splash shows that wait.
    let mut stderr = child.stderr.take().map(|s| BufReader::new(s).lines());
    let status = loop {
        tokio::select! {
            status = child.wait() => break status,
            line = async {
                match stderr.as_mut() {
                    Some(lines) => lines.next_line().await,
                    None => std::future::pending().await,
                }
            } => match line {
                Ok(Some(line)) => handle_line(line),
                _ => stderr = None,
            },
        }
    }
    .map_err(|e| SrvSpawnError::SpawnFailed(format!("migrate --prepare wait: {e}")))?;
    // What it wrote just before exiting, without waiting on a held-open pipe.
    if let Some(mut lines) = stderr {
        let drain = async {
            while let Ok(Some(line)) = lines.next_line().await {
                handle_line(line);
            }
        };
        let _ = tokio::time::timeout(std::time::Duration::from_secs(2), drain).await;
    }
    let ms = t.elapsed().as_millis() as u64;
    if status.success() {
        sink.stage_end("prepare", ms, crate::startup_events::StartupStatus::Ok, None);
        crate::log(&format!("prepare: done in {ms} ms"));
        Ok(())
    } else if headless.is_some() || status.code() == Some(agentmux_common::srv_stderr::HEADLESS_RUNNING_EXIT) {
        sink.stage_end("prepare", ms, crate::startup_events::StartupStatus::Error, Some("AgentMux Headless is running".into()));
        Err(headless_running_error(headless))
    } else if held.is_some() || status.code() == Some(agentmux_common::srv_stderr::SHARED_FOLDER_HELD_EXIT) {
        let why = "another version holds the shared folder";
        sink.stage_end("prepare", ms, crate::startup_events::StartupStatus::Error, Some(why.into()));
        Err(SrvSpawnError::SharedFolderHeld(held.unwrap_or_default()))
    } else {
        sink.stage_end("prepare", ms, crate::startup_events::StartupStatus::Error, Some("failed".into()));
        Err(SrvSpawnError::MigrationFailed(
            failure.unwrap_or_else(|| format!("agentmux-srv migrate --prepare exited with {status}")),
        ))
    }
}

/// Start srv and wait for it to be ready ([`spawn_srv_once`]). If srv finds
/// data that needs preparing (a new version's first start, pending
/// migrations), it exits before writing anything; this then runs
/// `migrate --prepare` on the splash and starts srv once more. A second
/// "needs preparing" is a failure, never a loop.
pub async fn spawn_srv(
    launcher_exe_dir: &Path,
    paths: &DataPaths,
    srv_pipe_path: &str,
    #[cfg(target_os = "windows")] job_handle: windows_sys::Win32::Foundation::HANDLE,
    sink: &crate::startup_events::StartupEventSink,
    restart_id: Option<&str>,
) -> Result<(SrvSpawnResult, Child), SrvSpawnError> {
    #[cfg(target_os = "windows")]
    let attempt = || spawn_srv_once(launcher_exe_dir, paths, srv_pipe_path, job_handle, sink, restart_id);
    #[cfg(not(target_os = "windows"))]
    let attempt = || spawn_srv_once(launcher_exe_dir, paths, srv_pipe_path, sink, restart_id);
    let started = match attempt().await {
        Err(SrvSpawnError::NeedsPrepare(reason)) => {
            crate::log(&format!("srv: data needs preparing ({reason}); running migrate --prepare"));
            #[cfg(target_os = "windows")]
            run_prepare(launcher_exe_dir, paths, job_handle, sink).await?;
            #[cfg(not(target_os = "windows"))]
            run_prepare(launcher_exe_dir, paths, sink).await?;
            match attempt().await {
                Err(SrvSpawnError::NeedsPrepare(reason)) => Err(SrvSpawnError::MigrationFailed(format!(
                    "the data still needs preparing after migrate --prepare: {reason}"
                ))),
                other => other,
            }
        }
        other => other,
    };
    // The tray's Quit asks this srv who is working (`quit_ask`).
    if let Ok((result, _)) = &started {
        crate::quit_ask::srv_is_at(&result.web_endpoint, &result.auth_key);
    }
    started
}

/// Spawn srv as a child of the launcher, assigned to launcher's
/// Job Object J0 so it dies cleanly with the launcher tree.
///
/// `launcher_exe_dir` is used to locate the srv binary alongside the
/// launcher (or in `runtime/` for portable). `paths` carries the
/// data + config dirs and is propagated to srv via env vars.
/// `job_handle` is the launcher's Job Object so srv joins the same
/// kill-on-job-close contract as the host. Returns once srv prints
/// `AGENTMUXSRV-ESTART` (or the 30s timeout fires).
///
/// Caller keeps the returned `Child` alive — drop closes srv's
/// stdin and srv's existing PPID death-watcher takes over (already
/// part of agentmux-srv per `SPEC_BACKEND_LIFECYCLE.md`).
// Phase E.1b — `srv_pipe_path` is the launcher-computed pipe path
// (same data-dir hash as launcher's own pipe, different leaf name).
// Passed via `AGENTMUX_SRV_PIPE_PATH` so srv doesn't have to
// recompute the hash; launcher is the single source of truth.
async fn spawn_srv_once(
    launcher_exe_dir: &Path,
    paths: &DataPaths,
    srv_pipe_path: &str,
    #[cfg(target_os = "windows")] job_handle: windows_sys::Win32::Foundation::HANDLE,
    sink: &crate::startup_events::StartupEventSink,
    // The incident the launcher records for this respawn (`incidents`), so srv's
    // start-up count of the agents it stopped lands on that notice; `None` for a
    // cold start.
    restart_id: Option<&str>,
) -> Result<(SrvSpawnResult, Child), SrvSpawnError> {
    sink.stage_begin("backend", "Backend startup");
    let srv_t = std::time::Instant::now();
    let backend_path = resolve_srv_binary(launcher_exe_dir)?;

    // Generate a fresh auth_key per run (UUID v4 — same as host did).
    // This is the launcher's responsibility now; host receives it via
    // AGENTMUX_AUTH_KEY env so srv + host + frontend agree on the key.
    let auth_key = uuid::Uuid::new_v4().to_string();
    // Minted alongside auth_key, same lifetime/reuse rules — see
    // `SrvSpawnResult::host_reg_secret`'s doc comment.
    let host_reg_secret = uuid::Uuid::new_v4().to_string();
    let client_key = new_client_key();
    let version = env!("CARGO_PKG_VERSION");
    let instance_id = format!("v{}", version);

    // app_path = launcher's exe dir (used by srv for finding bundled
    // tooling like jq.exe / rg.exe). In portable mode this is the
    // top of the portable folder; the runtime/tools/bin/ subdir
    // lives under runtime/, but srv's app_path lookup is currently
    // exe_dir-based per the host's code.
    //
    // For B.1 we keep parity: pass exe_dir of the LAUNCHER. If srv
    // tooling lookup breaks, follow up — log it loudly.
    let app_path_str = launcher_exe_dir.to_string_lossy().to_string();

    let mut cmd = Command::new(&backend_path);
    cmd.args([
        "--wavedata",
        &paths.data_dir.to_string_lossy(),
        "--instance",
        &instance_id,
    ])
    .env("AGENTMUX_AUTH_KEY", &auth_key)
    .env("AGENTMUX_HOST_REG_SECRET", &host_reg_secret)
    .env("AGENTMUX_CLIENT_KEY", &client_key)
    // Canonical AGENTMUX_* env vars (INSTANCE_DIR / DATA_DIR /
    // CONFIG_DIR / LOG_DIR / CEF_CACHE_DIR / AGENTS_DIR / INSTANCE_
    // RUNTIME_DIR / SHARED_DIR / RUNTIME_MODE). Replaces the old
    // AGENTMUX_DATA_HOME / AGENTMUX_DEV / AGENTMUX_CONFIG_HOME /
    // AGENTMUX_SETTINGS_DIR pre-unification names. srv reads them
    // via `DataPaths::from_env()` (or the raw var names directly).
    .envs(paths.common.to_env_vars())
    .env("AGENTMUX_APP_PATH", &app_path_str)
    .env("AGENTMUX_SRV_PIPE_PATH", srv_pipe_path)
    // srv checks its data read-only and, if it needs preparing, exits for
    // `spawn_srv` to run `migrate --prepare` (`srv_stderr::NEEDS_PREPARE_PREFIX`).
    .env(agentmux_common::srv_stderr::SUPERVISOR_PREPARES_ENV, "1")
    .stdin(Stdio::piped())
    .stdout(Stdio::piped())
    .stderr(Stdio::piped())
    .kill_on_drop(false); // Job Object handles cleanup; tokio's kill-on-drop would force-kill.
    if let Some(id) = restart_id {
        cmd.env(agentmux_common::incidents::RESTART_ID_ENV, id);
    }

    let (mut child, pid) = spawn_daemon_in_launcher_tree(
        &mut cmd, &paths.data_dir,
        #[cfg(target_os = "windows")]
        job_handle,
    )?;

    let started_at = chrono::Utc::now().to_rfc3339();

    // Forward srv stdout to our log (info level; the launcher's log
    // file is the same one srv-logs end up in once we wire log
    // forwarding properly).
    if let Some(stdout) = child.stdout.take() {
        let pid_for_log = pid;
        tokio::spawn(async move {
            let mut reader = BufReader::new(stdout).lines();
            while let Ok(Some(line)) = reader.next_line().await {
                crate::log(&format!("[srv {} stdout] {}", pid_for_log, line));
            }
        });
    }

    // Parse stderr for AGENTMUXSRV-ESTART (the readiness signal). srv
    // writes other diagnostic lines too (AGENTMUXSRV-EVENT:..., plain
    // text); for B.1 we just log them. Phase B sub-PR B.2 will
    // forward AGENTMUXSRV-EVENT messages to subscribers via the IPC
    // event stream.
    let stderr = child
        .stderr
        .take()
        .ok_or_else(|| SrvSpawnError::SpawnFailed("no stderr handle".to_string()))?;
    let (tx, rx) = mpsc::channel::<SrvSpawnResult>(1);
    // Separate channel so the stderr reader can signal that migrations are running.
    // The ESTART waiter extends its deadline when it receives this ping so that a
    // large-dataset migration that takes longer than the normal 30s boot window
    // doesn't cause the launcher to kill srv prematurely.
    let (migration_tx, migration_rx) = mpsc::channel::<()>(4);
    // Third channel: srv reports a fatal migration failure on stderr and exits
    // 1 without ESTART. Without this the waiter would only notice via the 30s
    // timeout, and the user would see "timeout" instead of the actual error.
    let (failure_tx, failure_rx) = mpsc::channel::<String>(1);
    // srv's data needs `migrate --prepare`; srv exits right after the line.
    let (prepare_tx, prepare_rx) = mpsc::channel::<String>(1);
    let auth_key_for_estart = auth_key.clone();
    let host_reg_secret_for_estart = host_reg_secret.clone();
    let started_at_for_estart = started_at.clone();
    let pid_for_log = pid;
    let sink_for_migrations = sink.clone();
    tokio::spawn(async move {
        let mut reader = BufReader::new(stderr).lines();
        let mut estart_sent = false;
        while let Ok(Some(line)) = reader.next_line().await {
            let estart = if estart_sent { None } else { agentmux_common::srv_stderr::parse_estart_line(&line) };
            if let Some(parsed) = estart {
                let result = SrvSpawnResult {
                    pid: pid_for_log,
                    ws_endpoint: parsed.ws_endpoint,
                    web_endpoint: parsed.web_endpoint,
                    instance_id: parsed.instance_id,
                    auth_key: auth_key_for_estart.clone(),
                    host_reg_secret: host_reg_secret_for_estart.clone(),
                    client_key: client_key.clone(),
                    pending_migrations: parsed.pending_migrations,
                    started_at: started_at_for_estart.clone(),
                };
                crate::log(&format!(
                    "srv {} ready: ws={} web={} instance={} pending_migrations={}",
                    result.pid, result.ws_endpoint, result.web_endpoint, result.instance_id,
                    result.pending_migrations
                ));
                let _ = tx.send(result).await;
                estart_sent = true;
            } else if let Some(reason) = agentmux_common::srv_stderr::parse_needs_prepare_line(&line) {
                crate::log(&format!("[srv {} needs prepare] {}", pid_for_log, reason));
                let _ = prepare_tx.send(reason).await;
            } else if let Some(reason) =
                agentmux_common::srv_stderr::parse_migration_failed_line(&line)
            {
                crate::log(&format!("[srv {} MIGRATION FAILED] {}", pid_for_log, reason));
                let _ = failure_tx.send(reason).await;
            } else if note_shared_folder_held(&line, pid_for_log) || note_headless_running(&line, pid_for_log) {
            } else if agentmux_common::srv_stderr::is_migrating_line(&line) {
                crate::log(&format!("[srv {} migrating] {}", pid_for_log, line));
                let _ = migration_tx.send(()).await;
            } else if forward_progress_line(&line, "backend", &sink_for_migrations) {
                // A migration or copy-forward / snapshot / lock-wait / backup step: a sub-row of the open
                // "backend" stage (docs/reports/REPORT_SPLASH_SCREEN_ARCHITECTURE_RETHINK_2026_09_14.md §2.1/§4).
            } else if let Some(req) = agentmux_common::srv_stderr::parse_upgrade_line(&line) {
                crate::log(&format!("[srv {} upgrade] {}", pid_for_log, line));
                crate::upgrade_restart::forward(req);
            } else if agentmux_common::srv_stderr::parse_event_line(&line).is_some() {
                crate::log(&format!("[srv {} event] {}", pid_for_log, line));
                // Phase B.2 will forward these to subscribers.
            } else {
                crate::log(&format!("[srv {} stderr] {}", pid_for_log, line));
            }
        }
        // EOF on stderr → srv exited (or its stderr closed). Logged
        // by the wait-task in main; nothing else to do here.
    });

    // Wait for ESTART. Both error paths must explicitly start_kill
    // the child before returning — same kill_on_drop(false) leak
    // class as the assign/resume failures above. Without this, the
    // 30s timeout in degraded mode (J0 absent) would leak a fully-
    // running srv that keeps the data dir lockfile, blocking the
    // next launch (#571).
    //
    let mut channels = EstartChannels { ready: rx, migrating: migration_rx, failed: failure_rx, needs_prepare: Some(prepare_rx) };
    let recv = wait_for_estart(&mut channels, || {
        crate::log("srv: migration in progress — ESTART deadline extended to 30 minutes")
    })
    .await;
    match recv {
        EstartWait::Timeout => {
            let _ = child.start_kill();
            sink.stage_end(
                "backend",
                srv_t.elapsed().as_millis() as u64,
                crate::startup_events::StartupStatus::Error,
                Some("timeout (30s)".into()),
            );
            Err(SrvSpawnError::EstartTimeout)
        }
        EstartWait::MigrationFailed(reason) => {
            // srv exits itself right after the line; start_kill on an
            // already-exited child is a harmless no-op and keeps this arm in
            // the same shape as the other two failure paths.
            let _ = child.start_kill();
            sink.stage_end(
                "backend",
                srv_t.elapsed().as_millis() as u64,
                crate::startup_events::StartupStatus::Error,
                Some("migration failed".into()),
            );
            Err(SrvSpawnError::MigrationFailed(reason))
        }
        EstartWait::NeedsPrepare(reason) => {
            // srv exits by itself right after the line; `migrate --prepare`
            // must not start while it may still hold the data, so wait for
            // the real exit, forcing it only if it hangs.
            if tokio::time::timeout(std::time::Duration::from_secs(10), child.wait()).await.is_err() {
                let _ = child.start_kill();
                let _ = child.wait().await;
            }
            sink.stage_end(
                "backend",
                srv_t.elapsed().as_millis() as u64,
                crate::startup_events::StartupStatus::Ok,
                Some("data needs updating".into()),
            );
            Err(SrvSpawnError::NeedsPrepare(reason))
        }
        EstartWait::Ready(None) => Err(closed_before_ready(&mut child, &sink, srv_t.elapsed()).await),
        EstartWait::Ready(Some(result)) => {
            sink.stage_end(
                "backend",
                srv_t.elapsed().as_millis() as u64,
                crate::startup_events::StartupStatus::Ok,
                None,
            );
            Ok((result, child))
        }
    }
}

/// Who holds the shared folder, as srv's last stderr line said just before it exited `SHARED_FOLDER_HELD_EXIT`. The launcher
/// starts one srv at a time, and the reader of its stderr and the one that reaps it are in different tasks.
static SHARED_FOLDER_HOLDER: std::sync::Mutex<String> = std::sync::Mutex::new(String::new());

/// Log and remember srv's "shared folder held" line; `false` for any other line.
fn note_shared_folder_held(line: &str, pid: u32) -> bool {
    let Some((owner, reason)) = agentmux_common::srv_stderr::parse_shared_folder_held_line(line) else { return false };
    crate::log(&format!("[srv {pid} shared folder held] by {owner}: {reason}"));
    if let Ok(mut held) = SHARED_FOLDER_HOLDER.lock() {
        *held = owner;
    }
    true
}

/// The Headless that is running, as srv's last stderr line said just before it exited `HEADLESS_RUNNING_EXIT`: who, and the address.
static HEADLESS_RUNNING: std::sync::Mutex<(String, String)> = std::sync::Mutex::new((String::new(), String::new()));

/// Log and remember srv's "Headless is running" line; `false` for any other line.
fn note_headless_running(line: &str, pid: u32) -> bool {
    let Some((owner, url)) = agentmux_common::srv_stderr::parse_headless_running_line(line) else { return false };
    crate::log(&format!("[srv {pid} headless running] {owner} at {url}"));
    if let Ok(mut running) = HEADLESS_RUNNING.lock() {
        *running = (owner, url);
    }
    true
}

/// The refusal for a Headless that runs, from what `migrate --prepare` said of it (nothing, when it only exited with the code).
fn headless_running_error(said: Option<(String, String)>) -> SrvSpawnError {
    let (owner, url) = said.unwrap_or_default();
    SrvSpawnError::HeadlessRunning { owner, url }
}

/// What [`note_headless_running`] recorded, once.
fn take_headless_running() -> (String, String) {
    HEADLESS_RUNNING.lock().map(|mut running| std::mem::take(&mut *running)).unwrap_or_default()
}

/// The holder recorded by [`note_shared_folder_held`], once: the next refusal starts from nothing.
fn take_shared_folder_holder() -> String {
    SHARED_FOLDER_HOLDER.lock().map(|mut held| std::mem::take(&mut *held)).unwrap_or_default()
}

/// The error for an srv that exited before ESTART: another server holding this data folder, and another version
/// holding the shared folder, have their own codes, so the supervisor can say that plainly; anything else is the
/// generic closed channel.
fn failure_before_ready(code: Option<i32>, held_by: &str) -> SrvSpawnError {
    match code {
        Some(agentmux_common::srv_stderr::DATA_DIR_HELD_EXIT) => SrvSpawnError::DataDirHeld,
        Some(agentmux_common::srv_stderr::SHARED_FOLDER_HELD_EXIT) => SrvSpawnError::SharedFolderHeld(held_by.to_string()),
        Some(agentmux_common::srv_stderr::HEADLESS_RUNNING_EXIT) => {
            let (owner, url) = take_headless_running();
            SrvSpawnError::HeadlessRunning { owner, url }
        }
        _ => SrvSpawnError::EstartChannelClosed,
    }
}

/// Reap an srv that closed its ESTART channel before becoming ready, and say which refusal it was: a
/// server already holding the data folder exits with `DATA_DIR_HELD_EXIT`, so the supervisor can show
/// that plainly instead of a bare failed start.
async fn closed_before_ready(
    child: &mut tokio::process::Child,
    sink: &crate::startup_events::StartupEventSink,
    elapsed: std::time::Duration,
) -> SrvSpawnError {
    let code = match tokio::time::timeout(std::time::Duration::from_secs(2), child.wait()).await {
        Ok(Ok(status)) => status.code(),
        _ => {
            let _ = child.start_kill();
            let _ = child.wait().await;
            None
        }
    };
    let error = failure_before_ready(code, &take_shared_folder_holder());
    let why = match error {
        SrvSpawnError::DataDirHeld => "another server holds this data folder",
        SrvSpawnError::SharedFolderHeld(_) => "another version holds the shared folder",
        SrvSpawnError::HeadlessRunning { .. } => "AgentMux Headless is running",
        _ => "backend exited before it was ready",
    };
    sink.stage_end("backend", elapsed.as_millis() as u64, crate::startup_events::StartupStatus::Error, Some(why.to_string()));
    error
}

/// What [`report_spawn_failure`]'s offer of the version before did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
// Only a Linux package install has a version to go back to.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub enum GoBack {
    /// There was nothing to offer, or the question could not be put on screen.
    NotOffered,
    /// The person was asked and nothing was installed.
    Declined,
    /// The helper is waiting for this launcher to exit.
    Accepted,
}

/// Show the person why an srv spawn failed, in plain words. Kept here so Windows and Unix say the same words.
#[cfg_attr(not(any(target_os = "windows", all(test, target_os = "linux"))), allow(dead_code))]
pub fn show_spawn_failure(e: &SrvSpawnError, data_dir: &std::path::Path) {
    report_spawn_failure(e, data_dir, crate::install_gate::show_start_failure, || GoBack::NotOffered);
}

/// [`show_spawn_failure`] where the version before can be offered (`offer`). A failure with a reason of its own is said
/// before the question; a bare one only when nothing was offered, since the question already says the start failed.
pub fn report_spawn_failure(
    e: &SrvSpawnError,
    data_dir: &std::path::Path,
    show: impl FnOnce(&str, &str),
    offer: impl FnOnce() -> GoBack,
) {
    // Whatever the failure, the start window must not stay up over what is asked or said next.
    crate::install_gate::dismiss_start_window();
    let words = spawn_failure_words(e, data_dir, &crate::logging::log_path());
    if is_bare(e) {
        if offer() == GoBack::NotOffered {
            if let Some((title, body)) = words {
                show(title, &body);
            }
        }
        return;
    }
    if let Some((title, body)) = words {
        show(title, &body);
    }
    offer();
}

/// Whether `e` tells the person no more than that the server did not start.
fn is_bare(e: &SrvSpawnError) -> bool {
    match e {
        SrvSpawnError::BinaryNotFound(_) | SrvSpawnError::SpawnFailed(_) | SrvSpawnError::EstartTimeout | SrvSpawnError::EstartChannelClosed => true,
        #[cfg(target_os = "windows")]
        SrvSpawnError::JobAssignFailed(_) | SrvSpawnError::ResumeFailed(_) => true,
        _ => false,
    }
}

/// What to say about a server that did not start. No catch-all: a new way to fail has to be given words here, or a
/// reason in the tests for having none.
fn spawn_failure_words(e: &SrvSpawnError, data_dir: &std::path::Path, log: &std::path::Path) -> Option<(&'static str, String)> {
    Some(match e {
        SrvSpawnError::BinaryNotFound(_) => (
            START_FAILED_DIALOG_TITLE,
            start_failed_body("A program AgentMux needs is missing from its install, so AgentMux did not start. Install AgentMux again.", log),
        ),
        SrvSpawnError::SpawnFailed(_) => (START_FAILED_DIALOG_TITLE, start_failed_body(NOT_STARTED_BODY, log)),
        #[cfg(target_os = "windows")]
        SrvSpawnError::JobAssignFailed(_) | SrvSpawnError::ResumeFailed(_) => {
            (START_FAILED_DIALOG_TITLE, start_failed_body(NOT_STARTED_BODY, log))
        }
        SrvSpawnError::EstartChannelClosed => (
            START_FAILED_DIALOG_TITLE,
            start_failed_body(
                "AgentMux's background service stopped before it was ready, so AgentMux did not start. \
                 Start AgentMux again; if this keeps happening, install it again.",
                log,
            ),
        ),
        // `spawn_srv` prepares the data and starts again; an srv that still asks comes back as `MigrationFailed`.
        SrvSpawnError::NeedsPrepare(_) => return None,
        SrvSpawnError::MigrationFailed(reason) => (MIGRATION_FAILED_DIALOG_TITLE, migration_failed_dialog_body(reason)),
        // Another server (a headless one, or another launch) holds this channel's data folder: say so plainly rather
        // than let the splash end on a failed start.
        SrvSpawnError::DataDirHeld => (DATA_DIR_HELD_DIALOG_TITLE, data_dir_held_dialog_body(data_dir)),
        // Another version uses the shared folder and this one has to update it first: say who, and to close it.
        SrvSpawnError::SharedFolderHeld(owner) => (SHARED_FOLDER_HELD_DIALOG_TITLE, shared_folder_held_dialog_body(owner)),
        // One AgentMux per computer: an AgentMux Headless runs, so this desktop does not start a second one.
        SrvSpawnError::HeadlessRunning { url, .. } => (HEADLESS_RUNNING_DIALOG_TITLE, headless_running_dialog_body(url)),
        SrvSpawnError::EstartTimeout => (SLOW_START_DIALOG_TITLE, start_failed_body(SLOW_START_DIALOG_BODY, log)),
    })
}

const START_FAILED_DIALOG_TITLE: &str = "AgentMux couldn't start";
#[cfg(not(target_os = "linux"))]
const NOT_STARTED_BODY: &str = "AgentMux's background service could not be started, so AgentMux did not start. \
Antivirus software may be blocking it. Start AgentMux again; if this keeps happening, install it again.";
#[cfg(target_os = "linux")]
const NOT_STARTED_BODY: &str = "AgentMux's background service could not be started, so AgentMux did not start. \
Start AgentMux again; if this keeps happening, install it again.";

/// `what` happened, and where the log that has the reason is.
fn start_failed_body(what: &str, log: &std::path::Path) -> String {
    format!("{what}{}", crate::logging::log_note_for(log))
}

const SLOW_START_DIALOG_TITLE: &str = "AgentMux took too long to start";
const SLOW_START_DIALOG_BODY: &str = "AgentMux's background service did not answer in time, so AgentMux did not start. \
This can happen on a busy or slow computer: start AgentMux again.";

/// Resolve the agentmux-srv binary path from the LAUNCHER's vantage
/// point.
///
/// Search order, mirroring the host's `resolve_backend_binary` in
/// sidecar.rs (minus its workspace `dist/bin` fallback) but anchored at
/// the launcher's exe dir:
///   1. `<launcher_dir>/runtime/agentmux-srv-{ver}-{os}.{arch}.exe`
///      (versioned portable layout)
///   2. `<launcher_dir>/runtime/agentmux-srv.exe` (dev fallback)
///   3. `<launcher_dir>/agentmux-srv-{ver}-{os}.{arch}.exe`
///      (launcher in same dir as srv — should not happen in portable
///      but covers cargo-built dev mode where launcher + srv both
///      land in target/release/)
///   4. `<launcher_dir>/agentmux-srv.exe` (dev fallback)
fn resolve_srv_binary(launcher_exe_dir: &Path) -> Result<PathBuf, SrvSpawnError> {
    use agentmux_common::srv_binary;
    let backend_name = "agentmux-srv";
    let runtime = launcher_exe_dir.join("runtime");
    // A `setup.exe` install keeps this version's server in its own folder, `runtime/<version>/`; the flat `runtime/` is
    // a portable folder or an install from before that layout.
    let versioned = runtime.join(env!("CARGO_PKG_VERSION"));
    let candidates = srv_binary::candidates(&[&versioned, &runtime, launcher_exe_dir], backend_name, srv_binary::EXE_SUFFIX);
    if let Some(found) = candidates.iter().find(|p| p.exists()) {
        return Ok(found.clone());
    }

    Err(SrvSpawnError::BinaryNotFound(format!(
        "{} v{} not found. Searched:\n  {}",
        backend_name,
        srv_binary::VERSION,
        candidates
            .iter()
            .map(|p| p.display().to_string())
            .collect::<Vec<_>>()
            .join("\n  ")
    )))
}

/// Assign a process to the launcher's Job Object J0. Used by
/// `spawn_srv` for srv and exported for `main.rs` to use for the
/// host. Separated from job creation because both children join
/// the SAME job (only one J0 ever exists per launcher run).
#[cfg(target_os = "windows")]
pub fn assign_pid_to_job(
    pid: u32,
    job: windows_sys::Win32::Foundation::HANDLE,
) -> Result<(), String> {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::JobObjects::AssignProcessToJobObject;
    use windows_sys::Win32::System::Threading::{
        OpenProcess, PROCESS_SET_QUOTA, PROCESS_TERMINATE,
    };
    unsafe {
        let process = OpenProcess(PROCESS_SET_QUOTA | PROCESS_TERMINATE, 0, pid);
        if process.is_null() {
            return Err(format!("OpenProcess({}) returned null", pid));
        }
        let ok = AssignProcessToJobObject(job, process);
        CloseHandle(process);
        if ok == 0 {
            return Err(format!(
                "AssignProcessToJobObject failed for pid={}",
                pid
            ));
        }
        Ok(())
    }
}

#[cfg(test)]
mod migration_failed_tests {
    use super::*;

    /// A data update that failed is shown by the desktop's own box, with the start window taken down first.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_failed_start_is_shown_by_a_native_box() {
        use std::os::unix::fs::PermissionsExt;
        // The box is another program and the start window a variable of the environment: run in a process of its own.
        if std::env::var_os("AGENTMUX_TEST_SHOW_FAILURE").is_some() {
            show_spawn_failure(&SrvSpawnError::MigrationFailed("disk full".into()), std::path::Path::new("data"));
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let zenity = dir.path().join("zenity");
        std::fs::write(&zenity, "#!/bin/sh\nprintf '%s\\n' \"$@\" > \"$(dirname \"$0\")/shown\"\n").unwrap();
        std::fs::set_permissions(&zenity, std::fs::Permissions::from_mode(0o755)).unwrap();
        let ready = dir.path().join("ready");
        let tests = module_path!().split_once("::").unwrap().1;
        let status = std::process::Command::new(std::env::current_exe().unwrap())
            .args([format!("{tests}::a_failed_start_is_shown_by_a_native_box").as_str(), "--exact"])
            .env("AGENTMUX_TEST_SHOW_FAILURE", "1")
            .env("AGENTMUX_SPLASH_READY_FILE", &ready)
            .env("PATH", format!("{}:{}", dir.path().display(), std::env::var("PATH").unwrap_or_default()))
            .status()
            .unwrap();
        assert!(status.success());
        assert!(ready.exists(), "the start window is taken down");
        let shown = std::fs::read_to_string(dir.path().join("shown")).expect("a box");
        assert!(shown.contains("disk full"), "{shown}");
    }

    #[test]
    fn display_names_the_migration_and_carries_srv_reason() {
        let e = SrvSpawnError::MigrationFailed("migration 0007 failed: disk I/O error".into());
        assert_eq!(e.to_string(), "database migration failed: migration 0007 failed: disk I/O error");
    }

    /// The ways a start can fail that have no words of their own, and why.
    const WITHOUT_WORDS: [(&str, &str); 1] = [("NeedsPrepare", "spawn_srv handles it, and turns a repeat into MigrationFailed")];

    fn every_failure() -> Vec<SrvSpawnError> {
        vec![
            SrvSpawnError::BinaryNotFound("x".into()),
            SrvSpawnError::SpawnFailed("x".into()),
            #[cfg(target_os = "windows")]
            SrvSpawnError::JobAssignFailed("x".into()),
            #[cfg(target_os = "windows")]
            SrvSpawnError::ResumeFailed("x".into()),
            SrvSpawnError::EstartTimeout,
            SrvSpawnError::EstartChannelClosed,
            SrvSpawnError::MigrationFailed("x".into()),
            SrvSpawnError::NeedsPrepare("x".into()),
            SrvSpawnError::DataDirHeld,
            SrvSpawnError::SharedFolderHeld(String::new()),
            SrvSpawnError::HeadlessRunning { owner: String::new(), url: String::new() },
        ]
    }

    #[test]
    fn every_way_a_start_can_fail_has_words_or_a_reason_not_to() {
        for e in every_failure() {
            let debug = format!("{e:?}");
            let name = debug.split(['(', ' ']).next().unwrap();
            let listed = WITHOUT_WORDS.iter().any(|(n, _)| *n == name);
            assert_eq!(spawn_failure_words(&e, std::path::Path::new("data"), std::path::Path::new("no-log")).is_none(), listed, "{name}");
        }
    }

    /// A log in a folder of the test's own.
    fn a_log() -> (tempfile::TempDir, std::path::PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let log = dir.path().join("agentmux-launcher.log");
        std::fs::write(&log, "line").unwrap();
        (dir, log)
    }

    #[test]
    fn a_server_that_stops_at_once_is_said_with_the_log_and_what_to_do() {
        let (_dir, log) = a_log();
        let (_, body) = spawn_failure_words(&SrvSpawnError::EstartChannelClosed, std::path::Path::new("data"), &log).expect("a box");
        assert!(body.contains(&log.display().to_string()) && body.contains("Start AgentMux again"), "{body}");
    }

    #[test]
    fn a_slow_start_names_the_log_too() {
        let (_dir, log) = a_log();
        let (_, body) = spawn_failure_words(&SrvSpawnError::EstartTimeout, std::path::Path::new("data"), &log).expect("a box");
        assert!(body.contains(&log.display().to_string()) && body.contains("start AgentMux again"), "{body}");
    }

    #[test]
    fn antivirus_is_not_blamed_on_linux() {
        assert_eq!(NOT_STARTED_BODY.contains("Antivirus"), !cfg!(target_os = "linux"));
    }

    /// What is said and asked, in order.
    fn said_and_asked(e: SrvSpawnError, answer: GoBack) -> Vec<&'static str> {
        let order = std::cell::RefCell::new(Vec::new());
        report_spawn_failure(&e, std::path::Path::new("data"), |_, _| order.borrow_mut().push("box"), || {
            order.borrow_mut().push("offer");
            answer
        });
        order.into_inner()
    }

    #[test]
    fn a_bare_failure_gets_a_box_only_when_no_way_back_was_offered() {
        let bare: [fn() -> SrvSpawnError; 3] =
            [|| SrvSpawnError::EstartChannelClosed, || SrvSpawnError::EstartTimeout, || SrvSpawnError::SpawnFailed("x".into())];
        for e in bare {
            assert_eq!(said_and_asked(e(), GoBack::NotOffered), ["offer", "box"]);
            assert_eq!(said_and_asked(e(), GoBack::Declined), ["offer"]);
            assert_eq!(said_and_asked(e(), GoBack::Accepted), ["offer"]);
        }
    }

    #[test]
    fn a_failure_with_a_reason_says_it_before_offering_the_way_back() {
        let e = SrvSpawnError::MigrationFailed("disk full".into());
        assert_eq!(said_and_asked(e, GoBack::Declined), ["box", "offer"]);
    }

    #[test]
    fn a_server_too_slow_to_start_is_said_on_screen() {
        let (_, body) = spawn_failure_words(&SrvSpawnError::EstartTimeout, std::path::Path::new("data"), std::path::Path::new("no-log")).expect("a box");
        assert!(body.contains("start AgentMux again"), "{body}");
    }

    #[test]
    fn dialog_body_includes_reason_and_restart_guidance() {
        let body = migration_failed_dialog_body("open shared store: database is locked");
        assert!(body.contains("open shared store: database is locked"));
        assert!(body.contains("Restart AgentMux to retry"));
        assert!(body.contains("Nothing is lost"));
        assert!(body.contains("the newest AgentMux from agentmux.ai"), "must give a way on besides retrying");
        assert!(body.contains("shared/backups/pre-migration-"), "must say where the pre-run copy lives");
    }

    #[test]
    fn dialog_body_never_asserts_a_backup_exists() {
        // reagent P1 on #3043: `backup_stores` failing is itself one of the
        // error paths, so the body must not promise a snapshot/backup was
        // taken. The wording states the ordering (copy first, then migrate)
        // and lets the reason text — which names the backup step when that
        // is what failed — carry the rest.
        let body = migration_failed_dialog_body("run_pending_migrations: backup failed: disk full");
        assert!(!body.contains("has not been changed:"), "unconditional data-safety claim");
        assert!(!body.contains("a snapshot was taken"), "unconditional snapshot claim");
        assert!(body.contains("if the error above is about writing that copy, nothing was changed"));
    }

    #[test]
    fn stderr_line_from_srv_parses_into_the_reason_the_dialog_shows() {
        // End-to-end over the shared protocol: what srv writes is what the
        // launcher reads, without either side owning the literal.
        let line = agentmux_common::srv_stderr::migration_failed_line("mark applied 0011: readonly db");
        let reason = agentmux_common::srv_stderr::parse_migration_failed_line(&line).expect("tagged line");
        assert_eq!(reason, "mark applied 0011: readonly db");
        assert!(!line.starts_with("AGENTMUXSRV-MIGRATING"), "must not be swallowed by the MIGRATING branch");
    }

    #[test]
    fn an_srv_refused_because_another_holds_the_data_folder_is_told_apart_from_a_closed_channel() {
        assert!(matches!(
            failure_before_ready(Some(agentmux_common::srv_stderr::DATA_DIR_HELD_EXIT), ""),
            SrvSpawnError::DataDirHeld
        ));
        for code in [None, Some(1)] {
            assert!(matches!(failure_before_ready(code, ""), SrvSpawnError::EstartChannelClosed), "{code:?}");
        }
        assert_eq!(SrvSpawnError::DataDirHeld.to_string(), "another AgentMux server is already using this data folder");
    }

    #[test]
    fn an_srv_refused_because_another_version_holds_the_shared_folder_says_so_and_by_whom() {
        let code = Some(agentmux_common::srv_stderr::SHARED_FOLDER_HELD_EXIT);
        assert!(matches!(failure_before_ready(code, "AgentMux 0.60.56 (stable)"), SrvSpawnError::SharedFolderHeld(o) if o == "AgentMux 0.60.56 (stable)"));
        assert_eq!(SrvSpawnError::SharedFolderHeld(String::new()).to_string(), "another version of AgentMux is using the shared folder");
        let line = agentmux_common::srv_stderr::shared_folder_held_line("AgentMux 0.60.56 (stable)", "this version has no data yet");
        assert_eq!(agentmux_common::srv_stderr::parse_shared_folder_held_line(&line).unwrap().0, "AgentMux 0.60.56 (stable)");
    }

    #[test]
    fn an_srv_refused_because_a_headless_runs_says_so_and_where_to_open_it() {
        let line = agentmux_common::srv_stderr::headless_running_line("AgentMux 0.60.65 (headless)", "http://127.0.0.1:7380");
        assert!(note_headless_running(&line, 1));
        assert!(!note_headless_running("something else", 1));
        let error = failure_before_ready(Some(agentmux_common::srv_stderr::HEADLESS_RUNNING_EXIT), "");
        let SrvSpawnError::HeadlessRunning { owner, url } = error else { panic!("a refusal for a running Headless is its own error") };
        assert_eq!((owner.as_str(), url.as_str()), ("AgentMux 0.60.65 (headless)", "http://127.0.0.1:7380"));
        // The note is taken once: the next refusal starts from nothing.
        assert!(matches!(failure_before_ready(Some(agentmux_common::srv_stderr::HEADLESS_RUNNING_EXIT), ""), SrvSpawnError::HeadlessRunning { url, .. } if url.is_empty()));
        let body = headless_running_dialog_body("http://127.0.0.1:7380");
        assert!(body.contains("http://127.0.0.1:7380") && body.contains("agentmux stop") && body.contains("did not start a second"), "{body}");
        assert!(headless_running_dialog_body("").contains("agentmux open"));
        assert_eq!(SrvSpawnError::HeadlessRunning { owner: String::new(), url: String::new() }.to_string(), "AgentMux Headless is already running on this computer");
    }

    #[test]
    fn the_shared_folder_dialog_names_the_holder_and_says_to_close_it_and_never_interrupted() {
        let named = shared_folder_held_dialog_body("AgentMux 0.60.56 (stable)");
        assert!(named.contains("AgentMux 0.60.56 (stable) is running"), "{named}");
        assert!(named.contains("Close AgentMux 0.60.56 (stable), then open AgentMux again"), "{named}");
        let unnamed = shared_folder_held_dialog_body("");
        assert!(unnamed.contains("Another version of AgentMux is running") && unnamed.contains("Close the other AgentMux"), "{unnamed}");
        for body in [named, unnamed] {
            assert!(!body.to_lowercase().contains("interrupted"), "{body}");
        }
    }

    #[test]
    fn the_second_servers_dialog_says_which_folder_and_what_to_do_and_never_interrupted() {
        let body = data_dir_held_dialog_body(std::path::Path::new("/home/person/.agentmux/channels/stable/versions/0.60.53/data"));
        assert!(body.contains("already running for this channel"), "{body}");
        assert!(body.contains("0.60.53"), "names the folder: {body}");
        assert!(body.contains("`agentmux open`") && body.contains("`agentmux stop`"), "{body}");
        assert!(body.contains("Only one AgentMux can use a data folder at a time"), "{body}");
        assert!(!body.to_lowercase().contains("interrupted"), "not the splash's bare word: {body}");
        assert!(!body.contains("delete"), "never tell the person to delete the lock file: {body}");
    }
}
