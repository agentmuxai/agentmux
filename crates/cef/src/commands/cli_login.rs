// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// CLI provider-login subsystem for the CEF host — spawning `<cli> auth login`
// (or equivalent) child processes over plain pipes or a PTY, capturing the
// OAuth URL, delivering a pasted code back to the child's stdin, and
// reaping/cancelling the login. Split out of platform.rs (which keeps the
// small system-info IPC getters and file/URL/editor utilities) because this
// cluster is a self-contained subsystem with its own state fields
// (`AppState::cli_login_*`) and its own dedicated test modules.

use agentmux_common::login_pty::{
    extract_auth_url, strip_terminal_codes, DsrRespondingReader, DSR_CURSOR_POSITION_REPLY, LOGIN_PTY_COLS,
};
#[cfg(windows)]
use agentmux_common::win32::NoWindow;
use std::sync::Arc;

use crate::state::AppState;

/// Stdin handle for an in-progress CLI login, regardless of whether
/// it was spawned via plain pipes or via a PTY. `set_provider_auth`
/// writes the OAuth code / pasted token here.
pub enum CliLoginStdin {
    /// Plain pipe — `tokio::process::Command` with `Stdio::piped()`.
    /// AsyncWrite via tokio. Used by Codex, Gemini, Copilot, Kimi —
    /// anything that doesn't require a TTY for its auth subcommand.
    Pipe(tokio::process::ChildStdin),
    /// PTY writer — `portable_pty` master writer. Sync `std::io::Write`.
    /// Used by providers whose auth subcommand needs an interactive TTY:
    /// Claude (`claude auth login` exits ~5s early when spawned
    /// terminal-less) and OpenClaw (`openclaw models auth login` bails on
    /// `isatty()==0`).
    Pty(Box<dyn std::io::Write + Send>),
}

impl CliLoginStdin {
    /// Write a line (terminated with `\n`) to the child's stdin. Used
    /// by `set_provider_auth` to deliver an OAuth code.
    pub async fn write_line(&mut self, line: &str) -> std::io::Result<()> {
        let payload = format!("{}\n", line);
        match self {
            CliLoginStdin::Pipe(s) => {
                use tokio::io::AsyncWriteExt;
                s.write_all(payload.as_bytes()).await?;
                s.flush().await?;
                Ok(())
            }
            CliLoginStdin::Pty(w) => {
                use std::io::Write;
                // portable_pty's master writer is sync. Run it via
                // `block_in_place` so the brief sync write doesn't
                // starve the tokio reactor on the current worker
                // thread if the PTY input buffer is full.
                tokio::task::block_in_place(|| {
                    w.write_all(payload.as_bytes())?;
                    w.flush()
                })
            }
        }
    }
}

/// Hard cap on how long a login CLI may sit at its paste prompt before the
/// reaper kills it. Slightly longer than the frontend's 5-minute auth poll so
/// the frontend (which also reaps on completion/cancel) wins normal cases;
/// this is the backstop for a login whose frontend driver vanished (e.g. the
/// pane was closed without its cleanup firing).
const LOGIN_REAP_TIMEOUT_SECS: u64 = 6 * 60;

/// Cap on how long run_cli_login_pty blocks waiting for a scrapeable OAuth
/// URL before giving up and returning auth_url=None. Bounds every provider
/// that plausibly prints a URL — Codex/Gemini/OpenClaw, and since
/// SPEC_INAPP_CLAUDE_OAUTH_LOGIN_2026_08_03.md §3.2 Claude as well: the
/// pinned CLI (2.1.198+) prints the full authorize URL
/// (`https://claude.com/cai/oauth/authorize?…`) under this PTY spawn,
/// verified by live probes on 2026-08-03, so catalog.ts's
/// headlessLoginUrlUnsupported flag was dropped for Claude and tier 1
/// reaches this function again. An OLDER Claude CLI (≤2.1.183 behavior,
/// which prints nothing) simply times out here — that's the frontend's
/// behavior-gate: auth_url=None makes runProviderLogin fall through to
/// tiers 2/3 exactly as before, with no CLI version check anywhere.
///
/// Left at 15s, NOT shortened as a "safety margin": reagent P1 on PR #2300
/// caught an earlier attempt to cut this to 5s, which would have killed
/// valid in-progress OpenClaw logins (they can take close to the full 15s
/// to print their URL) and forced an unnecessary terminal fallback.
const URL_CAPTURE_TIMEOUT_SECS: u64 = 15;

