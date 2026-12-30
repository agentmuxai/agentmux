// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! `agentmux update` against a running server (docs/specs/SPEC_HEADLESS_UPGRADES_ITSELF_2026_12_03.md section 5): print what
//! would happen, ask, start it, and follow the server through its restart to the new version or to the reason it did not start.
//!
//! It proves the server's key the way `open` does before anything is sent. Whether the run is the person's own is not decided
//! here: the server finds this process and decides (an agent's run files a request instead, and the answer says so).
//!
//! `--rollback` is the same flow to the version folder that was current before the last switch.
//!
//! Exit codes: 0 done (or nothing to do), 1 not upgraded (declined, refused, asked for, cancelled, rolled back), 2 bad use,
//! 3 could not do it (no terminal to ask on, server not reachable, the wait ran out).

use std::time::Duration;

use crate::backend::update::plan::{PlanDownload, UpdatePlan};
use crate::open_cli::Terminal;
use crate::server::local_session_update::UpdateAnswer;

/// How long the question waits for an answer.
pub(crate) const ASK_LIMIT: Duration = Duration::from_secs(120);
/// How long an upgrade is followed: agents' turns, the restart, the new version's first start and a rollback if it comes to that.
pub(crate) const FOLLOW_LIMIT: Duration = Duration::from_secs(30 * 60);
/// The polls, at the start of a follow, that may find no download yet: it is recorded a moment after the server accepts.
const GRACE_POLLS: u64 = 15;
/// The polls the old version, answering again, is given to say why: it learns that from the report its helper writes once
/// it has answered.
const REASON_POLLS: u64 = 20;

/// The install command that replaces a Headless install: what to run when this one cannot upgrade itself.
const INSTALL_COMMAND: &str = "curl -fsSL https://agentmux.ai/install.sh | sh -s -- --headless";

#[derive(Debug, Clone, Default)]
pub(crate) struct Options {
    pub check: bool,
    pub yes: bool,
    pub version: Option<String>,
    pub now: bool,
    pub rollback: bool,
}

/// The server, as `update` talks to it (a trait so the flow is tested without a network).
pub(crate) trait UpdateServer {
    /// The plan, after asking GitHub for the latest release.
    async fn plan(&self) -> Result<UpdatePlan, String>;
    /// The plan as it stands: an error while the server is down or restarting.
    async fn status(&self) -> Result<UpdatePlan, String>;
    async fn upgrade(&self, version: Option<&str>, now: bool) -> Result<UpdateAnswer, String>;
    async fn cancel(&self) -> Result<UpdateAnswer, String>;
    async fn rollback(&self, now: bool) -> Result<UpdateAnswer, String>;
}

/// What passes between two looks at a following upgrade.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Tick {
    Next,
    /// Ctrl-C.
    Interrupt,
}

/// The clock of a follow (a trait so the flow is tested without waiting).
pub(crate) trait Pace {
    async fn tick(&mut self) -> Tick;
}

/// What the plan alone says: the line to print and the exit code, when the upgrade cannot or need not go on.
pub(crate) fn settled_by_plan(plan: &UpdatePlan) -> Option<(i32, String)> {
    match plan.state.as_str() {
        "up-to-date" => Some((0, format!("AgentMux Headless {} is up to date.", plan.current))),
        "local-build" => Some((1, "This is a development build, which runs from source and does not upgrade itself.".to_string())),
        "available" => {
            let latest = plan.latest.as_deref().unwrap_or("the latest release");
            if let Some(floor) = &plan.install_first {
                Some((
                    1,
                    format!(
                        "AgentMux Headless {} is older than {latest} can upgrade from. Run the install command once to get {floor}, then `agentmux update`:\n  {INSTALL_COMMAND}",
                        plan.current
                    ),
                ))
            } else {
                plan.blocked.clone().map(|why| (1, why))
            }
        }
        _ => Some((3, "Could not learn the latest release (GitHub did not answer). Try again in a few minutes.".to_string())),
    }
}

