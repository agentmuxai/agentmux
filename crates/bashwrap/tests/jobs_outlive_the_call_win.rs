// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The real program, on Windows: a job a command leaves running goes on after the call, a call that is stopped takes
//! everything with it, and no process of the wrapper's own stays when nothing is left (`hold.rs`).

#![cfg(windows)]

// This binary must hold this checkout's code (`agentmux_common::checkout`).
agentmux_common::checkout_guard!();

#[allow(dead_code)]
mod own_files;

use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::time::{Duration, Instant};

use agentmux_common::background_call::is_marked;
use agentmux_common::call_job::members_of;
use agentmux_common::win32::NoWindow;

/// How long a test waits for something that should come at once. A busy machine starts programs late.
const PATIENCE: Duration = Duration::from_secs(15);
/// A call must end this soon after its command, however long its job goes on and whatever it prints.
const PROMPT: Duration = Duration::from_secs(3);

/// A folder with a job in it: a beat about five times a second until the file `stop` is there, or for a minute.
struct Job {
    dir: PathBuf,
}

impl Job {
    fn new(name: &str) -> Self {
        let dir = agentmux_common::home::name_a_temp_one_for_tests().join("jobs").join(name);
        std::fs::create_dir_all(&dir).unwrap();
        let script = "cd \"$(dirname \"$0\")\"\nfor i in $(seq 1 300); do [ -e stop ] && break; echo $i >> beats; echo \"later $i\"; sleep 0.2; done\n";
        std::fs::write(dir.join("job.sh"), script).unwrap();
        // A script that starts the job itself: the command's own words say nothing about a job.
        std::fs::write(dir.join("start.sh"), format!("nohup bash '{}/job.sh' > /dev/null 2>&1 < /dev/null &\n", posix(&dir))).unwrap();
        Self { dir }
    }

    /// The command that starts the job, with `{d}` for its folder.
    fn command(&self, text: &str) -> String {
        text.replace("{d}", &posix(&self.dir))
    }

    fn beats(&self) -> usize {
        std::fs::read_to_string(self.dir.join("beats")).unwrap_or_default().lines().count()
    }

    /// Whether another beat or two come.
    fn goes_on(&self) -> bool {
        let before = self.beats();
        within(PATIENCE, || self.beats() >= before + 2)
    }

    /// Whether the beats have stopped: none for a whole second.
    fn is_over(&self) -> bool {
        within(PATIENCE, || {
            let before = self.beats();
            std::thread::sleep(Duration::from_secs(1));
            self.beats() == before
        })
    }
}

impl Drop for Job {
    fn drop(&mut self) {
        let _ = std::fs::write(self.dir.join("stop"), "");
    }
}