/// Spawn a CLI auth login flow.
pub async fn run_cli_login(
    state: Arc<AppState>,
    args: &serde_json::Value,
) -> Result<serde_json::Value, String> {
    let cli_path = args
        .get("cli_path")
        .or_else(|| args.get("cliPath"))
        .and_then(|v| v.as_str())
        .ok_or_else(|| "Missing cli_path".to_string())?
        .to_string();

    let login_args: Vec<String> = args
        .get("login_args")
        .or_else(|| args.get("loginArgs"))
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|v| v.as_str().map(|s| s.to_string()))
                .collect()
        })
        .unwrap_or_default();

    let auth_env: std::collections::HashMap<String, String> = args
        .get("auth_env")
        .or_else(|| args.get("authEnv"))
        .and_then(|v| v.as_object())
        .map(|obj| {
            obj.iter()
                .filter_map(|(k, v)| v.as_str().map(|s| (k.clone(), s.to_string())))
                .collect()
        })
        .unwrap_or_default();

    // `requires_tty` (passed by the frontend from the provider config)
    // selects the PTY-spawn branch below. Providers like OpenClaw
    // strictly require an interactive TTY for their auth subcommand —
    // plain piped stdio causes the CLI to exit with
    // "requires an interactive TTY" before printing the OAuth URL.
    let requires_tty = args
        .get("requires_tty")
        .or_else(|| args.get("requiresTty"))
        .and_then(|v| v.as_bool())
        .unwrap_or(false);

    // Which key in `auth_env` holds the provider's isolated config dir —
    // "CLAUDE_CONFIG_DIR" for Claude, "OPENCLAW_HOME" for OpenClaw (the
    // only other requiresLoginTty/awaitTier1Completion provider today),
    // catalog.ts's per-provider `authConfigDirEnvVar`. reagent P1 on
    // PR #2410: capture_cred_baseline previously hardcoded
    // "CLAUDE_CONFIG_DIR", silently no-op'ing the credential-freshness
    // guard for OpenClaw (auth_env has no such key, so the baseline
    // capture always returned None → credential_changed always true —
    // exactly the false-positive-on-reconnect bug this guard exists to
    // close, just for a different provider). Falls back to
    // "CLAUDE_CONFIG_DIR" if omitted, for any caller not yet updated.
    let auth_config_dir_env_var = args
        .get("auth_config_dir_env_var")
        .or_else(|| args.get("authConfigDirEnvVar"))
        .and_then(|v| v.as_str())
        .unwrap_or("CLAUDE_CONFIG_DIR")
        .to_string();

    // §4 instrumentation (SPEC_HOST_CLI_LOGIN_CAPTURE): snapshot the
    // auth-precedence env keys the child will see. A stray ANTHROPIC_API_KEY
    // (precedence #3) overrides subscription OAuth (#6) and, if it belongs to a
    // disabled/expired org, yields the "loggedIn but 401" symptom we're chasing.
    // "override" = passed explicitly in auth_env; "inherited" = present in the
    // host process env the child inherits; "absent" = neither. NAMES/STATES
    // ONLY — values are never logged.
    {
        let source = |k: &str| -> &'static str {
            if auth_env.contains_key(k) {
                "override"
            } else if std::env::var(k).is_ok() {
                "inherited"
            } else {
                "absent"
            }
        };
        tracing::info!(
            target: "login_pty",
            cli = %cli_path,
            requires_tty,
            anthropic_api_key = source("ANTHROPIC_API_KEY"),
            anthropic_auth_token = source("ANTHROPIC_AUTH_TOKEN"),
            claude_code_oauth_token = source("CLAUDE_CODE_OAUTH_TOKEN"),
            "run_cli_login: auth-env precedence snapshot"
        );
    }

    // Supersede any in-progress login so we never accumulate orphaned
    // `auth login` children (one per attempt — the confirmed leak). cancel_cli_login
    // kills both transports (pipe oneshot + PTY kill-by-PID) and is idempotent —
    // a no-op when nothing is in flight. We then bump the generation so this
    // attempt's reaper can tell itself apart from the one we just superseded.
    let _ = cancel_cli_login(&state);
    let generation = state
        .cli_login_generation
        .fetch_add(1, std::sync::atomic::Ordering::SeqCst)
        + 1;

    // Capture the credential-freshness baseline BEFORE either spawn path
    // launches its child — see cli_login_cred_baseline's own doc comment.
    // Single call site: run_cli_login_pty is only ever reached from here.
    *state.cli_login_cred_baseline.lock() = capture_cred_baseline(&auth_env, &auth_config_dir_env_var);

    if requires_tty {
        return run_cli_login_pty(state, cli_path, login_args, auth_env, generation).await;
    }

    let mut cmd = make_cli_cmd(&cli_path);
    cmd.args(&login_args)
        .envs(&auth_env)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());

    #[cfg(windows)]
    {
        cmd.no_window(); // CREATE_NO_WINDOW
    }

    let mut child = cmd
        .spawn()
        .map_err(|e| format!("failed to spawn {cli_path}: {e}"))?;

    tracing::info!(cli = %cli_path, "run_cli_login: spawned (pipes), browser should open");

    // Store the stdin handle so set_provider_auth can deliver the OAuth code.
    {
        let mut stored_stdin = state.cli_login_stdin.lock();
        *stored_stdin = child.stdin.take().map(CliLoginStdin::Pipe);
    }
    state
        .cli_login_active
        .store(true, std::sync::atomic::Ordering::SeqCst);

    // Capture the OAuth URL from stdout/stderr (the CLI prints it within a few
    // hundred ms). CRITICAL: the readers must SURVIVE this capture and keep
    // draining for the child's whole lifetime (see the drain tasks below).
    //
    // The original code dropped these readers right after the URL was found.
    // That closes the read end of the CLI's stdout pipe; the CLI's next write —
    // its `Paste code here >` prompt — then hits a broken pipe and the Node
    // process EPIPE-exits (cleanly, exit 0) within seconds, BEFORE the user can
    // paste the code. That is the login hang: by the time the user finishes
    // browser auth the CLI is already gone, so the pasted code has nothing to
    // be delivered to. (Verified by reproducing the CLI with stdout → a file,
    // where it stays alive at the prompt.)
    use tokio::io::AsyncBufReadExt;
    let mut stdout_lines = child
        .stdout
        .take()
        .map(|s| tokio::io::BufReader::new(s).lines());
    let mut stderr_lines = child
        .stderr
        .take()
        .map(|s| tokio::io::BufReader::new(s).lines());

    let auth_url: Option<String> = tokio::time::timeout(
        std::time::Duration::from_secs(2),
        async {
            let mut count = 0usize;
            if let Some(lines) = stdout_lines.as_mut() {
                while let Ok(Some(line)) = lines.next_line().await {
                    if let Some(url) = extract_auth_url(&line) {
                        return Some(url);
                    }
                    count += 1;
                    if count > 20 { break; }
                }
            }
            if let Some(lines) = stderr_lines.as_mut() {
                while let Ok(Some(line)) = lines.next_line().await {
                    if let Some(url) = extract_auth_url(&line) {
                        return Some(url);
                    }
                    count += 1;
                    if count > 40 { break; }
                }
            }
            None
        },
    )
    .await
    .ok()
    .flatten();

    if let Some(ref url) = auth_url {
        tracing::info!(url = %redact_url_query(url), "run_cli_login: captured auth URL");
    } else {
        tracing::warn!("run_cli_login: no auth URL captured within 2s");
    }

    // Keep draining stdout+stderr for the rest of the child's life so the CLI
    // can write its `Paste code here >` prompt (and any progress) without
    // hitting a closed pipe and EPIPE-exiting. The drain tasks own the readers
    // and end at EOF when the CLI finally exits. This is the fix for the login
    // hang described above — without it the CLI dies seconds after printing the
    // URL, before the user can paste the code.
    if let Some(mut lines) = stdout_lines {
        tokio::spawn(async move { while let Ok(Some(_)) = lines.next_line().await {} });
    }
    if let Some(mut lines) = stderr_lines {
        tokio::spawn(async move { while let Ok(Some(_)) = lines.next_line().await {} });
    }

    let (cancel_tx, cancel_rx) = tokio::sync::oneshot::channel::<()>();
    {
        let mut stored = state.cli_login_cancel.lock();
        *stored = Some(cancel_tx);
    }

    let state_for_cleanup = state.clone();
    tokio::spawn(async move {
        tokio::select! {
            result = child.wait() => {
                match result {
                    Ok(status) => tracing::info!(
                        exit_code = ?status.code(),
                        "run_cli_login: child exited"
                    ),
                    Err(e) => tracing::warn!(
                        error = %e,
                        "run_cli_login: child wait error"
                    ),
                }
            }
            _ = cancel_rx => {
                tracing::info!("run_cli_login: cancel signal received, killing child");
                let _ = child.kill().await;
            }
            _ = tokio::time::sleep(std::time::Duration::from_secs(LOGIN_REAP_TIMEOUT_SECS)) => {
                tracing::warn!("run_cli_login: login timed out, killing child");
                let _ = child.kill().await;
            }
        }
        // Clear the stored stdin handle once the process is done — but only if a
        // newer login hasn't superseded us and repopulated the slot.
        if state_for_cleanup
            .cli_login_generation
            .load(std::sync::atomic::Ordering::SeqCst)
            == generation
        {
            *state_for_cleanup.cli_login_stdin.lock() = None;
            state_for_cleanup
                .cli_login_active
                .store(false, std::sync::atomic::Ordering::SeqCst);
        }
    });

    Ok(serde_json::json!({ "auth_url": auth_url }))
}

/// Minimal wait/kill surface over the two login-child representations:
/// portable_pty's boxed Child on Windows (ConPTY path) and std's Child on
/// Unix (hand-rolled openpty spawn — see `spawn_login_pty_unix` for why).
/// Lets `run_cli_login_pty` keep one shared reaper for both.
trait LoginChildWait: Send {
    fn try_exit_code(&mut self) -> std::io::Result<Option<i64>>;
    fn kill_child(&mut self) -> std::io::Result<()>;
    fn wait_child(&mut self);
}

#[cfg(windows)]
impl LoginChildWait for Box<dyn portable_pty::Child + Send + Sync> {
    fn try_exit_code(&mut self) -> std::io::Result<Option<i64>> {
        Ok(self.try_wait()?.map(|status| status.exit_code() as i64))
    }
    fn kill_child(&mut self) -> std::io::Result<()> {
        self.kill()
    }
    fn wait_child(&mut self) {
        let _ = self.wait();
    }
}

#[cfg(unix)]
impl LoginChildWait for std::process::Child {
    fn try_exit_code(&mut self) -> std::io::Result<Option<i64>> {
        Ok(self
            .try_wait()?
            .map(|status| status.code().map(i64::from).unwrap_or(-1)))
    }
    fn kill_child(&mut self) -> std::io::Result<()> {
        self.kill()
    }
    fn wait_child(&mut self) {
        let _ = self.wait();
    }
}

/// Mark every fd ≥ 3 close-on-exec, using only `fcntl` (async-signal-safe,
/// and — unlike `close` — NOT interposed by libcef). Called from a forked
/// child's `pre_exec`, so it must not allocate or take locks.
///
/// Why mark-CLOEXEC instead of closing outright:
///   1. It never calls the `close` symbol, so Chromium's fd-ownership guard
///      (the whole bug this file fixes) can't fire.
///   2. std's internal exec-error reporting pipe is itself an fd ≥ 3 and is
///      already CLOEXEC. Re-marking it CLOEXEC is a no-op that KEEPS it open
///      until `execve` succeeds — so a failed exec still writes its errno
///      back and `Command::spawn()` returns the real error. Closing that fd
///      outright (the old fallback) made a failed exec look like `Ok(child)`
///      that immediately exits, masking the cause.
///   3. Every inherited fd is neutralized (no host sockets/pipes leak into
///      the exec'd CLI), including on kernels without `close_range`.
///
/// Upper bound: the soft RLIMIT_NOFILE, capped so the loop stays bounded if
/// the limit is huge (this host's is 1048576). `getrlimit` is
/// async-signal-safe; `sysconf` is avoided for that reason.
#[cfg(unix)]
unsafe fn mark_fds_cloexec_from_3() {
    let mut rl: libc::rlimit = std::mem::zeroed();
    let max_fd: libc::c_int = if libc::getrlimit(libc::RLIMIT_NOFILE, &mut rl) == 0 {
        // rlim_cur is (highest fd)+1; cap to keep the fallback loop bounded.
        (rl.rlim_cur.min(65536) as libc::c_int).max(3)
    } else {
        4096
    };
    let mut fd: libc::c_int = 3;
    while fd < max_fd {
        let flags = libc::fcntl(fd, libc::F_GETFD);
        if flags >= 0 && (flags & libc::FD_CLOEXEC) == 0 {
            libc::fcntl(fd, libc::F_SETFD, flags | libc::FD_CLOEXEC);
        }
        fd += 1;
    }
}

