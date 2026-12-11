// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

use tokio::io::{AsyncBufReadExt, AsyncReadExt, BufReader};
use tokio::sync::mpsc;

use super::*;

type Frame = Result<LogOutput, bollard::errors::Error>;

/// A fake Docker: it records what was started and run, and hands out streams the test feeds.
struct FakeExec {
    started: Mutex<Vec<ExecRequest>>,
    shorts: Mutex<Vec<ExecRequest>>,
    /// The test's end of the session: what the agent "prints", and what the client writes to it.
    session: Mutex<Option<(mpsc::UnboundedReceiver<Frame>, tokio::io::DuplexStream)>>,
    exit: Mutex<Option<i64>>,
    oom: Mutex<VecDeque<Option<u64>>>,
    running: AtomicBool,
}

struct TestEnds {
    output: mpsc::UnboundedSender<Frame>,
    agent_stdin: tokio::io::DuplexStream,
}

fn fake(exit: Option<i64>) -> (Arc<FakeExec>, TestEnds) {
    let (tx, rx) = mpsc::unbounded_channel::<Frame>();
    let (client_side, agent_side) = tokio::io::duplex(64 * 1024);
    let api = Arc::new(FakeExec {
        started: Mutex::new(Vec::new()),
        shorts: Mutex::new(Vec::new()),
        session: Mutex::new(Some((rx, client_side))),
        exit: Mutex::new(exit),
        oom: Mutex::new(VecDeque::from([Some(0), Some(0)])),
        running: AtomicBool::new(true),
    });
    (api, TestEnds { output: tx, agent_stdin: agent_side })
}

impl ExecApi for FakeExec {
    fn start(&self, req: ExecRequest) -> BoxFuture<'_, Result<super::super::ExecSession, ContainerError>> {
        self.started.lock().unwrap().push(req);
        let (rx, input) = self.session.lock().unwrap().take().expect("one session per fake");
        Box::pin(async move {
            let output = futures_util::stream::unfold(rx, |mut rx| async move { rx.recv().await.map(|frame| (frame, rx)) });
            Ok(super::super::ExecSession { exec_id: "exec-1".to_string(), input: Box::pin(input), output: Box::pin(output) })
        })
    }

    fn exit_code<'a>(&'a self, _exec_id: &'a str) -> BoxFuture<'a, Result<Option<i64>, ContainerError>> {
        let code = *self.exit.lock().unwrap();
        Box::pin(async move { Ok(code) })
    }

    fn run_short(&self, req: ExecRequest) -> BoxFuture<'_, Result<ShortRun, ContainerError>> {
        self.shorts.lock().unwrap().push(req);
        Box::pin(async move { Ok(ShortRun { exit: Some(0), output: String::new() }) })
    }

    fn oom_kill_count(&self) -> BoxFuture<'_, Option<u64>> {
        let next = self.oom.lock().unwrap().pop_front().flatten();
        Box::pin(async move { next })
    }

    fn is_running(&self) -> BoxFuture<'_, bool> {
        let running = self.running.load(Ordering::SeqCst);
        Box::pin(async move { running })
    }
}

fn spec() -> AcpExecSpec {
    AcpExecSpec {
        argv: vec!["hermes".to_string(), "acp".to_string()],
        env: vec![("HERMES_HOME".to_string(), "/home/agent/.agentmux/acp-home/hermes".to_string())],
        working_dir: "/workspace".to_string(),
    }
}

fn stdout_frame(text: &str) -> Frame {
    Ok(LogOutput::StdOut { message: text.as_bytes().to_vec().into() })
}

fn stderr_frame(text: &str) -> Frame {
    Ok(LogOutput::StdErr { message: text.as_bytes().to_vec().into() })
}

