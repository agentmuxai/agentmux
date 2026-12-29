// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The real program, on macOS and Linux: when an agent's CLI goes in the middle of a call it waits for, the call's command
//! ends; every other command goes on (`cli_watch.rs`).
//!
//! The CLI is a shell script here. It is written down as srv writes one down, waits until it is, and then starts the wrapper
//! as the CLI does: as its shell prefix, with the record its hook left.

#![cfg(unix)]

// This binary must hold this checkout's code (`agentmux_common::checkout`).
agentmux_common::checkout_guard!();

#[allow(dead_code)]
mod own_files;

use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use agentmux_common::agent_roots::{self, AgentRoots, Root};
use agentmux_common::process::process_start_time;
use agentmux_common::time::now_ms_u64;

/// How long a test waits for something that should come soon. A busy machine starts programs late.
const PATIENCE: Duration = Duration::from_secs(20);
/// A command that was to be ended has ended this long after its CLI went, also one that is asked first and doesn't listen.
const ENDED_BY_THEN: Duration = Duration::from_secs(6);
/// Longer than any test runs.
const LONG: Option<u64> = Some(300_000);

/// What the CLI starts for the call: the wrapper itself.
const DIRECTLY: &str = "\"$WRAPPER\" \"$SCRIPT\"";
/// Or a shell that is slow to start and stays above the wrapper.
const THROUGH_A_SLOW_SHELL: &str = "sh -c 'sleep 3; \"$WRAPPER\" \"$SCRIPT\"; :'";

/// Leaves a beat about ten times a second until the file `stop` is there, or for a minute.
const BEATS: &str = "i=0; while [ $i -lt 600 ] && [ ! -e stop ]; do echo $i >> beats; echo \"line $i\"; i=$((i+1)); sleep 0.1; done";

struct Call {
    dir: PathBuf,
    cli: Child,
}

/// How the agent made the call.
#[derive(Clone, Copy)]
struct Made {
    in_background: bool,
    waited_for_ms: Option<u64>,
    /// Each of these agents makes the call at once; `None` is the main conversation.
    by: &'static [Option<&'static str>],
}

const WAITED_FOR: Made = Made { in_background: false, waited_for_ms: LONG, by: &[None] };

impl Call {
    /// Starts a CLI that makes the call and then does `then`. `written_down` is what srv wrote down of the CLI.
    fn start(name: &str, made: Made, command: &str, how: &str, then: &str, written_down: impl Fn(Root) -> Root) -> Self {
        let dir = agentmux_common::home::name_a_temp_one_for_tests().join("ends-with-its-agent").join(name);
        let _ = std::fs::remove_dir_all(&dir);
        let calls = dir.join("calls");
        std::fs::create_dir_all(calls.join(name)).unwrap();
        for (nth, agent) in made.by.iter().enumerate() {
            let record = serde_json::json!({
                "tool_use_id": format!("toolu_{nth}"),
                "command": command,
                "agent_id": agent,
                "run_in_background": made.in_background,
                "waited_for_ms": made.waited_for_ms,
                "created_ms": now_ms_u64(),
            });
            std::fs::write(calls.join(name).join(format!("{nth}.json")), record.to_string()).unwrap();
        }
        let cli = Command::new("sh")
            .arg("-c")
            .arg(format!("while [ ! -e \"$AGENTMUX_AGENT_ROOTS_FILE\" ]; do sleep 0.02; done; {how} > out 2>&1 < /dev/null & {then}"))
            .envs(own_files::vars())
            .env_remove("AGENTMUX_LOCAL_URL")
            .env("AGENTMUX_BASHWRAP_CALLS_DIR", &calls)
            .env("AGENTMUX_BASHWRAP_LOG_FILE", dir.join("log"))
            .env("AGENTMUX_BASHWRAP_CWD_STATE_FILE", dir.join("last.cwd"))
            .env("CLAUDE_CODE_SESSION_ID", name)
            .env(agent_roots::FILE_ENV, agent_roots::path(&dir))
            .env("WRAPPER", env!("CARGO_BIN_EXE_agentmux-bashwrap"))
            .env("SCRIPT", format!("true && eval '{}' < /dev/null", command.replace('\'', "'\"'\"'")))
            .current_dir(&dir)
            .stdin(Stdio::null())
            .spawn()
            .unwrap();
        let root = Root { pid: cli.id(), start: process_start_time(cli.id()).unwrap() };
        agent_roots::write(&dir, &AgentRoots { srv_pid: 1, cgroup: None, roots: vec![written_down(root)] }).unwrap();
        Self { dir, cli }
    }

