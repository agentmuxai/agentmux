// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! `agentmux update` when no server runs (docs/specs/SPEC_HEADLESS_UPGRADES_ITSELF_2026_12_03.md section 5): the same plan and
//! question as against a server, then the release is downloaded, verified and unpacked here, and the plan for the switch is
//! written. The switch itself is the helper's (`agentmux upgrade-apply`), which the `agentmux` program that ran this carries out
//! when this ends with [`OFFLINE_STAGED_EXIT`]: no agent is running, so nothing waits and nothing is handed over.
//!
//! On Linux only the person's own run gets that far, as with a server running (`confirm_peer::own_run`); `--check` is open to
//! every run.
//!
//! Exit codes are those of [`crate::update_cli`], with [`OFFLINE_STAGED_EXIT`] for "staged; switch now".

use std::path::PathBuf;

use agentmux_common::headless_upgrade::{OFFLINE_STAGED_EXIT, OFFLINE_STAGED_SERVICE_EXIT};

use crate::backend::update::plan::UpdatePlan;
use crate::open_cli::Terminal;
use crate::update_cli::{install_line, settled_by_plan, Options, ASK_LIMIT};

/// What the command does to the machine, so the flow is tested without a network or an install.
pub(crate) trait Machine {
    /// The plan, after asking GitHub for the latest release when `ask`.
    async fn plan(&self, ask: bool) -> UpdatePlan;
    /// Download, verify and unpack the latest release; `progress` hears the state and the bytes. The version staged.
    async fn stage(&self, progress: &mut dyn FnMut(&str, u64, u64)) -> Result<String, String>;
    /// Leave the plan for switching to `to` (`rollback`: back to it) for the helper.
    fn leave_plan(&self, to: &str, rollback: bool) -> Result<(), String>;
    /// The exit code for "staged; the last step is the caller's".
    fn staged_exit(&self) -> i32 {
        OFFLINE_STAGED_EXIT
    }
    /// Why this run may not switch, when nothing shows that the person started it.
    fn refusal(&self) -> Option<String> {
        None
    }
    /// What the switch will be like, a line.
    fn switch_line(&self) -> &'static str {
        NO_SERVER_LINE
    }
}

const NO_SERVER_LINE: &str = "  No server is running, so nothing waits: it switches at once and starts AgentMux Headless again.";
const SERVICE_LINE: &str = "  The release is staged in your own folder, then `agentmux service update` replaces the service's program and starts it again: Windows asks for administrator approval, and the service goes back to this version if the new one does not answer.";

pub(crate) async fn run<M: Machine, T: Terminal>(machine: &M, terminal: &mut T, options: &Options) -> i32 {
    // Looking is open to every run, as it is with a server running.
    if let Some(why) = (!options.check).then(|| machine.refusal()).flatten() {
        terminal.say(&format!("agentmux update: {why}"));
        return 1;
    }
    if options.rollback {
        return run_rollback(machine, terminal, options).await;
    }
    let plan = machine.plan(true).await;
    if let Some((code, line)) = settled_by_plan(&plan) {
        terminal.say(&line);
        return code;
    }
    let latest = plan.latest.clone().unwrap_or_default();
    if options.version.as_deref().is_some_and(|wanted| wanted != latest) {
        terminal.say(&format!("agentmux update: only the latest release, {latest}, can be installed this way, and {} was asked for.", options.version.as_deref().unwrap_or_default()));
        return 1;
    }
    terminal.say(&format!("AgentMux Headless {} -> {latest}", plan.current));
    terminal.say(&install_line(&plan));
    terminal.say(machine.switch_line());
    if options.check {
        return 0;
    }
    if let Some(code) = ask(terminal, options, &format!("Upgrade to {latest} now? [y/N] "), "upgrade").await {
        return code;
    }
    let staged = machine.stage(&mut progress_to(terminal, &latest)).await;
    match staged {
        Ok(version) => leave(machine, terminal, &version, false),
        Err(e) => {
            terminal.say(&format!("agentmux update: {e}"));
            3
        }
    }
}