#[tokio::test]
async fn the_session_starts_as_agent_with_a_fixed_argument_vector_and_a_marked_environment() {
    let (api, _ends) = fake(Some(0));
    let launched = launch(api.clone(), spec()).await.unwrap();
    let started = api.started.lock().unwrap();
    assert_eq!(started.len(), 1);
    let req = &started[0];
    assert_eq!(req.user, "agent", "never root, whatever the image says");
    assert!(req.attach_stdin);
    assert_eq!(req.working_dir.as_deref(), Some("/workspace"));
    assert_eq!(&req.argv[..4], ["setsid", "-w", "sh", "-c"]);
    assert_eq!(&req.argv[req.argv.len() - 2..], ["hermes", "acp"], "the harness is the tail, as separate arguments");
    assert!(req.argv.iter().any(|a| a == &pid_file_of(&launched.process.session_id)));
    let marker = req.env.iter().find(|(k, _)| k == SESSION_ENV).expect("the session marker");
    assert_eq!(marker.1, launched.process.session_id);
    assert!(req.env.iter().any(|(k, _)| k == "HERMES_HOME"));
    assert!(req.env.iter().all(|(k, _)| k != "AGENTMUX_AUTH_KEY"), "the instance key is not the channel's to add");
}

#[tokio::test]
async fn stdin_reaches_the_agent_and_output_is_split_into_stdout_and_stderr() {
    let (api, mut ends) = fake(Some(0));
    let mut launched = launch(api, spec()).await.unwrap();
    launched.stdin.write_all(b"{\"jsonrpc\":\"2.0\"}\n").await.unwrap();
    launched.stdin.flush().await.unwrap();
    let mut seen = vec![0u8; 18];
    ends.agent_stdin.read_exact(&mut seen).await.unwrap();
    assert_eq!(seen, b"{\"jsonrpc\":\"2.0\"}\n");

    // A line split across two frames comes out whole; stderr stays on its own pipe.
    ends.output.send(stdout_frame("{\"id\":")).unwrap();
    ends.output.send(stderr_frame("warming up\n")).unwrap();
    ends.output.send(stdout_frame("1}\n")).unwrap();
    drop(ends.output);
    let mut lines = BufReader::new(&mut launched.stdout).lines();
    assert_eq!(lines.next_line().await.unwrap().as_deref(), Some("{\"id\":1}"));
    assert_eq!(lines.next_line().await.unwrap(), None, "end of output is end of file");
    let mut err = String::new();
    launched.stderr.read_to_string(&mut err).await.unwrap();
    assert_eq!(err, "warming up\n");
    assert_eq!(launched.process.wait().await, ChannelExit { code: 0, reason: None });
}

#[tokio::test]
async fn a_clean_exit_has_no_reason_and_a_failing_one_with_a_stopped_container_says_so() {
    let (api, ends) = fake(Some(137));
    api.running.store(false, Ordering::SeqCst);
    let mut launched = launch(api, spec()).await.unwrap();
    drop(ends.output);
    let exit = launched.process.wait().await;
    assert_eq!(exit.code, 137);
    assert_eq!(exit.reason.as_deref(), Some("the container stopped"));
}

#[tokio::test]
async fn an_exit_after_the_kernel_killed_a_process_for_memory_says_so() {
    let (api, ends) = fake(Some(137));
    *api.oom.lock().unwrap() = VecDeque::from([Some(2), Some(3)]);
    let mut launched = launch(api, spec()).await.unwrap();
    drop(ends.output);
    let exit = launched.process.wait().await;
    assert_eq!(exit.reason.as_deref(), Some("the agent ran out of memory"));
}

#[tokio::test(start_paused = true)]
async fn a_broken_connection_is_reported_with_its_text() {
    let (api, ends) = fake(None);
    let mut launched = launch(api, spec()).await.unwrap();
    ends.output.send(Err(bollard::errors::Error::DockerResponseServerError { status_code: 500, message: "boom".to_string() })).unwrap();
    let exit = launched.process.wait().await;
    assert!(exit.reason.unwrap().starts_with("the connection to the container failed"));
}

