// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Quitting the host: the tray's "Quit AgentMux" and the restart into a new
//! version the user agreed to.
//!
//! These used to send `quit_app` to the host's HTTP port with the token from
//! the port file, which made that token able to quit the app. They now go over
//! the launcher's own pipe to the host (`Command::QuitApp`), so the token only
//! opens and raises windows.
//!
//! A host from before 0.60.1 does not know `QuitApp` (it would drop it
//! without a word), so for one the launcher falls back to the HTTP command
//! that host still takes. A later host refuses that command when a launcher
//! started it, whatever the two versions are, so it gets `QuitApp`.
//!
//! **Quit always quits.** The request is not left to a host that may be gone
//! or stuck. It waits a few seconds for a host that is still starting, sends
//! `QuitApp`, and then waits for the host to exit. If there is no host, the
//! pipe refuses the request, or the host does not exit in time, the launcher
//! stops the app itself: the supervisor ends its loop, srv closes the agents
//! and exits through its own stop path, and the job takes the host with it.
//! A quit asked before the supervisor is that far is kept until it is, and then carried out the same way.
//!
//! On macOS the quit can start in the host (the app menu, ⌘Q, the Dock, logout).
//! It sends `QuitApp` up the same pipe and is answered as the tray is.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use agentmux_common::ipc::{ClientKind, Command};
use tokio::sync::{Mutex, Notify};

use crate::host_pipe::HostPipe;
use crate::old_versions::{parse_version, Version};
use crate::state::{ProcessState, State};

struct Installed {
    pipe: Arc<HostPipe>,
    state: Arc<Mutex<State>>,
    runtime: tokio::runtime::Handle,
    data_dir: PathBuf,
    dir_hash: String,
}

static INSTALLED: OnceLock<Installed> = OnceLock::new();

/// Set once a quit has been asked for, by the tray or by the agreed restart into a new version.
static QUIT_REQUESTED: AtomicBool = AtomicBool::new(false);

/// Set while a quit is being carried out, so a second confirmation joins it instead of starting
/// another loop beside it.
static QUITTING: AtomicBool = AtomicBool::new(false);

/// Woken when the launcher must stop the app without the host's help.
static FORCE: Notify = Notify::const_new();

/// How long a quit waits for a host that is still starting, or whose pipe refuses the request,
/// before the launcher stops the app itself.
const SETTLE: Duration = Duration::from_secs(5);
/// How long the host has to exit after it was asked to. It closes its windows and saves the
/// session first, which takes a few seconds; a host that is still there after this is stuck.
const EXIT_WAIT: Duration = Duration::from_secs(20);
const POLL: Duration = Duration::from_millis(500);
/// The first version whose host takes `QuitApp` from the pipe.
const FIRST_WITH_PIPE_QUIT: Version = (0, 60, 1);

/// Called by the supervisor once it has the host pipe and the launcher state,
/// from inside its runtime.
pub fn install(pipe: Arc<HostPipe>, state: Arc<Mutex<State>>, data_dir: &Path, dir_hash: &str) {
    let (data_dir, dir_hash) = (data_dir.to_path_buf(), dir_hash.to_string());
    let _ = INSTALLED.set(Installed {
        pipe,
        state,
        runtime: tokio::runtime::Handle::current(),
        data_dir,
        dir_hash,
    });
    // A quit asked while AgentMux was still starting had nothing to carry it out. No window program has been started
    // yet, so there is none to ask: the launcher stops what it did start.
    if quit_requested() {
        crate::log("quit: asked while AgentMux was starting");
        FORCE.notify_one();
    }
}

/// Whether `cmd`, from a client registered as `from`, is the host saying a quit was asked for.
pub fn host_asks_to_quit(from: Option<ClientKind>, cmd: &Command) -> bool {
    from == Some(ClientKind::Host) && matches!(cmd, Command::QuitApp)
}