/// What an upgrade would do, a line each.
fn plan_lines(plan: &UpdatePlan) -> Vec<String> {
    let latest = plan.latest.as_deref().unwrap_or("the latest release");
    let mut lines = vec![format!("AgentMux Headless {} -> {latest}", plan.current)];
    lines.push(install_line(plan));
    lines.push("  This server restarts into the new version once every agent has finished its turn; agents resume after it.".to_string());
    for line in &plan.stopping {
        lines.push(format!("  The restart stops: {line}"));
    }
    lines.extend(behind_line(plan));
    lines.extend(plan.failure.as_ref().map(|why| format!("  Last attempt: {why}")));
    lines
}

/// What to say once the old version `from` answers again after a restart that did not take: the reason it gives, or, when
/// it has given none in [`REASON_POLLS`], `otherwise`. `None` while it may still give one.
fn back_again(why: Option<String>, from: &str, otherwise: &str, waited: &mut u64) -> Option<Vec<String>> {
    if why.is_none() && *waited < REASON_POLLS {
        *waited += 1;
        return None;
    }
    let why = why.unwrap_or_else(|| otherwise.to_string());
    let back = (!why.contains("is running again")).then(|| format!("AgentMux Headless {from} is running again."));
    Some(std::iter::once(why).chain(back).collect())
}

/// The other instances of this install still on an older version, and the command that moves one; nothing when there are none. Said
/// for a plan that upgrades and for one that is up to date alike: after one channel upgrades, the others are what is left to do.
pub(crate) fn behind_line(plan: &UpdatePlan) -> Option<String> {
    let channel = plan.behind.first()?.split(' ').next().unwrap_or_default();
    Some(format!(
        "  Other instances on this install stay on their old version until they restart: {}. `agentmux --channel {channel} restart` moves one.",
        plan.behind.join(", ")
    ))
}

pub(crate) async fn run<S: UpdateServer, T: Terminal, P: Pace>(server: &S, terminal: &mut T, pace: &mut P, options: &Options) -> i32 {
    if options.rollback {
        return run_rollback(server, terminal, pace, options).await;
    }
    let plan = match server.plan().await {
        Ok(plan) => plan,
        Err(e) => {
            terminal.say(&format!("agentmux update: {e}"));
            return 3;
        }
    };
    if let Some((code, line)) = settled_by_plan(&plan) {
        terminal.say(&line);
        if plan.state == "up-to-date" {
            if let Some(behind) = behind_line(&plan) {
                terminal.say(&behind);
            }
        }
        return code;
    }
    for line in plan_lines(&plan) {
        terminal.say(&line);
    }
    if options.check {
        return 0;
    }
    let latest = plan.latest.clone().unwrap_or_default();
    if !options.yes {
        if !terminal.is_terminal() {
            terminal.say("agentmux update: there is no terminal to ask on. Add --yes to upgrade without asking.");
            return 3;
        }
        let answer = terminal.ask(&format!("Upgrade to {latest} now? [y/N] "), ASK_LIMIT).await;
        if !answer.as_deref().is_some_and(crate::open_cli::is_yes) {
            terminal.say("Nothing was changed.");
            return 1;
        }
    }
    match server.upgrade(options.version.as_deref(), options.now).await {
        Ok(UpdateAnswer::Started { version, .. }) => follow(server, terminal, pace, &plan.current, &version).await,
        Ok(UpdateAnswer::Requested { version }) => {
            terminal.say(&format!(
                "This ran inside an agent's terminal, so it did not upgrade: the upgrade to {version} was asked for instead. The person can approve it in the page, or run `agentmux update` in their own terminal."
            ));
            1
        }
        Ok(UpdateAnswer::UpToDate { current }) => {
            terminal.say(&format!("AgentMux Headless {current} is up to date."));
            0
        }
        Ok(UpdateAnswer::Unavailable { message } | UpdateAnswer::NotPerson { message }) => {
            terminal.say(&format!("agentmux update: {message}"));
            1
        }
        Ok(UpdateAnswer::Cancelled | UpdateAnswer::RollbackStarted { .. } | UpdateAnswer::RollbackRequested { .. }) => {
            terminal.say("agentmux update: the server answered something unexpected.");
            3
        }
        Err(e) => {
            terminal.say(&format!("agentmux update: {e}"));
            3
        }
    }
}