async fn run_rollback<M: Machine, T: Terminal>(machine: &M, terminal: &mut T, options: &Options) -> i32 {
    let plan = machine.plan(false).await;
    let Some(target) = plan.rollback_to.clone() else {
        let why = plan.rollback_blocked.clone().unwrap_or_else(|| "there is no earlier version to go back to".to_string());
        terminal.say(&format!("Cannot roll back: {why}."));
        return 1;
    };
    terminal.say(&format!("Roll back AgentMux Headless {} -> {target}", plan.current));
    terminal.say(&install_line(&plan));
    terminal.say(machine.switch_line());
    if options.check {
        return 0;
    }
    if let Some(code) = ask(terminal, options, &format!("Go back to {target} now? [y/N] "), "roll back").await {
        return code;
    }
    leave(machine, terminal, &target, true)
}

/// The question, unless `--yes`: the exit code when it ends the run (no terminal to ask on, or an answer that is not a yes).
async fn ask<T: Terminal>(terminal: &mut T, options: &Options, question: &str, what: &str) -> Option<i32> {
    if options.yes {
        return None;
    }
    if !terminal.is_terminal() {
        terminal.say(&format!("agentmux update: there is no terminal to ask on. Add --yes to {what} without asking."));
        return Some(3);
    }
    if terminal.ask(question, ASK_LIMIT).await.as_deref().is_some_and(crate::open_cli::is_yes) {
        return None;
    }
    terminal.say("Nothing was changed.");
    Some(1)
}

fn leave<M: Machine, T: Terminal>(machine: &M, terminal: &mut T, to: &str, rollback: bool) -> i32 {
    match machine.leave_plan(to, rollback) {
        Ok(()) => machine.staged_exit(),
        Err(e) => {
            terminal.say(&format!("agentmux update: {e}"));
            1
        }
    }
}

/// What staging says as it goes: once when each step begins, and the download at every fifth of its size.
fn progress_to<'a, T: Terminal>(terminal: &'a mut T, version: &'a str) -> impl FnMut(&str, u64, u64) + 'a {
    let (mut state, mut fifth) = (String::new(), 0u64);
    move |now, received, total| {
        if state != now {
            state = now.to_string();
            match now {
                "downloading" => terminal.say(&format!("Downloading AgentMux Headless {version}...")),
                "unpacking" => terminal.say("Checking and unpacking it..."),
                _ => {}
            }
        }
        if now == "downloading" && total > 0 && received * 5 / total > fifth {
            fifth = received * 5 / total;
            terminal.say(&format!("  {}% of {} MB", fifth * 20, total / 1_000_000));
        }
    }
}

// ---- The real machine ----

/// This install, in this process: the updater's own check and download, started here.
struct Local {
    web_port: u16,
    home: Option<PathBuf>,
}

impl Machine for Local {
    async fn plan(&self, ask: bool) -> UpdatePlan {
        let mut plan = crate::backend::update::plan::plan(ask).await;
        // A service is not upgraded by the page or the server, but this command can stage it: what blocks them does not block this.
        if crate::backend::update::offline::is_service() {
            plan.blocked = None;
        }
        plan
    }

    async fn stage(&self, progress: &mut dyn FnMut(&str, u64, u64)) -> Result<String, String> {
        crate::backend::update::offline::stage(progress).await
    }

    fn leave_plan(&self, to: &str, rollback: bool) -> Result<(), String> {
        if crate::backend::update::offline::is_service() {
            if rollback {
                return Err("a Windows service is not rolled back by this command".to_string());
            }
            return crate::backend::update::offline::leave_staged_for_service(to);
        }
        crate::backend::update::offline::write_plan_for(to, self.web_port, self.home.clone(), rollback)
    }

    #[cfg(target_os = "linux")]
    fn refusal(&self) -> Option<String> {
        crate::server::confirm_peer::own_run::refusal()
    }

    fn staged_exit(&self) -> i32 {
        if crate::backend::update::offline::is_service() { OFFLINE_STAGED_SERVICE_EXIT } else { OFFLINE_STAGED_EXIT }
    }

    fn switch_line(&self) -> &'static str {
        if crate::backend::update::offline::is_service() { SERVICE_LINE } else { NO_SERVER_LINE }
    }
}

/// `agentmux-srv update --offline`: `port` is the port the server will start on.
pub(crate) async fn command(options: Options, port: Option<u16>) -> i32 {
    crate::backend::update::offline::prepare();
    let home = std::env::var_os("AGENTMUX_HOME_OVERRIDE").filter(|v| !v.is_empty()).map(PathBuf::from);
    let local = Local { web_port: port.unwrap_or(7380), home };
    run(&local, &mut crate::open_cli::Stdio, &options).await
}

#[cfg(test)]
#[path = "update_offline_tests.rs"]
mod tests;