/// Spawn the login CLI on a fresh PTY WITHOUT portable_pty's spawn path.
///
/// Why not `pair.slave.spawn_command()`: portable_pty's `pre_exec` calls
/// `close_random_fds()`, which invokes the libc `close()` symbol on every
/// fd ≥ 3 in the forked child. In this host, `close()` resolves to
/// libcef.so's interposed close (Chromium's fd-ownership guard,
/// base/files/scoped_file_linux.cc — libcef exports a strong `close`
/// symbol). The guard hits a ScopedFD-owned fd and IMMEDIATE_CRASHes the
/// child before exec — "Crashing due to FD ownership violation" in the
/// [login-pty] capture, for ANY spawned program and CLI version. Diagnosed
/// live 2026-07-16 by spawning /bin/sh through this path and observing the
/// identical crash stack (same addresses across runs = pre-exec child
/// running the host image, not the CLI). Supersedes the Bun-crash theory
/// in SPEC_HOST_CLI_LOGIN_CAPTURE §2. agentmux-srv never hit this because
/// it doesn't link libcef.
///
/// This variant performs fd hygiene with the raw close_range(2) syscall
/// (invisible to symbol interposition) and otherwise mirrors portable_pty:
/// signal reset, setsid, TIOCSCTTY, stdio on the slave.
#[cfg(unix)]
fn spawn_login_pty_unix(
    cli_path: &str,
    login_args: &[String],
    auth_env: &std::collections::HashMap<String, String>,
) -> Result<(std::process::Child, std::fs::File), String> {
    use std::os::fd::FromRawFd;
    use std::os::unix::process::CommandExt;

    let mut master_fd: libc::c_int = -1;
    let mut slave_fd: libc::c_int = -1;
    let mut ws: libc::winsize = unsafe { std::mem::zeroed() };
    ws.ws_row = 24;
    // Wide enough that the CLI's own line-wrapping never wraps the OAuth URL
    // (`LOGIN_PTY_COLS` says why).
    ws.ws_col = LOGIN_PTY_COLS;
    let rc = unsafe {
        libc::openpty(
            &mut master_fd,
            &mut slave_fd,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            // `&mut` coerces to both platform bindings: Apple libc declares
            // `winp: *mut winsize`, Linux `*const winsize`. A plain `&ws`
            // only satisfies Linux — breaking macOS builds, which CI never
            // compiles (no macOS runner).
            &mut ws,
        )
    };
    if rc != 0 {
        return Err(format!(
            "openpty for {cli_path}: {}",
            std::io::Error::last_os_error()
        ));
    }
    // Wrap immediately so the fds can't leak on an early return. Parent-side
    // drops go through the interposed close() too, but the guard only fires
    // for fds Chromium registered as owned — these are ours.
    let master = unsafe { std::fs::File::from_raw_fd(master_fd) };
    let slave = unsafe { std::fs::File::from_raw_fd(slave_fd) };

    let stdin = slave.try_clone().map_err(|e| format!("dup pty slave: {e}"))?;
    let stdout = slave.try_clone().map_err(|e| format!("dup pty slave: {e}"))?;

    let mut cmd = std::process::Command::new(cli_path);
    cmd.args(login_args);
    for (k, v) in auth_env {
        cmd.env(k, v);
    }
    if let Ok(cwd) = std::env::current_dir() {
        cmd.current_dir(cwd);
    }
    cmd.stdin(std::process::Stdio::from(stdin))
        .stdout(std::process::Stdio::from(stdout))
        .stderr(std::process::Stdio::from(slave));

    unsafe {
        cmd.pre_exec(|| {
            // Forked child of a Chromium-linked host: nothing in here may
            // call the libc `close` symbol (see fn doc). Raw syscalls only.
            // std has already dup2'd the pty slave onto fds 0/1/2.

            // Default-reset signal dispositions + mask (mirrors
            // portable_pty; the host runs Chromium's custom handlers).
            for signo in [
                libc::SIGCHLD,
                libc::SIGHUP,
                libc::SIGINT,
                libc::SIGQUIT,
                libc::SIGTERM,
                libc::SIGALRM,
            ] {
                libc::signal(signo, libc::SIG_DFL);
            }
            let empty: libc::sigset_t = std::mem::zeroed();
            libc::sigprocmask(libc::SIG_SETMASK, &empty, std::ptr::null_mut());

            if libc::setsid() == -1 {
                return Err(std::io::Error::last_os_error());
            }
            // Adopt the slave (on fd 0) as the controlling terminal.
            if libc::ioctl(0, libc::TIOCSCTTY as _, 0) == -1 {
                return Err(std::io::Error::last_os_error());
            }

            // fd hygiene WITHOUT the `close` symbol. Both paths only ever
            // MARK fds close-on-exec — they never close in-process, so
            // Chromium's guard can't fire and std's exec-error pipe survives
            // to report a failed exec (see mark_fds_cloexec_from_3).
            #[cfg(target_os = "linux")]
            {
                const CLOSE_RANGE_CLOEXEC: libc::c_uint = 4;
                // Fast path (kernel 5.11+): one syscall marks the whole
                // fd ≥ 3 range CLOEXEC.
                if libc::syscall(
                    libc::SYS_close_range,
                    3 as libc::c_uint,
                    libc::c_uint::MAX,
                    CLOSE_RANGE_CLOEXEC,
                ) == -1
                {
                    // close_range absent (pre-5.9, ENOSYS) or CLOEXEC flag
                    // unsupported (5.9–5.10, EINVAL): fall back to the fcntl
                    // marker — same CLOEXEC semantics, no fd left leaked, no
                    // outright close of std's exec-error pipe.
                    mark_fds_cloexec_from_3();
                }
            }
            #[cfg(not(target_os = "linux"))]
            {
                // macOS/BSD: no close_range(2). Chromium's close guard is
                // Linux-only, but we still want clean fd inheritance.
                mark_fds_cloexec_from_3();
            }
            Ok(())
        });
    }

    let child = cmd
        .spawn()
        .map_err(|e| format!("PTY spawn of {cli_path}: {e}"))?;
    // The parent's slave copies were consumed by Stdio and closed by
    // spawn(); only the master remains, so EOF on it tracks child exit.
    Ok((child, master))
}

/// PTY-backed variant of run_cli_login. Used for providers whose auth
/// subcommand requires an interactive TTY: Claude (`claude auth login`
/// exits cleanly ~5s after printing the URL when spawned terminal-less)
/// and OpenClaw (`openclaw models auth login --provider <id>` exits
/// immediately with "requires an interactive TTY" when stdin is a pipe).
///
/// Same return shape as run_cli_login: `{ auth_url: <url or null> }`.
/// Writes the master writer into `state.cli_login_stdin` so
/// `set_provider_auth` can deliver an OAuth code if the CLI prompts
/// for one.
///
/// Spawn is platform-split:
///   - Windows: portable_pty/ConPTY. CRITICAL lifetime contract: the
///     PtyPair (master + slave) MUST stay alive across child.wait(). Same
///     hazard pattern agentmux-bashwrap navigates. The blocking wait task
///     takes ownership of the pair so the destructor runs after the reap.
///   - Unix: `spawn_login_pty_unix` — portable_pty's spawn is UNUSABLE in
///     this host because its pre-exec fd cleanup trips libcef's interposed
///     close() and crashes the child before exec (see that fn's doc).

/// Production `on_query` callback: writes [`DSR_CURSOR_POSITION_REPLY`]
/// through `state.cli_login_stdin`. Separated from `DsrRespondingReader`
/// itself (see its doc comment) purely so the reader's byte-scanning
/// logic stays unit-testable without a real `AppState`.
fn reply_to_dsr_via_cli_login_stdin(state: &Arc<AppState>) {
    tracing::debug!(
        target: "login_pty",
        "[login-pty] answering cursor-position query (ESC[6n) — see issue #2429"
    );
    if let Some(CliLoginStdin::Pty(w)) = state.cli_login_stdin.lock().as_mut() {
        let _ = w.write_all(DSR_CURSOR_POSITION_REPLY);
        let _ = w.flush();
    }
}