#[tokio::test]
async fn a_line_over_the_cap_ends_the_session_and_stops_the_process() {
    let (api, ends) = fake(Some(0));
    let mut launched = launch(api.clone(), spec()).await.unwrap();
    // The controller's reader keeps reading, as it does in life.
    let mut stdout = launched.stdout;
    let drain = tokio::spawn(async move {
        let mut sink = vec![0u8; 64 * 1024];
        while stdout.read(&mut sink).await.map(|n| n > 0).unwrap_or(false) {}
    });
    let chunk = "x".repeat(1024 * 1024);
    for _ in 0..9 {
        ends.output.send(stdout_frame(&chunk)).unwrap();
    }
    let exit = launched.process.wait().await;
    assert_eq!(exit.reason.as_deref(), Some("the agent's output was too large"));
    assert!(api.shorts.lock().unwrap().iter().any(|r| r.argv.last().map(String::as_str) == Some("KILL")), "the process was stopped");
    drain.abort();
}

#[tokio::test]
async fn a_stderr_line_over_the_cap_ends_the_session_too() {
    let (api, ends) = fake(Some(0));
    let mut launched = launch(api.clone(), spec()).await.unwrap();
    let mut stderr = launched.stderr;
    let drain = tokio::spawn(async move {
        let mut sink = vec![0u8; 64 * 1024];
        while stderr.read(&mut sink).await.map(|n| n > 0).unwrap_or(false) {}
    });
    let chunk = "e".repeat(1024 * 1024);
    for _ in 0..9 {
        ends.output.send(stderr_frame(&chunk)).unwrap();
    }
    let exit = launched.process.wait().await;
    assert_eq!(exit.reason.as_deref(), Some("the agent's output was too large"));
    assert!(api.shorts.lock().unwrap().iter().any(|r| r.argv.last().map(String::as_str) == Some("KILL")), "the process was stopped");
    drain.abort();
}

#[test]
fn the_launch_script_scopes_its_umask_to_the_pid_file() {
    // The harness must keep the mask it would have had: the umask is inside a subshell, before the `exec`.
    let umask = LAUNCH_SCRIPT.find("umask 077").unwrap();
    let close = LAUNCH_SCRIPT.find(')').unwrap();
    assert!(LAUNCH_SCRIPT.starts_with('(') && umask < close && close < LAUNCH_SCRIPT.find("exec").unwrap());
}

#[tokio::test]
async fn long_output_made_of_short_lines_is_not_a_long_line() {
    let (api, ends) = fake(Some(0));
    let mut launched = launch(api, spec()).await.unwrap();
    let mut stdout = launched.stdout;
    let drain = tokio::spawn(async move {
        let mut total = 0usize;
        let mut sink = vec![0u8; 64 * 1024];
        while let Ok(n) = stdout.read(&mut sink).await {
            if n == 0 {
                break;
            }
            total += n;
        }
        total
    });
    let line = format!("{}\n", "y".repeat(1000));
    for _ in 0..12_000 {
        ends.output.send(stdout_frame(&line)).unwrap();
    }
    drop(ends.output);
    let exit = launched.process.wait().await;
    assert_eq!(exit.reason, None);
    assert!(drain.await.unwrap() > MAX_LINE_BYTES, "more than the cap went through, in lines under it");
}

#[tokio::test(start_paused = true)]
async fn stopping_sends_term_and_returns_when_the_output_ends() {
    let (api, ends) = fake(Some(0));
    let mut launched = launch(api.clone(), spec()).await.unwrap();
    let output = ends.output;
    let ender = tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(500)).await;
        drop(output);
    });
    launched.process.kill().await;
    ender.await.unwrap();
    let shorts = api.shorts.lock().unwrap();
    assert_eq!(shorts.len(), 1, "no KILL when TERM was enough");
    assert_eq!(shorts[0].user, "agent", "the stop exec is not root either");
    assert_eq!(shorts[0].argv.last().map(String::as_str), Some("TERM"));
    assert_eq!(shorts[0].argv[4], pid_file_of(&launched.process.session_id));
    assert_eq!(shorts[0].argv[5], launched.process.session_id);
}