/// `--rollback`: print where it would go back to, ask, start it, and follow the server to that version.
async fn run_rollback<S: UpdateServer, T: Terminal, P: Pace>(server: &S, terminal: &mut T, pace: &mut P, options: &Options) -> i32 {
    let plan = match server.status().await {
        Ok(plan) => plan,
        Err(e) => {
            terminal.say(&format!("agentmux update: {e}"));
            return 3;
        }
    };
    let Some(target) = plan.rollback_to.clone() else {
        let why = plan.rollback_blocked.clone().unwrap_or_else(|| "there is no earlier version to go back to".to_string());
        terminal.say(&format!("Cannot roll back: {why}."));
        return 1;
    };
    terminal.say(&format!("Roll back AgentMux Headless {} -> {target}", plan.current));
    terminal.say(&install_line(&plan));
    terminal.say(&format!("  This server restarts into {target} once every agent has finished its turn; agents resume after it."));
    if options.check {
        return 0;
    }
    if !options.yes {
        if !terminal.is_terminal() {
            terminal.say("agentmux update: there is no terminal to ask on. Add --yes to roll back without asking.");
            return 3;
        }
        let answer = terminal.ask(&format!("Go back to {target} now? [y/N] "), ASK_LIMIT).await;
        if !answer.as_deref().is_some_and(crate::open_cli::is_yes) {
            terminal.say("Nothing was changed.");
            return 1;
        }
    }
    match server.rollback(options.now).await {
        Ok(UpdateAnswer::RollbackStarted { version }) => follow_rollback(server, terminal, pace, &plan.current, &version).await,
        Ok(UpdateAnswer::RollbackRequested { version }) => {
            terminal.say(&format!(
                "This ran inside an agent's terminal, so it did not roll back: going back to {version} was asked for instead. The person can approve it in the page, or run `agentmux update --rollback` in their own terminal."
            ));
            1
        }
        Ok(UpdateAnswer::Unavailable { message } | UpdateAnswer::NotPerson { message }) => {
            terminal.say(&format!("agentmux update: {message}"));
            1
        }
        Ok(_) => {
            terminal.say("agentmux update: the server answered something unexpected.");
            3
        }
        Err(e) => {
            terminal.say(&format!("agentmux update: {e}"));
            3
        }
    }
}