async fn run_cli_login_pty(
    state: Arc<AppState>,
    cli_path: String,
    login_args: Vec<String>,
    auth_env: std::collections::HashMap<String, String>,
    generation: u64,
) -> Result<serde_json::Value, String> {
    // §5.1: capture the isolated CLAUDE_CONFIG_DIR so the reaper can report
    // whether `setup-token` wrote `.credentials.json` there on completion — that
    // decides whether the agent is auto-authed via the dir (no env-persist needed)
    // or we must persist the captured CLAUDE_CODE_OAUTH_TOKEN into the spawn env.
    let cred_check_dir = auth_env.get("CLAUDE_CONFIG_DIR").cloned();
    // A device-code login prints a code after the URL, and the page needs it.
    let wants_device_code = login_args.iter().any(|a| a == "--device-auth");

    #[cfg(windows)]
    let (child, child_pid, reader, writer, keepalive) = {
        use portable_pty::{native_pty_system, CommandBuilder, PtySize};

        let pty_system = native_pty_system();
        let pair = pty_system
            .openpty(PtySize {
                rows: 24,
                // Wide enough that the CLI's own line-wrapping never wraps
                // the OAuth URL (`LOGIN_PTY_COLS` says why).
                cols: LOGIN_PTY_COLS,
                pixel_width: 0,
                pixel_height: 0,
            })
            .map_err(|e| format!("openpty for {cli_path}: {e}"))?;

        // Resolve past the `.cmd`/`.bat` npm shim before spawning under the
        // PTY — CommandBuilder on the raw shim path forces Windows through
        // `cmd.exe /c`, which hangs indefinitely under a real ConPTY (no
        // output, target config dir never created, confirmed live). Every
        // other spawn site in this codebase already resolves through this;
        // this was the one PTY-specific gap.
        //
        // `None` means the shim didn't match either known npm shape — fail
        // fast instead of falling back to `cmd.exe /C`, which hangs just as
        // indefinitely under this real ConPTY as the raw shim path did
        // (that's the exact bug this resolves; silently reintroducing it
        // for an unrecognized shim shape would just move the 15s timeout
        // somewhere less visible).
        let (spawn_program, spawn_prefix_args) = agentmux_common::resolve_cli_spawn_target(&cli_path)
            .ok_or_else(|| format!("could not resolve .cmd/.bat shim for spawn: {cli_path}"))?;
        let mut cmd = CommandBuilder::new(&spawn_program);
        for a in &spawn_prefix_args {
            cmd.arg(a);
        }
        for a in &login_args {
            cmd.arg(a);
        }
        for (k, v) in &auth_env {
            cmd.env(k, v);
        }
        if let Ok(cwd) = std::env::current_dir() {
            cmd.cwd(cwd);
        }

        let child = pair
            .slave
            .spawn_command(cmd)
            .map_err(|e| format!("PTY spawn of {cli_path}: {e}"))?;
        let child_pid = child.process_id();

        let reader = pair
            .master
            .try_clone_reader()
            .map_err(|e| format!("PTY try_clone_reader: {e}"))?;
        let writer = pair
            .master
            .take_writer()
            .map_err(|e| format!("PTY take_writer: {e}"))?;
        (child, child_pid, reader, writer, pair)
    };

    #[cfg(unix)]
    let (child, child_pid, reader, writer, keepalive) = {
        let (child, master) = spawn_login_pty_unix(&cli_path, &login_args, &auth_env)?;
        let child_pid = Some(child.id());
        let reader: Box<dyn std::io::Read + Send> = Box::new(
            master
                .try_clone()
                .map_err(|e| format!("PTY clone reader: {e}"))?,
        );
        let writer: Box<dyn std::io::Write + Send> = Box::new(
            master
                .try_clone()
                .map_err(|e| format!("PTY clone writer: {e}"))?,
        );
        // `master` doubles as the keep-alive: it must outlive the reap so
        // the reader doesn't see a dead pty before the child is waited.
        (child, child_pid, reader, writer, master)
    };

    // Store the child PID before moving the child into the wait
    // task — cancel_cli_login needs it to kill the subprocess
    // platform-side, since aborting the spawn_blocking wait does not
    // propagate to the child.
    if let Some(pid) = child_pid {
        *state.cli_login_pty_pid.lock() = Some(pid);
    }

    tracing::info!(cli = %cli_path, pid = ?child_pid, "run_cli_login: spawned (PTY), waiting for OAuth URL");

    // Store the PTY writer so set_provider_auth can deliver an OAuth
    // code via stdin (some flows prompt the user to paste a code).
    {
        let mut stored = state.cli_login_stdin.lock();
        *stored = Some(CliLoginStdin::Pty(writer));
    }
    state
        .cli_login_active
        .store(true, std::sync::atomic::Ordering::SeqCst);

    // Synchronously read from the master in a blocking task, scanning
    // each line for an OAuth URL. portable_pty's reader is sync.
    // The URL_CAPTURE_TIMEOUT_SECS cap is enforced async-side via
    // tokio::time::timeout —
    // BufRead::read_line itself blocks indefinitely without per-read
    // timeout support, so a child that pauses before its first line
    // (or sits at a prompt with no newline) would wedge `url_rx.await`
    // without it. When the timeout fires we return auth_url=None to
    // the frontend and let the wait task below reap the child whenever
    // it finishes naturally.
    let (url_tx, url_rx) = tokio::sync::oneshot::channel::<Option<String>>();
    let (code_tx, code_rx) = tokio::sync::oneshot::channel::<Option<String>>();
    let (code_tx, code_rx) = if wants_device_code { (Some(code_tx), Some(code_rx)) } else { (None, None) };
    let state_for_dsr = state.clone();
    tokio::task::spawn_blocking(move || {
        use std::io::BufRead;
        // See DsrRespondingReader's doc comment / issue #2429: without
        // this, a child that probes cursor position on startup (Claude
        // Code does) hangs forever before printing anything, and
        // read_line below would never even see the query bytes (they
        // carry no trailing newline) to know to respond.
        let reader = DsrRespondingReader::new(reader, || reply_to_dsr_via_cli_login_stdin(&state_for_dsr));
        let mut reader = std::io::BufReader::new(reader);
        // Wrap the oneshot in an Option so we send the URL exactly once and then
        // keep reading. We LOG every line from the first byte AND scan for an
        // OAuth URL until one is found — the CLI's `Paste code here >` prompt
        // and, crucially, its response to the code delivered via
        // set_provider_auth (success vs. an "invalid code" / error). Draining
        // also keeps the CLI from blocking on a full PTY output buffer.
        let mut url_tx = Some(url_tx);
        // Device-code logins only: the prompt before the code was seen, then the code itself is sent once.
        let mut code_tx = code_tx;
        let mut awaiting_code = false;
        let mut line = String::new();
        loop {
            line.clear();
            match reader.read_line(&mut line) {
                Ok(0) => break, // EOF
                Ok(_) => {
                    // Log EVERY PTY line from the first byte (§4 of
                    // SPEC_HOST_CLI_LOGIN_CAPTURE). Before this, lines were only
                    // logged AFTER a URL was captured, so a login that never
                    // printed a URL (Claude Code v2.1.x — the URL is clipboard-
                    // on-`c`, not a stdout line) was a black box: we couldn't
                    // tell capture-miss from no-browser from a silent exit.
                    let t = line.trim_end();
                    if !t.trim().is_empty() {
                        // SECURITY: `claude setup-token` (§5.1) prints a live
                        // CLAUDE_CODE_OAUTH_TOKEN (`sk-ant-oat…`) to stdout — never
                        // write it to the host log. redact_secrets masks it while
                        // preserving the surrounding shape so we can still read the
                        // output format from the capture. redact_url_queries_in_line
                        // similarly masks any authorize URL's query (state/
                        // code_challenge — SPEC_INAPP_CLAUDE_OAUTH_LOGIN_2026_08_03.md
                        // §5) wherever it appears in the line, not just in the
                        // separate "captured auth URL" event below (codex P2 on
                        // PR #2410, second round).
                        // A device code is single-use but is still the sign-in's own: keep it out of the host log.
                        let is_code_line = awaiting_code && device_code_of(t).is_some();
                        tracing::info!(
                            target: "login_pty",
                            "[login-pty] {}",
                            if is_code_line {
                                "<device code>".to_string()
                            } else {
                                redact_url_queries_in_line(&redact_secrets(t))
                            }
                        );
                    }
                    // Device-code logins: the code is on the line after the prompt (a blank line may come between).
                    if code_tx.is_some() {
                        if awaiting_code {
                            if let Some(code) = device_code_of(&line) {
                                if let Some(tx) = code_tx.take() {
                                    let _ = tx.send(Some(code));
                                }
                            }
                        } else if is_device_code_prompt(&line) {
                            awaiting_code = true;
                        }
                    }
                    // §5.1 (SPEC_HOST_CLI_LOGIN_CAPTURE): a CLAUDE_CODE_OAUTH_TOKEN /
                    // `sk-ant-oat…` line is the setup-token headless contract — the
                    // login completed and the token arrived. Log the capture (redacted)
                    // so we can confirm format + completion without leaking the secret.
                    // (Parser/env-persist wiring lands once this confirms the format.)
                    if t.contains("sk-ant-oat") || t.contains("CLAUDE_CODE_OAUTH_TOKEN") {
                        tracing::info!(
                            target: "login_pty",
                            "[login-pty] setup-token output detected ({} chars; token redacted above)",
                            t.len()
                        );
                    }
                    // Capture the OAuth URL for providers that print one —
                    // Codex/Gemini/OpenClaw, and Claude 2.1.198+ (its "If the
                    // browser didn't open, visit: https://claude.com/cai/oauth/
                    // authorize?…" fallback line, sometimes OSC-8-hyperlinked;
                    // SPEC_INAPP_CLAUDE_OAUTH_LOGIN_2026_08_03.md §2).
                    if let Some(tx) = url_tx.take() {
                        if let Some(u) = extract_auth_url(&line) {
                            let _ = tx.send(Some(u));
                        } else {
                            url_tx = Some(tx); // not the URL line yet
                        }
                    }
                }
                Err(e) => {
                    tracing::warn!(error = %e, "run_cli_login_pty: read error");
                    break;
                }
            }
        }
        // EOF/error before a URL was ever seen — unblock the awaiting caller.
        if let Some(tx) = url_tx.take() {
            let _ = tx.send(None);
        }
        if let Some(tx) = code_tx.take() {
            let _ = tx.send(None);
        }
    });

    let auth_url: Option<String> = match tokio::time::timeout(
        std::time::Duration::from_secs(URL_CAPTURE_TIMEOUT_SECS),
        url_rx,
    )
    .await
    {
        Ok(Ok(u)) => u,
        Ok(Err(_)) | Err(_) => None,
    };
    // A device-code login: wait a moment for the code Grok prints after the URL, and put it in the URL.
    let auth_url = match (auth_url, code_rx) {
        (Some(url), Some(rx)) => {
            let wait = std::time::Duration::from_secs(DEVICE_CODE_WAIT_SECS);
            let code = tokio::time::timeout(wait, rx).await.ok().and_then(|r| r.ok()).flatten();
            if code.is_none() {
                tracing::warn!("run_cli_login_pty: no device code seen after the URL; the page will ask for it");
            }
            Some(match code {
                Some(code) => url_with_user_code(&url, &code),
                None => url,
            })
        }
        (url, _) => url,
    };
    if let Some(ref url) = auth_url {
        tracing::info!(url = %redact_url_query(url), "run_cli_login_pty: captured auth URL");
    } else {
        tracing::warn!(
            "run_cli_login_pty: no auth URL captured within {URL_CAPTURE_TIMEOUT_SECS}s"
        );
    }

    // Reap the child in a blocking task. The PtyPair (master + slave)
    // moves into the closure so its destructor runs AFTER child.wait()
    // — necessary for ConPTY on Windows (see
    // docs/retro/2026-05-11-live-log-streaming-wrapper-failures.md §4.2).
    //
    // Cancel handling: `cancel_cli_login` reads `cli_login_pty_pid`
    // and kills the subprocess by PID; once the child dies, this
    // wait task observes the exit and clears the PID slot.
    let state_for_cleanup = state.clone();
    tokio::task::spawn_blocking(move || {
        let mut child = child;
        // Poll for exit with a hard timeout. The previous blocking wait() could
        // only end when the child self-exited, so an abandoned login (user never
        // pastes, or completes OAuth out-of-band) sat at the paste prompt
        // forever — the confirmed process leak.
        let deadline =
            std::time::Instant::now() + std::time::Duration::from_secs(LOGIN_REAP_TIMEOUT_SECS);
        loop {
            match child.try_exit_code() {
                Ok(Some(exit_code)) => {
                    tracing::info!(
                        exit_code,
                        "run_cli_login_pty: child exited"
                    );
                    // §5.1: report whether the login persisted isolated creds. If
                    // this is `true` after a setup-token completion, the agent is
                    // auto-authed via CLAUDE_CONFIG_DIR and no env-persist is needed.
                    if let Some(dir) = &cred_check_dir {
                        let cred = std::path::Path::new(dir).join(".credentials.json");
                        tracing::info!(
                            target: "login_pty",
                            "[login-pty] post-login: {}/.credentials.json exists = {}",
                            dir,
                            cred.exists()
                        );
                    }
                    break;
                }
                Ok(None) => {
                    if std::time::Instant::now() >= deadline {
                        tracing::warn!("run_cli_login_pty: login timed out, killing child");
                        let _ = child.kill_child();
                        child.wait_child();
                        break;
                    }
                    std::thread::sleep(std::time::Duration::from_millis(500));
                }
                Err(e) => {
                    tracing::warn!(error = %e, "run_cli_login_pty: child wait error");
                    break;
                }
            }
        }
        // The pty keep-alive (Windows: the PtyPair — ConPTY lifetime
        // contract; Unix: the master File) drops here, after the child reaps.
        drop(keepalive);
        // Only clear the slots if we still own them — a newer login may have
        // superseded us and repopulated them; clearing would strand the new
        // login's stdin handle (the "stuck login" bug).
        if state_for_cleanup
            .cli_login_generation
            .load(std::sync::atomic::Ordering::SeqCst)
            == generation
        {
            state_for_cleanup
                .cli_login_active
                .store(false, std::sync::atomic::Ordering::SeqCst);
            *state_for_cleanup.cli_login_stdin.lock() = None;
            *state_for_cleanup.cli_login_pty_pid.lock() = None;
        }
    });

    Ok(serde_json::json!({ "auth_url": auth_url }))
}