/// Carries out a quit the host asked for. The flag is set here, on the thread that read the request, so the host's
/// exit cannot be judged before it; the rest runs on a thread of its own, as the tray's does.
pub fn quit_asked_by_host() {
    crate::log("quit: asked from the window");
    QUIT_REQUESTED.store(true, Ordering::SeqCst);
    let Some(ctx) = INSTALLED.get() else { return };
    let (dir, hash) = (ctx.data_dir.clone(), ctx.dir_hash.clone());
    let _ = std::thread::Builder::new()
        .name("agentmux-quit".into())
        .spawn(move || quit_host(&dir, &hash));
}

/// Whether a quit has been asked for. A host that exits after one has quit as asked.
pub fn quit_requested() -> bool {
    QUIT_REQUESTED.load(Ordering::SeqCst)
}

/// Completes when a quit cannot be left to the host. The supervisor ends its loop on it.
pub async fn forced() {
    FORCE.notified().await;
    crate::log("quit: stopping the app from the launcher");
}

/// Whether the host's exit with code 0 was a finish. It is not when nobody asked for a quit and the
/// launcher still lists a window the person can see: the host vanished, and is relaunched like
/// any other abnormal exit (waiting for memory first if there is none). A host that quits because
/// its last window was closed has reported that window closed first, so the list is empty.
/// A minimized window does not count: the host quits when the last window shown is closed and leaves one
/// that is minimized listed, which made every close of the app look like a vanish and brought it back.
pub async fn finished(state: &Mutex<State>) -> bool {
    let finished = settled(
        || async { still_open(&*state.lock().await) },
        quit_requested,
        REPORT_POLL,
        REPORT_SETTLE,
    )
    .await;
    if !finished {
        crate::log("CEF host exited with code 0 though nobody asked it to quit and its windows were still open — relaunching");
    }
    finished
}

/// Whether the launcher has reason to think the app should still be running: a window the person can see that keeps it
/// open (a floating pane does not), and the host has not said that its last window was closed.
fn still_open(state: &State) -> bool {
    !state.host_closed_last_window && any_shown(state.app_windows().map(|w| w.iconic))
}

/// Whether any listed window (given as its minimized flag) is one the person can see.
fn any_shown(iconic: impl IntoIterator<Item = bool>) -> bool {
    iconic.into_iter().any(|minimized| !minimized)
}

/// A host closes its last window and exits straight after, and the report of that window closing
/// reaches the launcher over a channel with no ordering against the exit. So an exit that looks like
/// a vanish waits this long for the launcher to catch up before it is judged.
const REPORT_SETTLE: Duration = Duration::from_millis(1500);
const REPORT_POLL: Duration = Duration::from_millis(100);

/// Whether an exit with code 0 was a finish: a quit was asked for, or the windows the launcher listed
/// are all reported closed by the end of `settle`. A host that vanished leaves its windows listed.
async fn settled<F, Fut>(mut windows_listed: F, quit_requested: impl Fn() -> bool, poll: Duration, settle: Duration) -> bool
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = bool>,
{
    let mut waited = Duration::ZERO;
    loop {
        if !vanished(quit_requested(), windows_listed().await) {
            return true;
        }
        if waited >= settle {
            return false;
        }
        tokio::time::sleep(poll).await;
        waited += poll;
    }
}

/// The windows a host that has gone had open are gone with it. Without this a window left listed
/// by a host that crashed makes a later quit look like a vanish. On Windows the next host opens them
/// again from the launcher's snapshot, so there the reducer drops them once it has taken it.
#[cfg(unix)]
pub async fn forget_dead_host_windows(state: &Mutex<State>) {
    state.lock().await.windows.clear();
}

fn vanished(quit_requested: bool, windows_listed: bool) -> bool {
    !quit_requested && windows_listed
}

/// What the launcher knows of the host.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Host {
    /// Not registered, or registered and gone.
    Missing,
    /// It takes `QuitApp`: send that down the pipe.
    Pipe,
    /// Too old for `QuitApp`, or a version that cannot be read: use the HTTP command.
    Http,
}