    fn beats(&self) -> usize {
        std::fs::read_to_string(self.dir.join("beats")).unwrap_or_default().lines().count()
    }

    fn log(&self) -> String {
        std::fs::read_to_string(self.dir.join("log")).unwrap_or_default()
    }

    /// Waits until the command runs, and until the wrapper looks for the CLI when it is to do that.
    fn runs(&self, looks_for_the_cli: bool) {
        let looks = || self.log().contains("the command ends if the agent goes");
        assert!(within(PATIENCE, || self.beats() >= 3 && (looks() || !looks_for_the_cli)), "the call didn't start: {}", self.log());
        if !looks_for_the_cli {
            // Long enough for it to have begun, if it did.
            std::thread::sleep(Duration::from_secs(1));
            assert!(!looks(), "the wrapper looks for the CLI of a call that is to be left alone");
        }
    }

    /// Ends the CLI alone, as a stop does when nothing of it reaches the command.
    fn stop_the_cli(&mut self) {
        self.cli.kill().unwrap();
        self.cli_ended();
    }

    /// Waits for the CLI's end. Until then it still has its pid.
    fn cli_ended(&mut self) {
        self.cli.wait().unwrap();
    }

    /// No beat comes any more.
    fn command_ends(&self) {
        let went = Instant::now();
        let mut before = self.beats();
        loop {
            std::thread::sleep(Duration::from_secs(1));
            let now = self.beats();
            if now == before {
                return;
            }
            before = now;
            assert!(went.elapsed() < ENDED_BY_THEN, "the command goes on without its agent, which waited for it: {}", self.log());
        }
    }

    /// Beats still come when a command that was to be ended would have ended.
    fn command_goes_on(&self) {
        std::thread::sleep(ENDED_BY_THEN);
        let before = self.beats();
        assert!(within(PATIENCE, || self.beats() >= before + 3), "the command ended with its agent: {}", self.log());
    }
}

impl Drop for Call {
    fn drop(&mut self) {
        let _ = std::fs::write(self.dir.join("stop"), "");
        let _ = self.cli.kill();
        let _ = self.cli.wait();
    }
}