/// Mask secret tokens before a PTY line is logged. `claude setup-token` (§5.1)
/// prints a live `CLAUDE_CODE_OAUTH_TOKEN` (`sk-ant-oat…`, a ~1-year credential)
/// to stdout; the slice-1 line logging would otherwise write it verbatim to the
/// host log. We keep `sk-ant-` + 4 chars (enough to recognize the output format)
/// and mask the rest of the token run, so the capture stays useful without
/// leaking the credential. ASCII-only token chars → all byte slices are on char
/// boundaries.
fn redact_secrets(line: &str) -> String {
    const PREFIX: &str = "sk-ant-";
    let mut out = String::with_capacity(line.len());
    let mut rest = line;
    while let Some(pos) = rest.find(PREFIX) {
        out.push_str(&rest[..pos]);
        let after = &rest[pos..];
        // Token run = PREFIX followed by [A-Za-z0-9_-]*.
        let tok_end = after
            .char_indices()
            .skip(PREFIX.len())
            .find(|(_, c)| !(c.is_ascii_alphanumeric() || *c == '-' || *c == '_'))
            .map(|(idx, _)| idx)
            .unwrap_or(after.len());
        let token = &after[..tok_end];
        let keep = token.len().min(PREFIX.len() + 4);
        out.push_str(&token[..keep]);
        out.push_str("…REDACTED");
        rest = &after[tok_end..];
    }
    out.push_str(rest);
    out
}

/// Redacts every URL query string found anywhere in a raw log line —
/// unlike `redact_url_query` (which takes a whole URL, used for the
/// already-extracted "captured auth URL" event), this scans arbitrary CLI
/// output for `?` characters and truncates each one's query run at the
/// next whitespace, so it catches the authorize URL wherever it appears
/// in surrounding text (e.g. "Browser didn't open? Use the url below…
/// https://claude.com/…?state=…").
///
/// codex P2 on PR #2410 (second round): `redact_url_query` was only ever
/// applied to the structured "captured auth URL" tracing event — the RAW
/// PTY line logger (`redact_secrets(t)`, a few lines above this file's
/// URL-capture logic) still wrote the full authorize URL, query and all,
/// verbatim to the host log for every line the CLI printed, including the
/// very line the URL was scraped from.
fn redact_url_queries_in_line(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut rest = line;
    while let Some(pos) = rest.find('?') {
        out.push_str(&rest[..=pos]);
        let after = &rest[pos + 1..];
        let end = after.find(char::is_whitespace).unwrap_or(after.len());
        out.push_str("<redacted>");
        rest = &after[end..];
    }
    out.push_str(rest);
    out
}

/// Strips the query string from a captured authorize URL before logging.
/// codex P2 on PR #2410: the query carries `state`/`code_challenge` —
/// SPEC_INAPP_CLAUDE_OAUTH_LOGIN_2026_08_03.md §5 explicitly says never
/// log those. Keeps scheme+host+path (still useful for confirming WHICH
/// provider/endpoint was captured) and appends a marker so a reader knows
/// the query was intentionally dropped, not lost.
fn redact_url_query(url: &str) -> String {
    match url.find('?') {
        Some(idx) => format!("{}?<redacted>", &url[..idx]),
        None => url.to_string(),
    }
}

/// Kill the in-progress CLI login process. Covers both transports:
/// the pipe path uses a oneshot to drop the Tokio Child (kill_on_drop
/// terminates the subprocess); the PTY path uses platform-specific
/// kill-by-PID because the `portable_pty::Child` lives inside a
/// `spawn_blocking` task that doesn't react to outer-task abort.
pub fn cancel_cli_login(state: &Arc<AppState>) -> Result<serde_json::Value, String> {
    // Pipe path.
    let sender = {
        let mut stored = state.cli_login_cancel.lock();
        stored.take()
    };
    if let Some(tx) = sender {
        let _ = tx.send(());
        tracing::info!("cancel_cli_login: pipe-path cancel signal sent");
    }
    // PTY path.
    let pid = {
        let mut stored = state.cli_login_pty_pid.lock();
        stored.take()
    };
    if let Some(pid) = pid {
        if let Err(e) = kill_pid(pid) {
            tracing::warn!(pid, error = %e, "cancel_cli_login: kill_pid failed");
        } else {
            tracing::info!(pid, "cancel_cli_login: PTY child killed");
        }
    }
    Ok(serde_json::Value::Null)
}