fn host_of(host_version: Option<&str>, own_version: &str) -> Host {
    match host_version {
        None => Host::Missing,
        Some(v) if v == own_version || parse_version(v).is_some_and(|v| v >= FIRST_WITH_PIPE_QUIT) => Host::Pipe,
        Some(_) => Host::Http,
    }
}

/// The version of the host that is running, if one is. A record of a host that has exited
/// does not count: an old one can sit beside the new host's.
fn running_host_version(state: &State) -> Option<String> {
    state
        .processes
        .values()
        .find(|p| p.kind == ClientKind::Host && !matches!(p.state, ProcessState::Exited { .. }))
        .map(|p| p.version.clone())
}

/// Takes the "a quit is under way" flag. False when it was already taken.
fn begin(flag: &AtomicBool) -> bool {
    !flag.swap(true, Ordering::SeqCst)
}

/// What a quit does next.
#[derive(Debug, PartialEq, Eq)]
enum Next {
    /// Ask the host, the way its version takes it.
    Send(Host),
    /// Look again shortly.
    Wait,
    /// Stop the app without the host.
    Force(&'static str),
}

/// `waited` is the time since the quit began; `sent_at` when the request went to the host;
/// `send_failed` whether the last attempt to send it failed.
fn next(host: Host, waited: Duration, sent_at: Option<Duration>, send_failed: bool) -> Next {
    if let Some(at) = sent_at {
        return if waited.saturating_sub(at) >= EXIT_WAIT {
            Next::Force("the host did not exit after it was asked to quit")
        } else {
            Next::Wait
        };
    }
    match host {
        Host::Missing if waited >= SETTLE => Next::Force("no host is running"),
        Host::Missing => Next::Wait,
        _ if send_failed && waited >= SETTLE => Next::Force("the host did not take the quit request"),
        other => Next::Send(other),
    }
}

/// Runs a quit to its end against whatever answers `observe` and `send`. `sleep` is the clock:
/// a test passes one that only counts.
fn drive(
    mut observe: impl FnMut() -> Host,
    mut send: impl FnMut(Host) -> bool,
    mut sleep: impl FnMut(Duration),
    log: impl Fn(&str),
) -> Result<(), &'static str> {
    let mut waited = Duration::ZERO;
    let mut sent_at: Option<Duration> = None;
    let mut send_failed = false;
    loop {
        match next(observe(), waited, sent_at, send_failed) {
            Next::Force(why) => {
                log(&format!("quit: {why} after {}s; stopping the app from the launcher", waited.as_secs()));
                return Err(why);
            }
            Next::Send(via) => {
                if send(via) {
                    log(&format!("quit: asked the host ({via:?}); waiting for it to exit"));
                    sent_at = Some(waited);
                    send_failed = false;
                } else {
                    send_failed = true;
                }
            }
            Next::Wait => {}
        }
        sleep(POLL);
        waited += POLL;
    }
}

/// Tells the host a Quit was held with nobody asked, so its windows can say why. Only over this launcher's own pipe.
/// Blocking, like [`quit_host`].
pub fn say_quit_held() {
    let Some(ctx) = INSTALLED.get() else { return };
    if let Err(e) = ctx
        .runtime
        .block_on(ctx.pipe.try_send_command_no_buffer(&Command::QuitHeld))
    {
        crate::log(&format!("quit: couldn't tell the host it was held: {e:?}"));
    }
}