fn within(limit: Duration, done: impl Fn() -> bool) -> bool {
    let asked = Instant::now();
    while asked.elapsed() < limit {
        if done() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    false
}

fn has(file: &Path, words: &str) -> bool {
    std::fs::read_to_string(file).unwrap_or_default().contains(words)
}

#[test]
fn a_command_the_agent_waits_for_ends_with_it() {
    let mut call = Call::start("waited-for", WAITED_FOR, BEATS, DIRECTLY, "wait", |cli| cli);
    call.runs(true);
    call.stop_the_cli();
    call.command_ends();
    assert!(within(PATIENCE, || has(&call.dir.join("out"), "line 0")), "what the command had printed is lost: {}", call.log());
}

#[test]
fn also_one_with_a_shell_between_the_agent_and_the_wrapper() {
    let mut call = Call::start("shell-between", WAITED_FOR, BEATS, THROUGH_A_SLOW_SHELL, "wait", |cli| cli);
    call.runs(true);
    call.stop_the_cli();
    call.command_ends();
}

/// Where the CLI has no shell prefix, the hook puts the wrapper into the command and tells it how long the agent waits.
fn as_the_hook_rewrites(command: &str, waits: &str) -> String {
    use base64::Engine as _;
    let command = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(command);
    format!("sh -c '\"$WRAPPER\" exec --tool-id=toolu_rewritten --b64-cmd={command} {waits}; :'")
}

#[test]
fn also_one_the_hook_rewrote() {
    let how = as_the_hook_rewrites(BEATS, "--waited-for-ms=300000");
    let mut call = Call::start("rewritten", WAITED_FOR, BEATS, &how, "wait", |cli| cli);
    call.runs(true);
    call.stop_the_cli();
    call.command_ends();
}

#[test]
fn a_rewritten_call_in_the_background_goes_on() {
    let how = as_the_hook_rewrites(BEATS, "--waited-for-ms=300000 --declared-background");
    let mut call = Call::start("rewritten-background", WAITED_FOR, BEATS, &how, "wait", |cli| cli);
    call.runs(false);
    call.stop_the_cli();
    call.command_goes_on();
}

#[test]
fn the_command_is_asked_first_and_can_clean_up() {
    let command = format!("trap \"echo bye > said; exit\" TERM; {BEATS}");
    let mut call = Call::start("asked-first", WAITED_FOR, &command, DIRECTLY, "wait", |cli| cli);
    call.runs(true);
    call.stop_the_cli();
    call.command_ends();
    assert!(has(&call.dir.join("said"), "bye"), "the command was not asked before it was ended: {}", call.log());
}

/// The shell has nothing to clean up and would be gone at once, and its terminal with it. Nor does it go on to what comes next.
#[test]
fn a_program_the_shell_started_can_clean_up_too() {
    let command = format!("sh -c 'trap \"sleep 1; echo bye > said; exit\" TERM; {BEATS}'; echo next > went-on");
    let mut call = Call::start("child-asked-first", WAITED_FOR, &command, DIRECTLY, "wait", |cli| cli);
    call.runs(true);
    call.stop_the_cli();
    call.command_ends();
    assert!(within(ENDED_BY_THEN, || has(&call.dir.join("said"), "bye")), "the program was cut off while it cleaned up: {}", call.log());
    assert!(!call.dir.join("went-on").exists(), "the command went on to its next step");
}

/// What such a command prints goes through a `tee` of the wrapper's. Were that asked to end too, the trap would end at its
/// first word, though not every time.
#[test]
fn a_command_that_prints_to_a_file_can_clean_up_too() {
    let command = format!("sh -c 'trap \"echo bye; touch cleaned-up; exit\" TERM; {BEATS}' > printed");
    let names = ["to-a-file-1", "to-a-file-2", "to-a-file-3", "to-a-file-4", "to-a-file-5", "to-a-file-6"];
    let mut calls = names.map(|name| Call::start(name, WAITED_FOR, &command, DIRECTLY, "wait", |cli| cli));
    for call in &mut calls {
        call.runs(true);
        assert!(within(PATIENCE, || has(&call.dir.join("printed"), "line 0")), "nothing was printed: {}", call.log());
        call.stop_the_cli();
    }
    for call in &calls {
        call.command_ends();
        assert!(within(ENDED_BY_THEN, || call.dir.join("cleaned-up").exists()), "the clean-up was cut off: {}", call.log());
        assert!(within(ENDED_BY_THEN, || has(&call.dir.join("printed"), "bye")), "its last words are lost: {}", call.log());
        assert!(within(PATIENCE, || has(&call.dir.join("out"), "bye")), "the agent isn't told of them: {}", call.log());
    }
}

/// The wrapper tells srv of the call before it starts the command, and here srv doesn't answer. Who looked for the CLI only
/// then would not find it.
#[test]
fn a_command_ends_too_when_its_agent_went_before_it_began() {
    let srv = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let how = format!("AGENTMUX_AUTH_KEY=made-up AGENTMUX_LOCAL_URL=http://{} {DIRECTLY}", srv.local_addr().unwrap());
    let mut call = Call::start("went-early", WAITED_FOR, BEATS, &how, "wait", |cli| cli);
    let _asked = srv.accept().unwrap();
    within(Duration::from_secs(2), || call.log().contains("the command ends if the agent goes"));
    assert_eq!(call.beats(), 0, "the command began before srv was told");
    call.stop_the_cli();
    let ended = || call.log().contains("the agent went while it waited");
    assert!(within(PATIENCE, ended), "the command goes on without its agent: {}", call.log());
    call.command_ends();
}

/// `timeout` gives its program a process group of its own. So does a shell's job control, which every system has.
#[test]
fn a_program_in_a_process_group_of_its_own_can_clean_up_and_ends() {
    let command = format!("set -m; sh -c 'trap \"sleep 1; echo bye > said; exit\" TERM; {BEATS}' & wait");
    let mut call = Call::start("own-group", WAITED_FOR, &command, DIRECTLY, "wait", |cli| cli);
    call.runs(true);
    call.stop_the_cli();
    call.command_ends();
    assert!(within(ENDED_BY_THEN, || has(&call.dir.join("said"), "bye")), "the program was not asked first: {}", call.log());
}

/// The shell is held while the program below it still runs. That must not outlast the wrapper, whatever ends it. This shell
/// handles the end of its terminal, so on macOS that alone doesn't wake it.
#[test]
fn a_held_shell_is_let_go_when_the_wrapper_is_ended() {
    let command = format!("trap : HUP; echo $$ $PPID > pids; sh -c 'trap \"\" TERM HUP; {BEATS}'");
    let mut call = Call::start("wrapper-ended", WAITED_FOR, &command, DIRECTLY, "wait", |cli| cli);
    call.runs(true);
    let pids = std::fs::read_to_string(call.dir.join("pids")).unwrap();
    let (shell, wrapper) = pids.trim().split_once(' ').unwrap();
    let state = || {
        let said = Command::new("ps").args(["-o", "stat=", "-p", shell]).output().unwrap().stdout;
        String::from_utf8_lossy(&said).trim().to_string()
    };
    call.stop_the_cli();
    assert!(within(PATIENCE, || state().starts_with('T')), "the shell was not held: {}", call.log());
    assert!(Command::new("kill").args(["-9", wrapper]).status().unwrap().success());
    assert!(within(PATIENCE, || !state().starts_with('T')), "a stopped shell is left behind: {}", state());
}

/// Such a CLI is not the one srv wrote down, and its calls are none of the outer agent's.
#[test]
fn a_cli_that_the_command_starts_is_not_told_of_srvs_file() {
    let command = format!("echo \"[${}]\" > told; {BEATS}", agent_roots::FILE_ENV);
    let call = Call::start("told", WAITED_FOR, &command, DIRECTLY, "wait", |cli| cli);
    call.runs(true);
    assert_eq!(std::fs::read_to_string(call.dir.join("told")).unwrap().trim(), "[]");
}

#[test]
fn a_command_that_does_not_listen_ends_all_the_same() {
    let command = format!("trap \"\" TERM HUP; {BEATS}");
    let mut call = Call::start("does-not-listen", WAITED_FOR, &command, DIRECTLY, "wait", |cli| cli);
    call.runs(true);
    call.stop_the_cli();
    call.command_ends();
}

#[test]
fn a_call_in_the_background_goes_on() {
    let made = Made { in_background: true, ..WAITED_FOR };
    let mut call = Call::start("background", made, BEATS, DIRECTLY, "wait", |cli| cli);
    call.runs(false);
    call.stop_the_cli();
    call.command_goes_on();
}

#[test]
fn a_call_goes_on_when_nobody_knows_how_long_the_agent_waits() {
    let made = Made { waited_for_ms: None, ..WAITED_FOR };
    let mut call = Call::start("unknown-wait", made, BEATS, DIRECTLY, "wait", |cli| cli);
    call.runs(false);
    call.stop_the_cli();
    call.command_goes_on();
}

/// Another agent runs the same command at that moment and may wait for another time.
#[test]
fn a_call_that_could_be_another_agents_goes_on() {
    let made = Made { by: &[None, Some("another-agent")], ..WAITED_FOR };
    let mut call = Call::start("whose", made, BEATS, DIRECTLY, "wait", |cli| cli);
    call.runs(false);
    call.stop_the_cli();
    call.command_goes_on();
}

/// The pid srv wrote down is another process by now: nothing is known of this CLI.
#[test]
fn a_call_goes_on_when_its_cli_is_not_the_one_written_down() {
    let other = |cli: Root| Root { start: cli.start + 1, ..cli };
    let mut call = Call::start("another-cli", WAITED_FOR, BEATS, DIRECTLY, "wait", other);
    call.runs(false);
    call.stop_the_cli();
    call.command_goes_on();
}

/// The turn is over, its long call was moved to the background, and the CLI ends by itself.
#[test]
fn a_cli_that_ends_after_its_turn_ends_nothing() {
    let made = Made { waited_for_ms: Some(3_000), ..WAITED_FOR };
    let mut call = Call::start("after-the-turn", made, BEATS, DIRECTLY, "sleep 5; exit 0", |cli| cli);
    call.cli_ended();
    assert!(within(PATIENCE, || call.beats() >= 3), "the call didn't start: {}", call.log());
    call.command_goes_on();
}

/// The CLI goes at the very moment it stops waiting. Its clock runs from when it has started the call's process, and the
/// wrapper comes three seconds later, so a wrapper that went by its own start would still take the call for a waited-for one.
#[test]
fn a_call_the_agent_has_just_let_go_goes_on() {
    let made = Made { waited_for_ms: Some(10_000), ..WAITED_FOR };
    let mut call = Call::start("just-let-go", made, BEATS, THROUGH_A_SLOW_SHELL, "sleep 10; kill -9 $$", |cli| cli);
    call.runs(true);
    call.cli_ended();
    call.command_goes_on();
}