fn posix(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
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

/// The name of the copy of the wrapper that the test `name` runs, this time: one an earlier run left behind is not counted.
fn program(name: &str) -> String {
    format!("bw-{name}-{}", std::process::id())
}

/// The processes that run now and have the name `program`, by id.
fn pids(program: &str) -> Vec<u32> {
    let is_it = |p: &&agentmux_procstats::ProcInfo| p.name.trim_end_matches(".exe") == program;
    agentmux_procstats::snapshot().expect("list the processes").iter().filter(is_it).map(|p| p.pid).collect()
}

/// How many processes of the wrapper the test `name` started there are.
fn processes(name: &str) -> usize {
    pids(&program(name)).len()
}

/// The wrapper, about to run `command`, with a log file of its own.
fn wrapper(name: &str, command: &str) -> (Command, PathBuf) {
    let b64 = {
        use base64::engine::general_purpose::URL_SAFE_NO_PAD;
        use base64::Engine as _;
        URL_SAFE_NO_PAD.encode(command)
    };
    let dir = agentmux_common::home::name_a_temp_one_for_tests().join("jobs");
    std::fs::create_dir_all(&dir).unwrap();
    let log = dir.join(format!("{name}.log"));
    let program = dir.join(format!("{}.exe", program(name)));
    std::fs::copy(env!("CARGO_BIN_EXE_agentmux-bashwrap"), &program).unwrap();
    let mut cmd = Command::new(program);
    cmd.envs(own_files::vars())
        .env("AGENTMUX_BASHWRAP_LOG_FILE", &log)
        .args(["exec", &format!("--tool-id=test-{name}"), &format!("--b64-cmd={b64}")])
        .stdin(Stdio::null())
        .no_window();
    (cmd, log)
}

/// Runs the call to its end: until the program has exited AND nobody holds its output open any more, as the CLI waits.
fn call(name: &str, command: &str) -> (Output, PathBuf) {
    let (mut cmd, log) = wrapper(name, command);
    let out = cmd.output().expect("run the real agentmux-bashwrap binary");
    (out, log)
}

fn says(log: &Path, words: &str) -> bool {
    std::fs::read_to_string(log).unwrap_or_default().contains(words)
}

const STAYS: &str = "its terminal stays open";
const CLOSES: &str = "nothing the command started is left; closing its terminal";

/// Starts a job in one of the ways, ends the call, and finds the job still running; then ends the job, and the process
/// that kept its terminal goes too.
fn a_job_goes_on(name: &str, start: &str) {
    let job = Job::new(name);
    let (out, log) = call(name, &job.command(&format!("{start}\nsleep 1; date +%s%3N > {{d}}/ended; echo started")));
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_millis() as u64;
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(text.contains("started"), "{name}: {text}");
    let ended: u64 = std::fs::read_to_string(job.dir.join("ended")).unwrap().trim().parse().unwrap();
    println!("{name}: the call ended {} ms after its command", now - ended);
    assert!(now - ended < PROMPT.as_millis() as u64, "{name}: the call waited for its job, {} ms", now - ended);
    assert!(job.goes_on(), "{name}: the job ended with the call, after {} beats", job.beats());
    assert!(says(&log, STAYS) && !says(&log, CLOSES), "{name}");
    assert_eq!(processes(name), 1, "{name}: one process keeps the terminal, however many jobs");
    // Windows no longer knows who started the job. AgentMux asks that process, to count both as one.
    let of_the_call = members_of(pids(&program(name))[0]).expect("what the call started can be asked for");
    assert!(pids("bash").iter().any(|bash| of_the_call.contains(bash)), "{name}: the job is not among them");
    std::fs::write(job.dir.join("stop"), "").unwrap();
    assert!(within(PATIENCE, || processes(name) == 0), "{name}: the process that kept the terminal is still there");
    assert!(says(&log, CLOSES), "{name}");
}

#[test]
fn a_job_started_to_outlive_the_call_does() {
    a_job_goes_on("nohup-disown", "nohup bash {d}/job.sh > {d}/out 2>&1 < /dev/null & disown");
}

#[test]
fn a_redirected_job_goes_on() {
    a_job_goes_on("redirected", "bash {d}/job.sh > {d}/out 2>&1 < /dev/null &");
}

#[test]
fn a_job_that_a_script_starts_goes_on() {
    a_job_goes_on("in-a-script", "bash {d}/start.sh");
}

/// Its output goes to the terminal: it is read and thrown away, so the job never stands still over it.
#[test]
fn a_plain_job_that_prints_goes_on() {
    a_job_goes_on("plain", "bash {d}/job.sh &");
}

/// What a job still prints after its call reaches neither that call's text nor a later one's.
#[test]
fn a_job_prints_into_no_later_call() {
    let job = Job::new("prints");
    let _ = call("prints-first", &job.command("bash {d}/job.sh & sleep 1; echo first"));
    assert!(job.goes_on());
    let (out, _) = call("prints-second", "sleep 1; echo second");
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(text.contains("second") && !text.contains("later") && !text.contains("first"), "{text}");
}

/// Nearly every call: no second process when it ends.
#[test]
fn a_command_that_leaves_nothing_leaves_no_process() {
    let (out, log) = call("nothing-left", "echo one | cat; (sleep 0.1; echo two) & wait; exit 7");
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(text.contains("one") && text.contains("two"), "{text}");
    assert_eq!(out.status.code(), Some(7), "the command's own exit code");
    assert_eq!(processes("nothing-left"), 0, "a process was left when the call had ended");
    assert!(says(&log, "exec start") && !says(&log, STAYS), "the owner writes to the same log");
}

/// Everything a long output has is there although a job keeps the terminal, which then has no end of output.
#[test]
fn a_long_output_is_whole_when_a_job_stays() {
    let job = Job::new("long");
    let (out, _) = call("long", &job.command("bash {d}/job.sh > /dev/null 2>&1 & seq 1 3000 | sed 's/^/line /'; echo the-end"));
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(text.contains("line 1\n") || text.contains("line 1\r\n"), "{}", &text[..200.min(text.len())]);
    assert!(text.contains("line 3000") && text.contains("the-end"), "the end is missing");
}

/// A job that prints all the time: the call still ends.
#[test]
fn a_call_ends_although_its_job_never_stops_printing() {
    let job = Job::new("flood");
    let flood = "bash -c 'while [ ! -e {d}/stop ]; do echo flood; done' & sleep 1";
    let started = Instant::now();
    let (out, _) = call("flood", &job.command(flood));
    let took = started.elapsed();
    std::fs::write(job.dir.join("stop"), "").unwrap();
    assert!(String::from_utf8_lossy(&out.stdout).contains("flood"));
    assert!(took < Duration::from_secs(20), "{took:?}");
    assert!(within(PATIENCE, || processes("flood") == 0), "the process that kept the terminal is still there");
}

fn running(name: &str, job: &Job, start: &str) -> Child {
    let (cmd, _) = wrapper(name, &job.command(start));
    started(cmd, job)
}

fn started(mut cmd: Command, job: &Job) -> Child {
    let child = cmd.stdout(Stdio::null()).stderr(Stdio::null()).spawn().expect("run the real agentmux-bashwrap binary");
    assert!(within(PATIENCE, || job.beats() >= 2), "the command never started");
    child
}

/// A stopped call: only the process the CLI started is ended, with no word to the other one.
#[test]
fn a_stopped_call_takes_its_command_with_it() {
    let job = Job::new("stopped");
    let mut child = running("stopped", &job, "bash {d}/job.sh");
    child.kill().unwrap();
    child.wait().unwrap();
    assert!(job.is_over(), "the command went on after its call was stopped");
    assert_eq!(processes("stopped"), 0);
}

/// And what the command had put in the background: the call was stopped before it ended, so nothing was to outlive it.
#[test]
fn a_stopped_call_takes_its_jobs_with_it() {
    let job = Job::new("stopped-job");
    let mut child = running("stopped-job", &job, "nohup bash {d}/job.sh > /dev/null 2>&1 < /dev/null & disown; sleep 60");
    child.kill().unwrap();
    child.wait().unwrap();
    assert!(job.is_over(), "a job went on after its call was stopped");
    assert_eq!(processes("stopped-job"), 0);
}

/// Its owner always goes, whatever it is doing just then. One in twenty got stuck on its way out when it left as programs
/// ordinarily do, and what it ran went on.
#[test]
fn of_many_stopped_calls_no_owner_stays() {
    let job = Job::new("many");
    let command = job.command("nohup bash {d}/job.sh > /dev/null 2>&1 < /dev/null & disown; sleep 60");
    let (mut cmd, _) = wrapper("many", &command);
    cmd.stdout(Stdio::null()).stderr(Stdio::null());
    for _ in 0..3 {
        let calls: Vec<Child> = (0..10).map(|_| cmd.spawn().unwrap()).collect();
        std::thread::sleep(Duration::from_millis(900));
        for mut call in calls {
            call.kill().unwrap();
            call.wait().unwrap();
        }
    }
    assert!(within(PATIENCE, || processes("many") == 0), "{} still there", processes("many"));
    assert!(job.is_over(), "a job went on after its call was stopped");
}

/// As the CLI stops a call: its processes from the first one down (`taskkill /T`), which doesn't find a shell's own jobs.
#[test]
fn a_call_stopped_from_the_top_down_takes_everything_with_it() {
    let (command, jobs) = (Job::new("tree"), Job::new("tree-job"));
    let start = format!("bash {}/job.sh > /dev/null 2>&1 < /dev/null &\n(bash {{d}}/job.sh)", posix(&jobs.dir));
    let mut child = running("tree", &command, &start);
    let _ = Command::new("taskkill").args(["/F", "/T", "/PID", &child.id().to_string()]).no_window().output();
    child.wait().unwrap();
    assert!(command.is_over(), "the command went on after its call was stopped");
    assert!(jobs.is_over(), "a job went on after its call was stopped");
    assert_eq!(processes("tree"), 0);
}

/// Ends the call's processes from the first one down, as an agent's are when it is stopped: both of the wrapper's go.
fn stop_the_agent(name: &str, mut child: Child) {
    let _ = Command::new("taskkill").args(["/F", "/T", "/PID", &child.id().to_string()]).no_window().output();
    child.wait().unwrap();
    assert!(within(PATIENCE, || processes(name) == 0), "{name}");
}

/// The script a call made in the background runs goes on when the agent is stopped.
#[test]
fn a_background_call_goes_on_when_the_agent_is_stopped() {
    let job = Job::new("background");
    let (mut cmd, _) = wrapper("background", &job.command("bash {d}/job.sh"));
    cmd.arg("--declared-background");
    let child = started(cmd, &job);
    assert!(is_marked(child.id()), "a stop of the agent can't tell that the call is in the background");
    stop_the_agent("background", child);
    assert!(job.goes_on(), "the script ended with the agent, after {} beats", job.beats());
}

/// But when the task itself is stopped, it ends: then only the process the CLI started does.
#[test]
fn a_background_call_that_is_stopped_takes_its_command_with_it() {
    let job = Job::new("background-end");
    let (mut cmd, _) = wrapper("background-end", &job.command("bash {d}/job.sh"));
    cmd.arg("--declared-background");
    let mut child = started(cmd, &job);
    child.kill().unwrap();
    child.wait().unwrap();
    assert!(job.is_over(), "the command went on after its task was stopped");
    assert_eq!(processes("background-end"), 0);
}

/// The wrapper as the CLI starts it, for a call the hook wrote down: the agent waits `waited_for` milliseconds for it.
fn wrapper_with_a_record(name: &str, command: &str, waited_for: u64) -> Command {
    wrapper_with_records(name, command, waited_for, &[None])
}

/// The same when each of `agents` makes this call at once; `None` is the main conversation.
fn wrapper_with_records(name: &str, command: &str, waited_for: u64, agents: &[Option<&str>]) -> Command {
    let (cmd, log) = wrapper(name, "true");
    let calls = log.with_extension("calls");
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_millis() as u64;
    std::fs::create_dir_all(calls.join(name)).unwrap();
    for (nth, agent) in agents.iter().enumerate() {
        let id = format!("toolu_{nth}");
        let record = serde_json::json!({ "tool_use_id": id, "command": command, "agent_id": agent, "created_ms": now, "waited_for_ms": waited_for });
        std::fs::write(calls.join(name).join(format!("{id}.json")), record.to_string()).unwrap();
    }
    let mut by_prefix = Command::new(cmd.get_program());
    by_prefix
        .envs(own_files::vars())
        .env("AGENTMUX_BASHWRAP_LOG_FILE", &log)
        .env("AGENTMUX_BASHWRAP_CALLS_DIR", &calls)
        .env("CLAUDE_CODE_SHELL_PREFIX", cmd.get_program())
        .env("CLAUDE_CODE_SESSION_ID", name)
        .arg(format!("true && {{ eval '{command}' < /dev/null; }} && true"))
        .stdin(Stdio::null())
        .no_window();
    by_prefix
}

/// So does one the CLI moved to the background, because the agent had waited long enough for it.
#[test]
fn a_call_moved_to_the_background_goes_on_when_the_agent_is_stopped() {
    let job = Job::new("moved");
    let child = started(wrapper_with_a_record("moved", &job.command("bash {d}/job.sh"), 500), &job);
    std::thread::sleep(Duration::from_secs(2));
    assert!(is_marked(child.id()), "a stop of the agent can't tell that the call is in the background");
    stop_the_agent("moved", child);
    assert!(job.goes_on(), "the script ended with the agent, after {} beats", job.beats());
}

/// Also where the CLI has no shell prefix, and the hook puts the wrapper into the command.
#[test]
fn a_moved_call_goes_on_when_the_hook_rewrote_its_command() {
    let job = Job::new("rewritten");
    let (mut cmd, _) = wrapper("rewritten", &job.command("bash {d}/job.sh"));
    cmd.arg("--waited-for-ms=500");
    let child = started(cmd, &job);
    std::thread::sleep(Duration::from_secs(2));
    assert!(is_marked(child.id()), "a stop of the agent can't tell that the call is in the background");
    stop_the_agent("rewritten", child);
    assert!(job.goes_on(), "the script ended with the agent, after {} beats", job.beats());
}

/// Stands in for srv: takes what the wrapper sends and answers each only after `pause`. Gives the address, and what came with
/// the time it came, in unix ms.
fn slow_srv(pause: Duration) -> (String, std::sync::mpsc::Receiver<(serde_json::Value, u64)>) {
    use std::io::{BufRead, BufReader, Read, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = format!("http://{}", listener.local_addr().unwrap());
    let (came, sent) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let (mut stream, came) = (stream.unwrap(), came.clone());
            std::thread::spawn(move || {
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut length = 0;
                loop {
                    let mut line = String::new();
                    if reader.read_line(&mut line).unwrap_or(0) == 0 || line.trim().is_empty() {
                        break;
                    }
                    if let Some(value) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                        length = value.trim().parse().unwrap();
                    }
                }
                let mut body = vec![0; length];
                reader.read_exact(&mut body).unwrap();
                let _ = came.send((serde_json::from_slice(&body).unwrap_or_default(), agentmux_common::time::now_ms_u64()));
                std::thread::sleep(pause);
                let _ = stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}");
            });
        }
    });
    (address, sent)
}