/// Reads the provider's config-dir env var (`config_dir_env_var` — e.g.
/// "CLAUDE_CONFIG_DIR", "OPENCLAW_HOME") out of the spawn's `auth_env` and
/// stats its credential file: Codex's `auth.json`, otherwise `.credentials.json`
/// (the PTY reap's post-login existence check's convention). `None` inner value
/// = the file doesn't exist yet (a fresh mint — any later appearance
/// counts as "changed"). Returns `None` entirely when the named env var
/// wasn't passed (nothing to compare against; `get_cli_login_status`
/// treats that as "can't tell, don't block on it").
///
/// reagent P1 on PR #2410: this used to hardcode "CLAUDE_CONFIG_DIR",
/// silently no-op'ing the freshness guard for every OTHER
/// requiresLoginTty/awaitTier1Completion provider (OpenClaw uses
/// OPENCLAW_HOME) — auth_env simply had no matching key, so this always
/// returned None and credential_changed always read true, reopening the
/// exact stale-credential-reconnect false-positive the guard exists to
/// close, just for OpenClaw instead of Claude.
fn capture_cred_baseline(
    auth_env: &std::collections::HashMap<String, String>,
    config_dir_env_var: &str,
) -> Option<(std::path::PathBuf, Option<std::time::SystemTime>)> {
    let dir = auth_env.get(config_dir_env_var)?;
    // Codex and Grok Build keep their sign-in in `auth.json`; Claude and OpenClaw in `.credentials.json`.
    let file = if matches!(config_dir_env_var, "CODEX_HOME" | "GROK_HOME") { "auth.json" } else { ".credentials.json" };
    let path = std::path::Path::new(dir).join(file);
    let mtime = std::fs::metadata(&path).ok().and_then(|m| m.modified().ok());
    Some((path, mtime))
}

/// A device-code login (`--device-auth`) prints its code on the line after one of these prompts
/// (Grok Build, xai-grok-login `prompt_and_poll`).
const DEVICE_CODE_PROMPTS: [&str; 2] = ["Confirm this code in your browser:", "Then enter this code:"];

/// How long the capture waits for the code once it has the URL: Grok prints it a few lines later.
const DEVICE_CODE_WAIT_SECS: u64 = 3;

/// `line` is the prompt that comes before a device code.
fn is_device_code_prompt(line: &str) -> bool {
    let clean = strip_terminal_codes(line).text;
    DEVICE_CODE_PROMPTS.iter().any(|p| clean.contains(p))
}

/// The device code on `line`: capital letters, digits and hyphens, 4 to 32 of them (what Grok accepts from the server).
fn device_code_of(line: &str) -> Option<String> {
    let clean = strip_terminal_codes(line).text;
    let code = clean.trim();
    let shaped = (4..=32).contains(&code.len())
        && code.chars().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '-');
    shaped.then(|| code.to_string())
}

/// The sign-in URL with the code in it when the URL doesn't carry it: the page then opens with the code filled in
/// and nobody has to type one. Grok's own terminal UI does the same when the server sends no pre-filled URL.
fn url_with_user_code(url: &str, code: &str) -> String {
    if url.contains("user_code=") || url.contains(code) {
        return url.to_string();
    }
    let sep = if url.contains('?') { '&' } else { '?' };
    format!("{url}{sep}user_code={code}")
}

/// Report whether a CLI login child is still in flight.
///
/// `active` is derived from `cli_login_active`, which both spawn transports
/// (pipe and PTY) set at spawn and whose reaper task clears on child exit /
/// cancel / reap-timeout — generation-guarded, so a superseding login that
/// repopulated the slot correctly reads as active. Deliberately NOT derived
/// from `cli_login_stdin`'s presence: `set_provider_auth` `.take()`s that
/// slot the instant a pasted code is delivered (single-use), but the child
/// keeps running afterward while it exchanges the code — reading the stdin
/// slot here reported `active: false` the moment a code was pasted, which
/// could time out and kill a login that was still genuinely completing
/// (codex P1 on PR #2410).
///
/// Added for the in-app Claude login session
/// (SPEC_INAPP_CLAUDE_OAUTH_LOGIN_2026_08_03.md §3.1): tier-1 completion is
/// "child exited successfully AND credential material exists in the isolated
/// dir". The frontend already probes the credential half via
/// CheckCliAuthCommand against the isolated CLAUDE_CONFIG_DIR; this supplies
/// the child-exit half, which run_cli_login can't return (it responds as
/// soon as the URL is captured, while the child lives on). Without it, a
/// reconnect into an EXISTING account dir would false-positive on the very
/// first credential probe (a present-but-expired token still reports
/// "authenticated" — see force-login.ts's doc comment) and reap the login
/// child before the user ever finished authorizing.
pub fn get_cli_login_status(state: &Arc<AppState>) -> Result<serde_json::Value, String> {
    let active = state
        .cli_login_active
        .load(std::sync::atomic::Ordering::SeqCst);
    // credential_changed: has the credential file's mtime moved (or did it
    // start existing) since the baseline captured right before THIS
    // attempt spawned? `None` baseline (no CLAUDE_CONFIG_DIR was passed)
    // reports `true` — nothing to compare against, so don't block callers
    // that have no way to supply this. See cli_login_cred_baseline's doc
    // comment for why this is required alongside `active` for a caller to
    // trust a completion signal (reagent P1 on PR #2410).
    let credential_changed = match &*state.cli_login_cred_baseline.lock() {
        None => true,
        Some((path, baseline_mtime)) => {
            let current_mtime = std::fs::metadata(path).ok().and_then(|m| m.modified().ok());
            current_mtime != *baseline_mtime
        }
    };
    // codex P2 on PR #2410: without this, a poll that started against
    // generation N can't tell it's been superseded by generation N+1 (a
    // DIFFERENT surface starting a newer login) — it would keep reading
    // the newer child's `active`/`credential_changed` as if they were its
    // own, and its unconditional cancelCliLogin() on timeout would kill
    // that unrelated newer login. Callers capture this on their first read
    // and treat any later mismatch as "no longer mine" rather than
    // "timed out" — see pollForInAppLoginCompletion's own doc comment.
    let generation = state
        .cli_login_generation
        .load(std::sync::atomic::Ordering::SeqCst);
    Ok(serde_json::json!({ "active": active, "credential_changed": credential_changed, "generation": generation }))
}