/// Follow the rollback to `target` from `from`, as [`follow`] follows an upgrade: the server going away is the restart, and
/// only an answer decides. The old version answering after the server went down, with no rollback under way, is a rollback that
/// did not happen, with what the server said of it.
pub(crate) async fn follow_rollback<S: UpdateServer, T: Terminal, P: Pace>(server: &S, terminal: &mut T, pace: &mut P, from: &str, target: &str) -> i32 {
    terminal.say(&format!("Going back to {target}. Ctrl-C while it waits for agents cancels it."));
    let limit = FOLLOW_LIMIT.as_secs();
    let (mut said, mut down, mut waiting, mut waited) = (None::<String>, false, false, 0);
    for polls in 0..limit {
        match server.status().await {
            Ok(plan) if plan.current == target => {
                terminal.say(&format!("Rolled back to {target}."));
                return 0;
            }
            Ok(plan) => {
                let state = plan.rollback.as_ref().filter(|r| r.version == target);
                waiting = state.is_some_and(|r| r.state == "waiting");
                let line = match state.map(|r| (r.state.as_str(), r)) {
                    Some(("waiting", r)) => Some(waiting_line(r.waiting_for)),
                    Some(("restarting", _)) => Some("Restarting the server.".to_string()),
                    Some(("failed", r)) => {
                        terminal.say(r.error.as_deref().unwrap_or("The rollback did not start."));
                        return 1;
                    }
                    _ if down => {
                        let otherwise = format!("The rollback to {target} did not finish.");
                        if let Some(lines) = back_again(plan.failure.clone(), from, &otherwise, &mut waited) {
                            lines.iter().for_each(|line| terminal.say(line));
                            return 1;
                        }
                        None
                    }
                    None if polls >= GRACE_POLLS => {
                        terminal.say("The rollback was cancelled.");
                        return 1;
                    }
                    _ => None,
                };
                if let Some(line) = line.filter(|l| said.as_deref() != Some(l.as_str())) {
                    terminal.say(&line);
                    said = Some(line);
                }
            }
            Err(_) => {
                down = true;
                waiting = false;
                if said.as_deref() != Some("Restarting the server.") {
                    terminal.say("Restarting the server.");
                    said = Some("Restarting the server.".into());
                }
            }
        }
        if pace.tick().await == Tick::Interrupt {
            if waiting && matches!(server.cancel().await, Ok(UpdateAnswer::Cancelled)) {
                terminal.say("Cancelled. The server keeps running AgentMux Headless.");
                return 1;
            }
            terminal.say("Stopped watching; the rollback goes on. `agentmux status` shows the version it ends on.");
            return 3;
        }
    }
    terminal.say(&format!("Still not finished after {} minutes. `agentmux status` shows the version, and `agentmux logs` the server's log.", limit / 60));
    3
}

fn waiting_line(n: u32) -> String {
    format!("Waiting for {n} agent{} to finish {}turn.", if n == 1 { "" } else { "s" }, if n == 1 { "its " } else { "their " })
}

/// Said while unsaved changes hold the restart (0: how many couldn't be read). Going on without them is a click in the page.
fn unsaved_line(files: u32) -> String {
    let what = match files {
        0 => "Something may have unsaved changes in an AgentMux window.".to_string(),
        1 => "1 item has unsaved changes in an AgentMux window.".to_string(),
        n => format!("{n} items have unsaved changes in an AgentMux window."),
    };
    format!("{what} Save or discard the changes there, or press Restart anyway in the page.")
}

/// Why a waiting upgrade waits: files to save first, else the agents in a turn, else a command in a terminal.
fn held_line(d: &PlanDownload) -> String {
    match d.unsaved_files {
        Some(files) => unsaved_line(files),
        None if d.keyring_locked => {
            "The keyring is locked. The upgrade goes on once it is unlocked, or press Restart anyway in the page.".to_string()
        }
        None if d.terminal_command && d.waiting_for == 0 => {
            "A command is still running in a terminal. The upgrade goes on when it ends, or press Restart anyway in the page.".to_string()
        }
        None => waiting_line(d.waiting_for),
    }
}

/// The install, as the plan states it.
pub(crate) fn install_line(plan: &UpdatePlan) -> String {
    let mut install = format!("  Install: {}", plan.install);
    if let Some(folder) = &plan.folder {
        install.push_str(&format!(" in {folder}"));
    }
    if let Some(manager) = &plan.manager {
        install.push_str(&format!(", started by {manager}"));
    }
    install
}