#[tokio::test(start_paused = true)]
async fn a_process_that_ignores_term_is_killed_after_the_grace() {
    let (api, ends) = fake(Some(0));
    let mut launched = launch(api.clone(), spec()).await.unwrap();
    let _keep_open = ends.output;
    launched.process.kill().await;
    let signals: Vec<String> = api.shorts.lock().unwrap().iter().filter_map(|r| r.argv.last().cloned()).collect();
    assert_eq!(signals, ["TERM", "KILL"]);
}

#[tokio::test]
async fn stopping_a_session_that_already_ended_runs_nothing() {
    let (api, ends) = fake(Some(0));
    let mut launched = launch(api.clone(), spec()).await.unwrap();
    drop(ends.output);
    launched.process.wait().await;
    launched.process.kill().await;
    assert!(api.shorts.lock().unwrap().is_empty());
}

#[test]
fn the_stop_script_checks_the_pid_file_before_signalling() {
    // The pid file is in a folder the agent writes: the script reads it as data and checks the process before it signals.
    for needed in ["-gt 1", "ps -o pgid= -o sid=", "/proc/$3/environ", "AGENTMUX_ACP_ID=$4", "kill -s \"$5\" -- \"-$3\""] {
        assert!(STOP_SCRIPT.contains(needed), "the stop script lacks {needed}");
    }
    let argv = stop_argv("/tmp/agentmux-acp/abc.pid", "abc", "TERM");
    assert_eq!(&argv[..3], ["sh", "-c", STOP_SCRIPT]);
    assert_eq!(&argv[4..], ["/tmp/agentmux-acp/abc.pid", "abc", "TERM"]);
}

/// Runs the real stop script against real processes (Linux has `setsid`, `ps` and `/proc`).
#[cfg(target_os = "linux")]
mod stop_script {
    use std::process::{Command, Stdio};

    use super::*;

    fn run_stop(pid_file: &str, id: &str) {
        let status = Command::new("sh").args(["-c", STOP_SCRIPT, "stop", pid_file, id, "TERM"]).status().unwrap();
        assert!(status.success());
    }

    fn start_session(dir: &std::path::Path, id: &str) -> (std::process::Child, String) {
        let pid_file = dir.join(format!("{id}.pid")).to_string_lossy().to_string();
        let child = Command::new("setsid")
            .args(["-w", "sh", "-c", LAUNCH_SCRIPT, "agentmux-acp", &pid_file, "sleep", "30"])
            .env(SESSION_ENV, id)
            .stdin(Stdio::null())
            .spawn()
            .unwrap();
        for _ in 0..100 {
            if std::fs::read_to_string(&pid_file).map(|s| !s.trim().is_empty()).unwrap_or(false) {
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        (child, pid_file)
    }

    #[test]
    fn it_stops_the_session_it_was_started_for() {
        let dir = tempfile::tempdir().unwrap();
        let (mut child, pid_file) = start_session(dir.path(), "sess-a");
        run_stop(&pid_file, "sess-a");
        let status = child.wait().unwrap();
        assert!(!status.success(), "the process was signalled: {status:?}");
    }

    #[test]
    fn a_rewritten_pid_file_signals_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let (mut child, pid_file) = start_session(dir.path(), "sess-b");
        // A pid that is not a session's own: this test's process, then pid 1, then a stranger's id on a real session.
        for pid in [std::process::id().to_string(), "1".to_string(), "0".to_string(), "abc".to_string(), String::new()] {
            std::fs::write(dir.path().join("fake.pid"), &pid).unwrap();
            run_stop(&dir.path().join("fake.pid").to_string_lossy(), "sess-b");
        }
        run_stop(&pid_file, "another-session");
        assert!(child.try_wait().unwrap().is_none(), "the real session was left alone by a wrong id");
        run_stop(&pid_file, "sess-b");
        child.wait().unwrap();
    }
}