/// Spawn the CLI login command in a NEW visible console window so the OS can
/// open a browser (the piped/PTY paths used by `run_cli_login` are headless
/// and block the browser from launching — confirmed for Claude v2.1.x).
///
/// Fire-and-forget: returns immediately; the frontend polls the CLI's own
/// auth-check command (`pollForCliAuthReady`) against the isolated config dir
/// the login was pointed at, and registers the account once it reports
/// authenticated. It previously polled `seed_provider_auth_from_global`, which
/// copied the credential in from the user's personal `~/.claude` — removed
/// 2026-08-31 (per-channel auth enforcement).
pub fn open_login_terminal(args: &serde_json::Value) -> Result<serde_json::Value, String> {
    let cli_path = args
        .get("cli_path")
        .or_else(|| args.get("cliPath"))
        .and_then(|v| v.as_str())
        .ok_or("open_login_terminal: missing cliPath")?;

    let login_args: Vec<String> = args
        .get("loginArgs")
        .and_then(|v| v.as_array())
        .map(|a| {
            a.iter()
                .filter_map(|v| v.as_str().map(String::from))
                .collect()
        })
        .unwrap_or_default();

    let auth_env: std::collections::HashMap<String, String> = args
        .get("authEnv")
        .and_then(|v| v.as_object())
        .map(|obj| {
            obj.iter()
                .filter_map(|(k, v)| v.as_str().map(|s| (k.clone(), s.to_string())))
                .collect()
        })
        .unwrap_or_default();

    // Quote the CLI path if it contains spaces (cmd.exe /k token split).
    let quoted_cli = if cli_path.contains(' ') {
        format!("\"{}\"", cli_path.replace('"', ""))
    } else {
        cli_path.to_string()
    };
    let cmd_str = if login_args.is_empty() {
        quoted_cli
    } else {
        format!("{} {}", quoted_cli, login_args.join(" "))
    };

    tracing::info!(cmd = %cmd_str, "open_login_terminal: spawning new console");

    // A console window of its own, with real console handles: the CLI's TTY
    // detection, its browser-open call and its "Paste code here" prompt all
    // need them (login_console.rs).
    #[cfg(windows)]
    super::login_console::spawn(&cmd_str, &auth_env)?;

    #[cfg(target_os = "macos")]
    {
        // `open -a Terminal` can't carry env vars or a shell command directly,
        // so write a disposable script and open Terminal.app on that instead.
        // The script self-deletes on exit so repeated logins don't litter tmp.
        //
        // reagent P1 on #2255: the old name (`agentmux-login-{pid}.command`,
        // just the host process's own PID) is CONSTANT for the process's
        // whole lifetime — a second login attempt (a different agent, or a
        // retry) before the first script finishes executing overwrote the
        // same path, so a running/about-to-run shell could execute mixed or
        // wrong content, or the self-delete (`rm -f -- "$0"`) could remove
        // the file out from under a concurrent attempt. A UUID per call
        // makes every attempt's script path unique regardless of timing.
        let script_path = std::env::temp_dir().join(format!(
            "agentmux-login-{}-{}.command",
            std::process::id(),
            uuid::Uuid::new_v4(),
        ));
        let mut script = String::from("#!/bin/sh\n");
        for (k, v) in &auth_env {
            script.push_str(&format!("export {}={}\n", k, agentmux_common::shell_quote::posix_single_quote(v)));
        }
        script.push_str(&format!("{}\nrm -f -- \"$0\"\n", cmd_str));
        // reagent P1 on #2260 (surfaced via this file's inclusion in that
        // PR's diff, but the code — and the fix — belong here): the old
        // `fs::write` then `set_permissions(0o700)` sequence left a TOCTOU
        // window where the pid-named script, containing exported auth_env
        // values, was briefly world-readable in the shared temp dir under a
        // default umask. Setting the mode AT CREATION via OpenOptions closes
        // that window — the file never exists with broader permissions.
        use std::os::unix::fs::OpenOptionsExt;
        use std::io::Write;
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o700)
            .open(&script_path)
            .map_err(|e| format!("open_login_terminal: failed to create launch script: {e}"))?;
        file.write_all(script.as_bytes())
            .map_err(|e| format!("open_login_terminal: failed to write launch script: {e}"))?;
        drop(file);
        std::process::Command::new("open")
            .args(["-a", "Terminal", script_path.to_string_lossy().as_ref()])
            .spawn()
            .map_err(|e| format!("open_login_terminal: spawn failed: {e}"))?;
    }

    #[cfg(target_os = "linux")]
    {
        // No single terminal emulator is guaranteed present; try common ones
        // in order and use whichever spawns successfully. `-e` runs the
        // command and the shell stays open after exit so any CLI error is
        // visible instead of the window vanishing immediately.
        //
        // reagent P2 on #2255: single-instance terminal emulators like
        // gnome-terminal proxy the "open a window" request to an
        // already-running server process via D-Bus — the freshly spawned
        // client process just sends that message and exits, so `.envs()`
        // on THIS Command never reaches the shell the server process
        // actually runs. Embed the env vars as `export` lines in the shell
        // command text itself instead (same approach the macOS branch
        // already uses) — that text is what actually gets relayed to the
        // server-owned shell, regardless of which process env it came from.
        let mut export_prelude = String::new();
        for (k, v) in &auth_env {
            export_prelude.push_str(&format!("export {}='{}'; ", k, v.replace('\'', "'\\''")));
        }
        let sh_cmd = format!(
            "{}{}; echo; echo '[login finished — press Enter to close]'; read _",
            export_prelude, cmd_str,
        );
        let candidates: [(&str, &[&str]); 4] = [
            ("x-terminal-emulator", &["-e", "sh", "-c"]),
            ("gnome-terminal", &["--", "sh", "-c"]),
            ("konsole", &["-e", "sh", "-c"]),
            ("xterm", &["-e", "sh", "-c"]),
        ];
        let mut spawned = false;
        for (bin, prefix_args) in candidates {
            let mut command = std::process::Command::new(bin);
            // Still set .envs() too — harmless for emulators that DON'T
            // proxy via a persistent server (xterm, konsole typically
            // fork a fresh process per invocation and would inherit it),
            // and costs nothing for the ones that ignore it.
            command.args(prefix_args).arg(&sh_cmd).envs(&auth_env);
            if command.spawn().is_ok() {
                spawned = true;
                break;
            }
        }
        if !spawned {
            return Err(
                "open_login_terminal: no terminal emulator found (tried x-terminal-emulator, gnome-terminal, konsole, xterm)"
                    .to_string(),
            );
        }
    }

    Ok(serde_json::json!({ "opened": true }))
}

/// Best-effort kill of a child process by PID — `SIGTERM` on Unix (an
/// aborting subprocess gets a chance to clean up); `taskkill /F /T /PID`
/// on Windows so the whole tree dies (`openclaw models auth login`
/// typically spawns a child that opens the browser). Shared with srv's
/// identical former copy via `agentmux_common::process`.
use agentmux_common::process::kill_pid;

// --- CLI command helpers ---

fn make_cli_cmd(cli_path: &str) -> tokio::process::Command {
    agentmux_common::make_cli_cmd(cli_path)
}

#[cfg(test)]
mod redact_tests {
    use super::redact_secrets;

    #[test]
    fn masks_oauth_token_keeps_prefix() {
        let red = redact_secrets(concat!("CLAUDE_CODE_OAUTH_TOKEN=sk-ant", "-oat01-AbCdEf123456789"));
        assert!(red.starts_with("CLAUDE_CODE_OAUTH_TOKEN=sk-ant-oat0"));
        assert!(red.contains("…REDACTED"));
        assert!(!red.contains("AbCdEf123456789"));
    }

    #[test]
    fn masks_bare_token_and_preserves_surroundings() {
        let red = redact_secrets(concat!("  token: sk-ant", "-api03-SECRETSECRETSECRET done"));
        assert!(!red.contains("SECRETSECRETSECRET"));
        assert!(red.contains("sk-ant-api0")); // prefix + 4 kept
        assert!(red.contains("…REDACTED"));
        assert!(red.contains(" done")); // trailing text preserved
    }

    #[test]
    fn passes_through_non_secret_lines() {
        let s = "Visit https://claude.ai/oauth?code=xyz to continue";
        assert_eq!(redact_secrets(s), s);
    }

    #[test]
    fn masks_multiple_occurrences() {
        let red = redact_secrets("sk-ant-oat01-AAAA and sk-ant-oat01-BBBB");
        assert!(!red.contains("AAAA"));
        assert!(!red.contains("BBBB"));
        assert_eq!(red.matches("…REDACTED").count(), 2);
    }
}

#[cfg(test)]
mod url_capture_timeout_tests {
    use super::URL_CAPTURE_TIMEOUT_SECS;

    // Regression guard: this constant bounds every provider that prints a
    // URL — Codex/Gemini/OpenClaw, and (since
    // SPEC_INAPP_CLAUDE_OAUTH_LOGIN_2026_08_03.md revived tier 1) Claude
    // 2.1.198+ too. It doubles as the frontend's behavior-gate window: an
    // older Claude CLI that prints nothing times out here and
    // runProviderLogin falls back to tiers 2/3. reagent P1 on PR #2300: an
    // earlier attempt to shorten this to 5s "as a safety margin" would have
    // killed valid in-progress OpenClaw logins, which can take close to the
    // full 15s to print their URL. Pinned at a sane, bounded value — not
    // "short" for its own sake — so a future edit can't reintroduce that
    // regression.
    #[test]
    fn is_a_sane_bounded_value_for_providers_that_actually_print_a_url() {
        assert!(URL_CAPTURE_TIMEOUT_SECS > 0);
        assert!(URL_CAPTURE_TIMEOUT_SECS <= 30);
    }
}

#[cfg(test)]
mod redact_url_query_tests {
    use super::redact_url_query;

    // codex P2 on PR #2410: SPEC_INAPP_CLAUDE_OAUTH_LOGIN_2026_08_03.md §5
    // says never log the authorize URL's full query (state/code_challenge).
    #[test]
    fn strips_the_query_string() {
        let url = "https://claude.com/cai/oauth/authorize?code=true&state=abc123&code_challenge=xyz";
        assert_eq!(redact_url_query(url), "https://claude.com/cai/oauth/authorize?<redacted>");
    }

    #[test]
    fn leaves_a_query_less_url_untouched() {
        let url = "https://claude.com/cai/oauth/authorize";
        assert_eq!(redact_url_query(url), url);
    }
}

#[cfg(test)]
mod redact_url_queries_in_line_tests {
    use super::redact_url_queries_in_line;

    // codex P2 on PR #2410 (second round): the raw PTY line logger wrote
    // the authorize URL's full query verbatim — redact_url_query alone
    // never reached it, since it was only applied to the separate
    // "captured auth URL" structured event.
    #[test]
    fn redacts_a_url_query_embedded_in_surrounding_text() {
        let line = "Browser didn't open? Use the url below to sign in (c to copy) https://claude.com/cai/oauth/authorize?code=true&state=abc&code_challenge=xyz";
        let redacted = redact_url_queries_in_line(line);
        assert!(redacted.contains("https://claude.com/cai/oauth/authorize?<redacted>"));
        assert!(!redacted.contains("state=abc"));
        assert!(!redacted.contains("code_challenge=xyz"));
        // The leading text (including its OWN "?") is preserved verbatim.
        assert!(redacted.starts_with("Browser didn't open?<redacted> Use the url"));
    }

    #[test]
    fn leaves_a_line_with_no_query_string_untouched() {
        let line = "Paste code here if prompted >";
        assert_eq!(redact_url_queries_in_line(line), line);
    }

    #[test]
    fn redacts_multiple_query_strings_in_the_same_line() {
        let line = "a?x=1 b?y=2";
        assert_eq!(redact_url_queries_in_line(line), "a?<redacted> b?<redacted>");
    }
}

#[cfg(test)]
mod capture_cred_baseline_tests {
    use super::capture_cred_baseline;
    use std::collections::HashMap;

    #[test]
    fn returns_none_when_no_config_dir_env_var_is_present() {
        let auth_env = HashMap::new();
        assert!(capture_cred_baseline(&auth_env, "CLAUDE_CONFIG_DIR").is_none());
    }