/// Follow the upgrade to `target` from `from` until the new version answers, or the old one answers again with the reason, or
/// the person leaves. The server going away is the restart, not a failure: only an answer decides.
pub(crate) async fn follow<S: UpdateServer, T: Terminal, P: Pace>(server: &S, terminal: &mut T, pace: &mut P, from: &str, target: &str) -> i32 {
    terminal.say(&format!("Upgrading to {target}. Ctrl-C while it waits for agents cancels the upgrade."));
    let limit = FOLLOW_LIMIT.as_secs();
    let mut said: Option<String> = None;
    let mut say = |terminal: &mut T, line: String| {
        if said.as_deref() != Some(line.as_str()) {
            terminal.say(&line);
            said = Some(line);
        }
    };
    let mut down = false;
    let mut waiting = false;
    let mut waited = 0;
    for polls in 0..limit {
        match server.status().await {
            Ok(plan) if plan.current == target => {
                terminal.say(&format!("Upgraded to {target}."));
                return 0;
            }
            Ok(plan) => {
                let state = plan.download.as_ref().filter(|d| d.version == target);
                waiting = state.is_some_and(|d| d.state == "waiting");
                match state.map(|d| (d.state.as_str(), d)) {
                    Some(("waiting", d)) => say(terminal, held_line(d)),
                    Some(("restarting", _)) => say(terminal, "Restarting the server.".into()),
                    Some(("downloading" | "unpacking", _)) => say(terminal, format!("Fetching {target}.")),
                    Some(("failed", d)) => {
                        terminal.say(&format!("The upgrade did not start: {}", d.error.clone().unwrap_or_else(|| "the download failed".into())));
                        return 1;
                    }
                    // The old version answers again after the server went away: the new one did not start.
                    _ if down => {
                        let why = state.and_then(|d| d.error.clone()).or_else(|| plan.failure.clone());
                        let otherwise = format!("The upgrade to {target} did not finish.");
                        if let Some(lines) = back_again(why, from, &otherwise, &mut waited) {
                            lines.iter().for_each(|line| terminal.say(line));
                            return 1;
                        }
                    }
                    None if polls >= GRACE_POLLS => {
                        terminal.say("The upgrade was cancelled.");
                        return 1;
                    }
                    _ => {}
                }
            }
            Err(_) => {
                down = true;
                waiting = false;
                say(terminal, "Restarting the server.".into());
            }
        }
        if pace.tick().await == Tick::Interrupt {
            if waiting {
                match server.cancel().await {
                    Ok(UpdateAnswer::Cancelled) => {
                        terminal.say("Cancelled. The server keeps running AgentMux Headless.");
                        return 1;
                    }
                    _ => terminal.say("Could not cancel it; the upgrade goes on."),
                }
            }
            terminal.say("Stopped watching; the upgrade goes on. `agentmux status` shows the version it ends on.");
            return 3;
        }
    }
    terminal.say(&format!("Still not finished after {} minutes. `agentmux status` shows the version, and `agentmux logs` the server's log.", limit / 60));
    3
}

// ---- The real server and clock ----

/// srv over HTTP. Each ask is its own connection with its own proof of the key: the server restarts during an upgrade, and the
/// next ask must find the new one (its key file and port file are read again).
pub(crate) struct Remote {
    pub wavedata: Option<std::path::PathBuf>,
    pub port: Option<u16>,
    pub key_file: Option<std::path::PathBuf>,
}

/// The variable the `agentmux` command sets for the client it runs (`agentmux_cli::main::run_client`): the path of the server's own
/// record, `server.json` in the channel's folder. A server writes a new key at every start, into its own version's data folder, so
/// after an upgrade the key file the client was started with is the old version's and no longer opens the new server.
pub(crate) const STATE_FILE_ENV: &str = "AGENTMUX_SERVER_STATE_FILE";

/// The port and key file to use for the next ask: the ones in the server's record when it has one that reads and names both (the
/// record is rewritten by each server as it starts, so it leads to the new version after an upgrade), else the ones given.
pub(crate) fn follow_record(state: Option<&std::path::Path>, port: Option<u16>, key_file: Option<std::path::PathBuf>) -> (Option<u16>, Option<std::path::PathBuf>) {
    let record = state
        .and_then(|p| std::fs::read_to_string(p).ok())
        .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok());
    let file = record.as_ref().and_then(|v| v["key_file"].as_str()).filter(|f| !f.is_empty()).map(std::path::PathBuf::from);
    let web = record.as_ref().and_then(|v| v["web_port"].as_u64()).and_then(|p| u16::try_from(p).ok()).filter(|p| *p != 0);
    match (file, web) {
        (Some(file), Some(web)) => (Some(web), Some(file)),
        _ => (port, key_file),
    }
}