/// srv compares it with the time of a stop: a command that was over before that was not ended by it, though its last lines were
/// still on their way.
#[test]
fn the_time_that_is_told_is_the_commands_end_and_not_that_of_its_last_line() {
    let job = Job::new("when-it-ended");
    let (address, sent) = slow_srv(Duration::from_millis(1500));
    let (mut cmd, log) = wrapper("when-it-ended", &job.command("echo one; sleep 1; echo two; date +%s%3N > {d}/ended; exit 3"));
    let status = cmd.env("AGENTMUX_LOCAL_URL", address).env("AGENTMUX_AUTH_KEY", "made-up").status().unwrap();
    assert_eq!(status.code(), Some(3));
    let ended: u64 = std::fs::read_to_string(job.dir.join("ended")).unwrap().trim().parse().unwrap();
    let terminal = sent.try_iter().find_map(|(body, came)| (body["data"]["op"] == "terminal").then(|| (body["data"]["timestamp"].as_u64().unwrap(), came)));
    let (told, came) = terminal.unwrap_or_else(|| panic!("no end was told: {}", std::fs::read_to_string(&log).unwrap_or_default()));
    assert!(came >= ended + 1400, "nothing was on its way any more when the command ended: {} ms", came - ended);
    assert!(told < ended + 1000, "the end that is told is {} ms after the command's", told - ended);
}