/// Quits the app. Blocking: runs on the tray's thread or a blocking task, never on the async
/// runtime. A quit the host does not carry out is carried out by the launcher.
pub fn quit_host(data_dir: &std::path::Path, dir_hash: &str) {
    QUIT_REQUESTED.store(true, Ordering::SeqCst);
    // Still starting: `install` carries this out. `QUITTING` is left free, so that a later Quit still counts.
    let Some(ctx) = INSTALLED.get() else {
        crate::log("quit: asked before AgentMux has started");
        return;
    };
    if !begin(&QUITTING) {
        crate::log("quit: already quitting; this request joins it");
        return;
    }
    let own = env!("CARGO_PKG_VERSION");
    let observe = || {
        let version = ctx.runtime.block_on(async { running_host_version(&*ctx.state.lock().await) });
        host_of(version.as_deref(), own)
    };
    let send = |via: Host| match via {
        Host::Http => {
            let (dir, hash) = (data_dir.to_path_buf(), dir_hash.to_string());
            // Retries for as long as the host's port is not reachable: not waited on here, so the
            // time limit above still holds.
            std::thread::spawn(move || crate::tray::forward_tray_cmd(&dir, &hash, "quit_app"));
            true
        }
        _ => match ctx.runtime.block_on(ctx.pipe.try_send_command_no_buffer(&Command::QuitApp)) {
            Ok(()) => true,
            Err(e) => {
                crate::log(&format!("quit: the host pipe refused it: {e:?}"));
                false
            }
        },
    };
    if let Err(why) = drive(observe, send, std::thread::sleep, crate::log) {
        crate::log(&format!("quit: forcing ({why})"));
        FORCE.notify_one();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::{Cell, RefCell};

    /// The tray's Quit is there before the app is up. It is carried out once it is, without first looking for a window
    /// program that has not been started. Runs again in a process of its own: what it sets is the whole launcher's.
    #[test]
    fn a_quit_asked_while_starting_is_carried_out_once_the_app_is_up() {
        const ALONE: &str = "AGENTMUX_TEST_EARLY_QUIT";
        let dir = tempfile::tempdir().unwrap();
        if std::env::var_os(ALONE).is_none() {
            let test = concat!(module_path!(), "::a_quit_asked_while_starting_is_carried_out_once_the_app_is_up");
            let out = std::process::Command::new(std::env::current_exe().unwrap())
                .args([test.split_once("::").unwrap().1, "--exact", "--nocapture"])
                .env(ALONE, "1")
                .output()
                .unwrap();
            let said = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
            assert!(out.status.success() && said.contains("1 passed"), "{said}");
            return;
        }
        quit_host(dir.path(), "test");
        assert!(quit_requested());
        let runtime = tokio::runtime::Builder::new_current_thread().enable_time().build().unwrap();
        runtime.block_on(async {
            let (events, _) = tokio::sync::broadcast::channel(8);
            let state = Arc::new(Mutex::new(State::default()));
            install(Arc::new(HostPipe::new(events, Arc::clone(&state))), state, dir.path(), "test");
            let stopped = tokio::time::timeout(Duration::from_secs(2), forced()).await;
            assert!(stopped.is_ok(), "the quit was lost");
        });
    }

    #[test]
    fn the_host_is_told_apart_by_version() {
        assert_eq!(host_of(None, "0.60.5"), Host::Missing);
        assert_eq!(host_of(Some("0.60.5"), "0.60.5"), Host::Pipe);
        // After a package update this launcher can start a newer host, which refuses the HTTP command.
        assert_eq!(host_of(Some("0.60.6"), "0.60.5"), Host::Pipe);
        assert_eq!(host_of(Some("0.60.1"), "0.60.5"), Host::Pipe);
        assert_eq!(host_of(Some("0.60.0"), "0.60.5"), Host::Http);
        assert_eq!(host_of(Some(""), "0.60.5"), Host::Http);
    }

    #[test]
    fn a_host_that_has_not_registered_yet_is_waited_for_a_few_seconds_only() {
        assert_eq!(next(Host::Missing, Duration::ZERO, None, false), Next::Wait);
        assert_eq!(next(Host::Missing, SETTLE - POLL, None, false), Next::Wait);
        assert!(matches!(next(Host::Missing, SETTLE, None, false), Next::Force(_)));
    }

    #[test]
    fn the_request_goes_the_way_the_host_takes_it() {
        assert_eq!(next(Host::Pipe, Duration::ZERO, None, false), Next::Send(Host::Pipe));
        assert_eq!(next(Host::Http, Duration::ZERO, None, false), Next::Send(Host::Http));
    }

    #[test]
    fn a_refusing_pipe_is_retried_for_a_few_seconds_then_the_launcher_stops_the_app() {
        assert_eq!(next(Host::Pipe, Duration::from_secs(1), None, true), Next::Send(Host::Pipe));
        assert!(matches!(next(Host::Pipe, SETTLE, None, true), Next::Force(_)));
    }

    #[test]
    fn a_host_asked_to_quit_has_a_while_to_exit() {
        let at = Duration::from_secs(2);
        assert_eq!(next(Host::Pipe, at + EXIT_WAIT - POLL, Some(at), false), Next::Wait);
        assert!(matches!(next(Host::Pipe, at + EXIT_WAIT, Some(at), false), Next::Force(_)));
    }

    /// Runs `drive` on a clock that only counts, with `host_at` the time the host registers.
    fn run(host_at: Option<Duration>, pipe_ok: bool) -> (Result<(), &'static str>, Duration, Vec<Host>) {
        let clock = Cell::new(Duration::ZERO);
        let sends = RefCell::new(Vec::new());
        let result = drive(
            || match host_at {
                Some(t) if clock.get() >= t => Host::Pipe,
                _ => Host::Missing,
            },
            |via| {
                sends.borrow_mut().push(via);
                pipe_ok
            },
            |d| clock.set(clock.get() + d),
            |_| {},
        );
        (result, clock.get(), sends.into_inner())
    }

    /// No host at all: the quit is not left waiting for one, it stops the app from the launcher.
    #[test]
    fn a_missing_host_ends_in_the_launcher_stopping_the_app_within_seconds() {
        let (result, took, sends) = run(None, true);
        assert!(result.is_err());
        assert!(took <= SETTLE + POLL, "took {took:?}");
        assert!(sends.is_empty());
    }

    /// A host whose pipe takes the request but which never exits: the old code reported success.
    #[test]
    fn a_hung_host_that_takes_the_request_and_never_exits_is_stopped_by_the_launcher() {
        let (result, took, sends) = run(Some(Duration::ZERO), true);
        assert!(result.is_err());
        assert_eq!(sends, vec![Host::Pipe], "asked once");
        assert!(took >= EXIT_WAIT && took <= EXIT_WAIT + 2 * POLL, "took {took:?}");
    }

    #[test]
    fn a_host_whose_pipe_refuses_is_stopped_by_the_launcher() {
        let (result, took, sends) = run(Some(Duration::ZERO), false);
        assert!(result.is_err());
        assert!(sends.len() > 1, "retried");
        assert!(took <= SETTLE + POLL, "took {took:?}");
    }

    #[test]
    fn a_second_confirmation_joins_the_quit_under_way() {
        let flag = AtomicBool::new(false);
        assert!(begin(&flag), "the first one carries it out");
        assert!(!begin(&flag), "the second one does not start another loop");
    }

    #[test]
    fn a_host_that_registers_late_is_still_asked() {
        let (result, _, sends) = run(Some(Duration::from_secs(3)), true);
        assert!(result.is_err(), "this fake host never exits");
        assert_eq!(sends, vec![Host::Pipe]);
    }

    #[tokio::test]
    async fn a_last_window_report_that_arrives_just_after_the_exit_is_a_finish() {
        use std::sync::atomic::AtomicUsize;
        let polls = AtomicUsize::new(0);
        let listed = || {
            let n = polls.fetch_add(1, Ordering::SeqCst);
            async move { n < 3 } // still listed for three looks, then the report is processed
        };
        let finished = settled(listed, || false, Duration::from_millis(5), Duration::from_secs(5)).await;
        assert!(finished);
    }

    #[tokio::test]
    async fn windows_that_stay_listed_are_a_vanish_once_the_wait_is_over() {
        let started = std::time::Instant::now();
        let finished = settled(|| async { true }, || false, Duration::from_millis(5), Duration::from_millis(60)).await;
        assert!(!finished);
        assert!(started.elapsed() >= Duration::from_millis(60), "the wait was not skipped");
    }

    #[tokio::test]
    async fn a_requested_quit_or_no_windows_is_judged_at_once() {
        let started = std::time::Instant::now();
        assert!(settled(|| async { true }, || true, Duration::from_secs(5), Duration::from_secs(5)).await);
        assert!(settled(|| async { false }, || false, Duration::from_secs(5), Duration::from_secs(5)).await);
        assert!(started.elapsed() < Duration::from_secs(1));
    }

    fn listed(state: &mut State, label: &str, kind: agentmux_common::ipc::WindowKind) {
        state.windows.insert(
            label.into(),
            crate::state::WindowMirror {
                label: label.into(),
                kind,
                parent_label: None,
                opened_at: String::new(),
                opened_at_ms: 0,
                hwnd: None,
                visible: true,
                iconic: false,
                last_rect: None,
                last_foreground_at_ms: None,
                foregrounded_since_open: true,
                hidden_since_open_emitted: false,
                hidden_since_open_deferred: false,
                off_monitor_drift_emitted: false,
                corrective_window_move_emitted: false,
            },
        );
    }

    /// Main window closed with a pane open: a finished host, so no restart. A host that dies with both open: not
    /// finished, so it is restarted (and the pane is still listed, to come back).
    #[test]
    fn only_a_window_that_keeps_the_app_open_makes_an_exit_a_vanish() {
        use agentmux_common::ipc::WindowKind;
        let mut state = State::default();
        listed(&mut state, "floating-1", WindowKind::FloatingPane);
        assert!(!still_open(&state), "a floating pane alone");
        listed(&mut state, "main", WindowKind::FullInstance);
        assert!(still_open(&state), "a crash with the main window and a pane open");
        state.host_closed_last_window = true;
        assert!(!still_open(&state), "the host said it closed its last window");
    }

    #[test]
    fn only_the_host_asks_for_a_quit_and_only_with_quit_app() {
        assert!(host_asks_to_quit(Some(ClientKind::Host), &Command::QuitApp));
        assert!(!host_asks_to_quit(Some(ClientKind::Srv), &Command::QuitApp));
        assert!(!host_asks_to_quit(None, &Command::QuitApp), "not before it has registered");
        assert!(!host_asks_to_quit(Some(ClientKind::Host), &Command::Goodbye));
    }

    #[test]
    fn a_minimized_window_does_not_keep_a_closed_app_from_finishing() {
        assert!(!any_shown([]), "no window listed");
        assert!(!any_shown([true]), "the only window left is minimized: the person closed the last one shown");
        assert!(!any_shown([true, true]));
        assert!(any_shown([true, false]), "a window that is shown is still open");
        assert!(any_shown([false]));
    }

    #[test]
    fn an_exit_nobody_asked_for_with_windows_still_open_is_a_vanish() {
        assert!(vanished(false, true), "no quit asked, a window still listed");
        assert!(!vanished(false, false), "the last window was closed: the host finished");
        assert!(!vanished(true, true), "a quit was asked for: the host did as it was told");
        assert!(!vanished(true, false));
    }

    #[test]
    fn a_host_that_has_exited_does_not_count_as_running() {
        use crate::state::ProcessRecord;
        let mut st = State::default();
        let rec = |state| ProcessRecord { pid: 1, kind: ClientKind::Host, state, spawned_at: String::new(), version: "1.0.0".into() };
        st.processes.insert(1, rec(ProcessState::Exited { code: 0 }));
        assert_eq!(running_host_version(&st), None);
        st.processes.insert(2, ProcessRecord { pid: 2, version: "1.2.3".into(), ..rec(ProcessState::Running) });
        assert_eq!(running_host_version(&st).as_deref(), Some("1.2.3"));
    }
}