impl Remote {
    async fn ask(&self, body: serde_json::Value) -> Result<serde_json::Value, String> {
        self.ask_at("/auth/update", body).await
    }

    pub(crate) async fn ask_at(&self, route: &str, body: serde_json::Value) -> Result<serde_json::Value, String> {
        self.ask_at_patiently(route, body, crate::open_cli::ANSWER_LIMIT).await
    }

    /// [`Self::ask_at`] for an ask the server takes longer than an ordinary one to answer.
    pub(crate) async fn ask_at_patiently(&self, route: &str, body: serde_json::Value, patience: std::time::Duration) -> Result<serde_json::Value, String> {
        let state = std::env::var_os(STATE_FILE_ENV).map(std::path::PathBuf::from);
        let (port, key_file) = follow_record(state.as_deref(), self.port, self.key_file.clone());
        let target = crate::open_cli::prepare(self.wavedata.as_deref(), port, key_file, None)?;
        let server = crate::open_cli::HttpServer::connect(&target).await?.waiting_up_to(patience);
        server.post(route, body).await
    }

    async fn plan_of(&self, action: &str) -> Result<UpdatePlan, String> {
        let v = self.ask(serde_json::json!({ "action": action })).await?;
        serde_json::from_value(v["plan"].clone()).map_err(|_| "srv's answer had no plan (is it an older version?)".to_string())
    }

    async fn answer_of(&self, body: serde_json::Value) -> Result<UpdateAnswer, String> {
        let v = self.ask(body).await?;
        serde_json::from_value(v["answer"].clone()).map_err(|_| "srv's answer was not one this command knows (is it an older version?)".to_string())
    }
}

impl UpdateServer for Remote {
    async fn plan(&self) -> Result<UpdatePlan, String> {
        self.plan_of("plan").await
    }

    async fn status(&self) -> Result<UpdatePlan, String> {
        self.plan_of("status").await
    }

    async fn upgrade(&self, version: Option<&str>, now: bool) -> Result<UpdateAnswer, String> {
        self.answer_of(serde_json::json!({ "action": "upgrade", "version": version, "now": now })).await
    }

    async fn cancel(&self) -> Result<UpdateAnswer, String> {
        self.answer_of(serde_json::json!({ "action": "cancel" })).await
    }

    async fn rollback(&self, now: bool) -> Result<UpdateAnswer, String> {
        self.answer_of(serde_json::json!({ "action": "rollback", "now": now })).await
    }
}

/// A second between looks, and Ctrl-C. The signal is caught from the start of the run, so one that arrives while a request is in
/// flight is seen at the next tick, not lost.
pub(crate) struct Clock {
    interrupted: std::sync::Arc<std::sync::atomic::AtomicBool>,
}

impl Clock {
    pub(crate) fn start() -> Clock {
        let interrupted = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let flag = interrupted.clone();
        tokio::spawn(async move {
            if tokio::signal::ctrl_c().await.is_ok() {
                flag.store(true, std::sync::atomic::Ordering::SeqCst);
            }
        });
        Clock { interrupted }
    }
}

impl Pace for Clock {
    async fn tick(&mut self) -> Tick {
        tokio::time::sleep(Duration::from_secs(1)).await;
        if self.interrupted.swap(false, std::sync::atomic::Ordering::SeqCst) {
            Tick::Interrupt
        } else {
            Tick::Next
        }
    }
}

/// `agentmux-srv update`: 0 done, 1 not upgraded, 3 could not.
pub(crate) async fn command(remote: Remote, options: Options) -> i32 {
    let mut clock = Clock::start();
    run(&remote, &mut crate::open_cli::Stdio, &mut clock, &options).await
}

#[cfg(test)]
#[path = "update_cli_tests.rs"]
mod tests;