/// Also when another agent runs the same command at that moment, so that nobody can tell whose call this is.
#[test]
fn a_moved_call_that_could_be_another_agents_goes_on_too() {
    let job = Job::new("whose");
    let by_two = wrapper_with_records("whose", &job.command("bash {d}/job.sh"), 500, &[None, Some("another-agent")]);
    let child = started(by_two, &job);
    std::thread::sleep(Duration::from_secs(2));
    assert!(is_marked(child.id()), "a stop of the agent can't tell that the call is in the background");
    stop_the_agent("whose", child);
    assert!(job.goes_on(), "the script ended with the agent, after {} beats", job.beats());
}

/// But not one the agent still waits for: that one is stopped with it.
#[test]
fn a_call_the_agent_still_waits_for_ends_when_it_is_stopped() {
    let job = Job::new("waited-for");
    let child = started(wrapper_with_a_record("waited-for", &job.command("bash {d}/job.sh"), 60_000), &job);
    std::thread::sleep(Duration::from_secs(2));
    assert!(!is_marked(child.id()), "a stop of the agent would leave the call running");
    stop_the_agent("waited-for", child);
    assert!(job.is_over(), "the command went on after its call was stopped");
}

/// A stuck command is ended as before, says so, and leaves nothing. The job only sleeps: one that starts programs would
/// make the command a busy one, which is not ended.
#[test]
fn a_command_ended_for_silence_takes_its_jobs_with_it_and_says_so() {
    let job = Job::new("silent");
    let start = "nohup sleep 300 > /dev/null 2>&1 < /dev/null & sleep 1; cat /proc/$!/winpid > {d}/pid; disown; sleep 60";
    let (mut cmd, log) = wrapper("silent", &job.command(start));
    let out = cmd.env("AGENTMUX_BASHWRAP_IDLE_TIMEOUT_SECS", "4").output().unwrap();
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(text.contains("terminated automatically"), "{text}");
    let pid: u32 = std::fs::read_to_string(job.dir.join("pid")).unwrap().trim().parse().unwrap();
    let runs = || agentmux_procstats::snapshot().expect("list the processes").iter().any(|p| p.pid == pid && p.name.contains("sleep"));
    assert!(within(PATIENCE, || !runs()), "a job went on after its command was ended");
    assert!(!says(&log, STAYS));
    assert_eq!(processes("silent"), 0);
}