    #[test]
    fn reports_none_mtime_for_a_credential_file_that_does_not_exist_yet() {
        let dir = std::env::temp_dir().join(format!("cli-login-baseline-test-{}", std::process::id()));
        for (var, file) in [("CLAUDE_CONFIG_DIR", ".credentials.json"), ("CODEX_HOME", "auth.json"), ("GROK_HOME", "auth.json")] {
            let env = HashMap::from([(var.to_string(), dir.to_string_lossy().to_string())]);
            let (path, mtime) = capture_cred_baseline(&env, var).expect("config dir was set");
            assert!(path == dir.join(file) && mtime.is_none(), "{var}: {path:?}; fresh mint: no file yet");
        }
    }

    #[test]
    fn reports_a_real_mtime_for_an_existing_credential_file() {
        let dir = std::env::temp_dir().join(format!("cli-login-baseline-test-existing-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let cred_path = dir.join(".credentials.json");
        std::fs::write(&cred_path, "{}").unwrap();

        let mut auth_env = HashMap::new();
        auth_env.insert("CLAUDE_CONFIG_DIR".to_string(), dir.to_string_lossy().to_string());

        let (_, mtime) = capture_cred_baseline(&auth_env, "CLAUDE_CONFIG_DIR").expect("config dir was set");
        assert!(mtime.is_some(), "reconnect: the stale credential's baseline mtime must be captured");

        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn reagent_p1_on_pr_2410_uses_the_providers_own_env_var_not_a_hardcoded_claude_one() {
        // OpenClaw uses OPENCLAW_HOME, not CLAUDE_CONFIG_DIR — before this
        // fix, capture_cred_baseline hardcoded the latter, so this exact
        // auth_env (a real OpenClaw spawn's) always returned None,
        // silently disabling the freshness guard for OpenClaw entirely.
        let dir = std::env::temp_dir().join(format!("cli-login-baseline-test-openclaw-{}", std::process::id()));
        let mut auth_env = HashMap::new();
        auth_env.insert("OPENCLAW_HOME".to_string(), dir.to_string_lossy().to_string());

        assert!(capture_cred_baseline(&auth_env, "CLAUDE_CONFIG_DIR").is_none());
        assert!(capture_cred_baseline(&auth_env, "OPENCLAW_HOME").is_some());
    }
}

#[cfg(all(test, unix))]
mod spawn_login_pty_tests {
    use super::spawn_login_pty_unix;
    use std::collections::HashMap;
    use std::io::{BufRead, BufReader, Read, Write};

    /// Run `script` in `sh` on a login pty and return what it printed and how it exited. After the
    /// script the child waits for a line from us, so its side of the pty stays open until we have
    /// read: macOS throws away output nobody has read when the last slave fd closes, and a child
    /// that printed and exited first lost it whenever the test thread was slow to get to the read.
    fn run_on_pty(script: &str) -> (String, std::process::ExitStatus) {
        let env: HashMap<String, String> = HashMap::new();
        let script = format!("{script}; echo pty-test-done; read _");
        let (mut child, master) =
            spawn_login_pty_unix("/bin/sh", &["-c".to_string(), script], &env).expect("spawn on pty");
        let mut release = master.try_clone().expect("clone master");
        // The reader owns the master until the child is reaped: closing the master first leaves a
        // session leader that is still exiting stuck on macOS.
        let mut reader = BufReader::new(master);
        let mut out = String::new();
        let mut line = String::new();
        while matches!(reader.read_line(&mut line), Ok(n) if n > 0) {
            if line.trim_end() == "pty-test-done" {
                break;
            }
            out.push_str(line.trim_end());
            out.push('\n');
            line.clear();
        }
        let _ = release.write_all(b"\n");
        // Drain to EOF so the child isn't blocked on a full pty buffer, then reap.
        let mut rest = String::new();
        let _ = reader.read_to_string(&mut rest);
        let status = child.wait().expect("wait child");
        (out, status)
    }

    // Exercises the hand-rolled PTY spawn end to end: openpty → pre_exec
    // (signal reset, setsid, TIOCSCTTY, close_range fd hygiene) → exec →
    // read the child's stdout off the master. The unit-test binary does not
    // link libcef, so the interposed-close crash can't reproduce here; what
    // this pins is that the replacement spawn path is itself correct (a
    // regression guard for the openpty/dup/stdio wiring). The live
    // libcef-interposition proof is in the retro.
    #[test]
    fn spawns_program_on_pty_and_captures_stdout() {
        let (out, status) = run_on_pty("echo hello-from-pty");
        assert!(out.contains("hello-from-pty"), "expected child stdout on the pty, got {out:?}");
        assert!(status.success(), "the child should exit 0, got {status:?}");
    }

    // fd hygiene: an inherited, explicitly non-CLOEXEC fd ≥ 3 must NOT be
    // visible in the exec'd child. Proves the pre_exec CLOEXEC marking
    // (close_range on this kernel, fcntl fallback elsewhere) actually
    // neutralizes leaked host fds — the reagent P2 concern that the old
    // outright-close fallback both leaked (ENOSYS) and clobbered std's
    // exec-error pipe. We open a pipe, clear its CLOEXEC flag so it WOULD
    // leak, then assert the child can't see that fd number.
    #[test]
    fn inherited_non_cloexec_fd_does_not_leak_into_child() {
        use std::os::fd::AsRawFd;

        // A pipe read end with CLOEXEC deliberately cleared → without our
        // hygiene it would be inherited across exec.
        let (rd, _wr) = nix_pipe();
        let leaked = rd.as_raw_fd();
        unsafe {
            let flags = libc::fcntl(leaked, libc::F_GETFD);
            assert!(flags >= 0);
            libc::fcntl(leaked, libc::F_SETFD, flags & !libc::FD_CLOEXEC);
        }

        let (out, _) = run_on_pty(&format!("test -e /proc/self/fd/{leaked} && echo LEAKED || echo CLEAN"));
        assert!(
            out.contains("CLEAN") && !out.contains("LEAKED"),
            "fd {leaked} leaked into the child; hygiene failed. child said: {out:?}"
        );
    }

    // Minimal pipe(2) wrapper (avoids pulling nix into the test).
    fn nix_pipe() -> (std::fs::File, std::fs::File) {
        use std::os::fd::FromRawFd;
        let mut fds = [0i32; 2];
        let rc = unsafe { libc::pipe(fds.as_mut_ptr()) };
        assert_eq!(rc, 0, "pipe() failed");
        unsafe {
            (
                std::fs::File::from_raw_fd(fds[0]),
                std::fs::File::from_raw_fd(fds[1]),
            )
        }
    }

    // A child on its own session with the pty as controlling terminal must
    // see a TTY on stdin (proves setsid + TIOCSCTTY took effect — the reason
    // Claude's `auth login` runs its interactive flow instead of bailing).
    #[test]
    fn child_stdin_is_a_tty() {
        let (out, _) = run_on_pty("test -t 0 && echo IS_TTY || echo NO_TTY");
        assert!(out.contains("IS_TTY"), "child stdin should be a tty, got {out:?}");
    }
}

#[cfg(test)]
mod device_code_tests {
    use super::*;

    #[test]
    fn knows_the_two_prompts_grok_prints_before_its_code() {
        assert!(is_device_code_prompt("Confirm this code in your browser:"));
        assert!(is_device_code_prompt("\u{1b}[1mThen enter this code:\u{1b}[0m"));
        assert!(!is_device_code_prompt("Waiting for authorization..."));
    }

    #[test]
    fn reads_a_code_and_nothing_else_as_one() {
        assert_eq!(device_code_of("  ABCD-EFGH  \r\n").as_deref(), Some("ABCD-EFGH"));
        assert_eq!(device_code_of("\u{1b}[1m  WXYZ-1234\u{1b}[0m").as_deref(), Some("WXYZ-1234"));
        for not_a_code in [
            "",
            "   ",
            "abc",
            "Waiting for authorization...",
            "To sign in, open this URL in your browser:",
            "https://auth.x.ai/device",
            "abcd-efgh",
        ] {
            assert_eq!(device_code_of(not_a_code), None, "{not_a_code:?}");
        }
    }

    #[test]
    fn puts_the_code_in_a_url_that_lacks_it() {
        assert_eq!(
            url_with_user_code("https://auth.x.ai/device", "ABCD-EFGH"),
            "https://auth.x.ai/device?user_code=ABCD-EFGH"
        );
        assert_eq!(
            url_with_user_code("https://auth.x.ai/device?client=1", "ABCD-EFGH"),
            "https://auth.x.ai/device?client=1&user_code=ABCD-EFGH"
        );
    }

    #[test]
    fn leaves_a_url_that_already_carries_the_code() {
        for url in [
            "https://auth.x.ai/device?user_code=ABCD-EFGH",
            "https://auth.x.ai/device/ABCD-EFGH",
            "https://auth.x.ai/device?code=ABCD-EFGH",
        ] {
            assert_eq!(url_with_user_code(url, "ABCD-EFGH"), url);
        }
    }
}
