// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;

use super::*;
use crate::backend::update::plan::PlanDownload;
use crate::backend::update::rollback::Rollback;

fn plan(current: &str, state: &str) -> UpdatePlan {
    UpdatePlan {
        state: state.into(),
        current: current.into(),
        latest: Some("0.60.55".into()),
        install: "headless-user".into(),
        folder: Some("/home/p/.agentmux/headless".into()),
        manager: Some("systemd".into()),
        blocked: None,
        install_first: None,
        stopping: Vec::new(),
        download: None,
        ..UpdatePlan::default()
    }
}

fn at(current: &str, state: &str, waiting_for: u32, error: Option<&str>) -> UpdatePlan {
    let mut p = plan(current, "available");
    p.download = Some(PlanDownload { version: "0.60.55".into(), state: state.into(), waiting_for, unsaved_files: None, terminal_command: false, keyring_locked: false, error: error.map(str::to_string) });
    p
}

struct Fake {
    plan: UpdatePlan,
    upgrade: Result<UpdateAnswer, String>,
    statuses: RefCell<VecDeque<Result<UpdatePlan, String>>>,
    /// What status answers when the script is used up.
    after: Result<UpdatePlan, String>,
    upgrades: RefCell<Vec<(Option<String>, bool)>>,
    cancelled: Cell<bool>,
    rolled: Result<UpdateAnswer, String>,
    rollbacks: RefCell<Vec<bool>>,
}

impl Fake {
    fn new(plan: UpdatePlan) -> Fake {
        let started = UpdateAnswer::Started { version: "0.60.55".into(), stopping: Vec::new() };
        Fake { plan, upgrade: Ok(started), statuses: RefCell::default(), after: Err("down".into()), upgrades: RefCell::default(), cancelled: Cell::new(false), rolled: Ok(UpdateAnswer::RollbackStarted { version: "0.60.54".into() }), rollbacks: RefCell::default() }
    }

    fn script(self, statuses: Vec<Result<UpdatePlan, String>>) -> Fake {
        *self.statuses.borrow_mut() = statuses.into();
        self
    }
}

impl UpdateServer for Fake {
    async fn plan(&self) -> Result<UpdatePlan, String> {
        Ok(self.plan.clone())
    }

    async fn status(&self) -> Result<UpdatePlan, String> {
        self.statuses.borrow_mut().pop_front().unwrap_or_else(|| self.after.clone())
    }

    async fn upgrade(&self, version: Option<&str>, now: bool) -> Result<UpdateAnswer, String> {
        self.upgrades.borrow_mut().push((version.map(str::to_string), now));
        self.upgrade.clone()
    }

    async fn cancel(&self) -> Result<UpdateAnswer, String> {
        self.cancelled.set(true);
        Ok(UpdateAnswer::Cancelled)
    }

    async fn rollback(&self, now: bool) -> Result<UpdateAnswer, String> {
        self.rollbacks.borrow_mut().push(now);
        self.rolled.clone()
    }
}

#[derive(Default)]
struct Screen {
    terminal: bool,
    answers: VecDeque<String>,
    said: Vec<String>,
    asked: Vec<String>,
}

impl Terminal for Screen {
    fn is_terminal(&self) -> bool {
        self.terminal
    }
    fn say(&mut self, line: &str) {
        self.said.push(line.to_string());
    }
    async fn ask(&mut self, prompt: &str, _limit: Duration) -> Option<String> {
        self.asked.push(prompt.to_string());
        self.answers.pop_front()
    }
    async fn open_browser(&mut self, _url: &str) -> bool {
        false
    }
}

impl Screen {
    fn person(answer: &str) -> Screen {
        Screen { terminal: true, answers: VecDeque::from([answer.to_string()]), ..Screen::default() }
    }

    fn said_has(&self, text: &str) -> bool {
        self.said.iter().any(|l| l.contains(text))
    }
}

/// Ticks by the script, then `Next` for ever.
#[derive(Default)]
struct Script(VecDeque<Tick>);

impl Pace for Script {
    async fn tick(&mut self) -> Tick {
        self.0.pop_front().unwrap_or(Tick::Next)
    }
}

#[tokio::test]
async fn check_names_the_other_instances_that_stay_on_the_old_version() {
    let mut with = plan("0.60.54", "available");
    with.behind = vec!["play runs 0.60.54".into(), "work runs 0.60.54".into()];
    let mut screen = Screen::default();
    assert_eq!(run(&Fake::new(with), &mut screen, &mut Script::default(), &Options { check: true, ..Options::default() }).await, 0);
    assert!(screen.said_has("play runs 0.60.54, work runs 0.60.54"));
    assert!(screen.said_has("`agentmux --channel play restart`"));
    let mut alone = Screen::default();
    assert_eq!(run(&Fake::new(plan("0.60.54", "available")), &mut alone, &mut Script::default(), &Options { check: true, ..Options::default() }).await, 0);
    assert!(!alone.said_has("stay on their old version"));
}

#[tokio::test]
async fn an_up_to_date_server_still_names_the_instances_that_lag() {
    let mut current = plan("0.60.55", "up-to-date");
    current.behind = vec!["work runs 0.60.54".into()];
    let mut screen = Screen::default();
    assert_eq!(run(&Fake::new(current), &mut screen, &mut Script::default(), &Options { check: true, ..Options::default() }).await, 0);
    assert!(screen.said_has("AgentMux Headless 0.60.55 is up to date."));
    assert!(screen.said_has("work runs 0.60.54"));
    assert!(screen.said_has("`agentmux --channel work restart`"));
    let mut alone = Screen::default();
    assert_eq!(run(&Fake::new(plan("0.60.55", "up-to-date")), &mut alone, &mut Script::default(), &Options { check: true, ..Options::default() }).await, 0);
    assert!(!alone.said_has("stay on their old version"));
}

fn yes() -> Options {
    Options { yes: true, ..Options::default() }
}

#[tokio::test]
async fn check_says_what_would_happen_and_changes_nothing() {
    let server = Fake::new(plan("0.60.54", "available"));
    let mut screen = Screen::default();
    let code = run(&server, &mut screen, &mut Script::default(), &Options { check: true, ..Options::default() }).await;
    assert_eq!(code, 0);
    assert!(screen.said_has("0.60.54 -> 0.60.55"));
    assert!(screen.said_has("headless-user in /home/p/.agentmux/headless, started by systemd"));
    assert!(screen.asked.is_empty());
    assert!(server.upgrades.borrow().is_empty());
}

#[tokio::test]
async fn an_install_that_is_current_or_cannot_upgrade_itself_says_so_in_one_line() {
    let mut screen = Screen::default();
    assert_eq!(run(&Fake::new(plan("0.60.55", "up-to-date")), &mut screen, &mut Script::default(), &yes()).await, 0);
    assert!(screen.said_has("0.60.55 is up to date"));

    let mut blocked = plan("0.60.54", "available");
    blocked.blocked = Some("This install can't upgrade itself where it is: it runs in a container.".into());
    let (server, mut screen) = (Fake::new(blocked), Screen::default());
    assert_eq!(run(&server, &mut screen, &mut Script::default(), &yes()).await, 1);
    assert!(screen.said_has("it runs in a container"));
    assert!(server.upgrades.borrow().is_empty());

    let mut old = plan("0.60.40", "available");
    old.install_first = Some("0.60.50".into());
    let (server, mut screen) = (Fake::new(old), Screen::default());
    assert_eq!(run(&server, &mut screen, &mut Script::default(), &yes()).await, 1);
    assert!(screen.said_has("get 0.60.50"));
    assert!(screen.said_has("install.sh"));
    assert!(server.upgrades.borrow().is_empty());

    let mut screen = Screen::default();
    assert_eq!(run(&Fake::new(plan("0.60.54", "unknown")), &mut screen, &mut Script::default(), &yes()).await, 3);
    assert_eq!(run(&Fake::new(plan("0.60.54", "local-build")), &mut screen, &mut Script::default(), &yes()).await, 1);
}

#[tokio::test]
async fn it_asks_first_and_a_bare_enter_is_no() {
    let server = Fake::new(plan("0.60.54", "available"));
    let mut screen = Screen::person("");
    assert_eq!(run(&server, &mut screen, &mut Script::default(), &Options::default()).await, 1);
    assert_eq!(screen.asked, vec!["Upgrade to 0.60.55 now? [y/N] ".to_string()]);
    assert!(screen.said_has("Nothing was changed"));
    assert!(server.upgrades.borrow().is_empty());
}

#[tokio::test]
async fn with_no_terminal_and_no_yes_it_refuses_and_says_why() {
    let server = Fake::new(plan("0.60.54", "available"));
    let mut screen = Screen::default();
    assert_eq!(run(&server, &mut screen, &mut Script::default(), &Options::default()).await, 3);
    assert!(screen.said_has("Add --yes"));
    assert!(server.upgrades.borrow().is_empty());
}

#[tokio::test]
async fn it_says_that_the_restart_waits_for_unsaved_files_and_where_to_go_on_without_them() {
    let held = |files: u32| {
        let mut p = at("0.60.54", "waiting", 0, None);
        p.download.as_mut().unwrap().unsaved_files = Some(files);
        Ok(p)
    };
    let server = Fake::new(plan("0.60.54", "available")).script(vec![held(1), held(0), Ok(plan("0.60.55", "up-to-date"))]);
    let mut screen = Screen::person("y");
    assert_eq!(run(&server, &mut screen, &mut Script::default(), &Options::default()).await, 0);
    assert!(screen.said_has("1 item has unsaved changes in an AgentMux window. Save or discard the changes there, or press Restart anyway in the page."));
    assert!(screen.said_has("Something may have unsaved changes"), "a count that couldn't be read");
    assert!(!screen.said_has("Waiting for 0 agents"), "{:?}", screen.said);
}

#[tokio::test]
async fn it_says_that_the_restart_waits_for_a_command_in_a_terminal_not_for_an_agent() {
    let held = |agents: u32| {
        let mut p = at("0.60.54", "waiting", agents, None);
        p.download.as_mut().unwrap().terminal_command = true;
        Ok(p)
    };
    let server = Fake::new(plan("0.60.54", "available")).script(vec![held(1), held(0), Ok(plan("0.60.55", "up-to-date"))]);
    let mut screen = Screen::person("y");
    assert_eq!(run(&server, &mut screen, &mut Script::default(), &Options::default()).await, 0);
    assert!(screen.said_has("Waiting for 1 agent to finish its turn."), "{:?}", screen.said);
    assert!(screen.said_has("A command is still running in a terminal. The upgrade goes on when it ends"), "{:?}", screen.said);
    assert!(!screen.said_has("Waiting for 0 agents"), "{:?}", screen.said);
}

#[tokio::test]
async fn it_follows_the_server_through_the_restart_to_the_new_version() {
    let server = Fake::new(plan("0.60.54", "available")).script(vec![
        Ok(at("0.60.54", "downloading", 0, None)),
        Ok(at("0.60.54", "waiting", 2, None)),
        Ok(at("0.60.54", "restarting", 0, None)),
        Err("connection refused".into()),
        Err("connection refused".into()),
        Ok(plan("0.60.55", "up-to-date")),
    ]);
    let mut screen = Screen::person("y");
    let code = run(&server, &mut screen, &mut Script::default(), &Options { version: Some("0.60.55".into()), now: true, ..Options::default() }).await;
    assert_eq!(code, 0);
    assert_eq!(*server.upgrades.borrow(), vec![(Some("0.60.55".to_string()), true)]);
    assert!(screen.said_has("Waiting for 2 agents to finish their turn."));
    assert!(screen.said_has("Upgraded to 0.60.55."));
    assert_eq!(screen.said.iter().filter(|l| l.as_str() == "Restarting the server.").count(), 1, "each change is said once, not each poll: {:?}", screen.said);
}

#[tokio::test]
async fn the_old_version_answering_after_the_server_went_down_is_the_rollback_with_its_reason() {
    let reason = "The upgrade to 0.60.55 did not finish: it did not answer";
    let server = Fake::new(plan("0.60.54", "available")).script(vec![
        Ok(at("0.60.54", "restarting", 0, None)),
        Err("down".into()),
        Ok(at("0.60.54", "ready", 0, Some(reason))),
    ]);
    let mut screen = Screen::default();
    assert_eq!(run(&server, &mut screen, &mut Script::default(), &yes()).await, 1);
    assert!(screen.said_has(reason));
    assert!(screen.said_has("0.60.54 is running again"));
    assert!(!screen.said_has("Upgraded to"));
}

/// The old version learns why from a report its helper writes once it has answered, so the reason comes a little later.
#[tokio::test]
async fn a_rolled_back_upgrade_says_why_once_the_old_version_knows() {
    let line = "The upgrade to 0.60.55 did not finish: 0.60.55 did not answer within 300 seconds. 0.60.54 is running again.";
    let mut told = plan("0.60.54", "available");
    told.failure = Some(line.into());
    let server = Fake::new(plan("0.60.54", "available")).script(vec![
        Ok(at("0.60.54", "restarting", 0, None)),
        Err("down".into()),
        Ok(plan("0.60.54", "available")),
        Ok(plan("0.60.54", "available")),
        Ok(told),
    ]);
    let mut screen = Screen::default();
    assert_eq!(run(&server, &mut screen, &mut Script::default(), &yes()).await, 1);
    assert!(screen.said_has("did not answer within 300 seconds"), "{:?}", screen.said);
    assert_eq!(screen.said.iter().filter(|l| l.contains("is running again")).count(), 1, "{:?}", screen.said);
}

/// With no reason ever given, the watch still ends and says the old version is back.
#[tokio::test]
async fn a_rolled_back_upgrade_with_no_reason_still_ends_the_watch() {
    let mut server = Fake::new(plan("0.60.54", "available")).script(vec![Ok(at("0.60.54", "restarting", 0, None)), Err("down".into())]);
    server.after = Ok(plan("0.60.54", "available"));
    let mut screen = Screen::default();
    assert_eq!(run(&server, &mut screen, &mut Script::default(), &yes()).await, 1);
    assert!(screen.said_has("The upgrade to 0.60.55 did not finish."));
    assert!(screen.said_has("0.60.54 is running again"));
}

#[tokio::test]
async fn a_rollback_that_did_not_happen_waits_for_the_reason_too() {
    let mut told = back("0.60.55");
    told.failure = Some("The rollback to 0.60.54 did not finish: it did not answer".into());
    let server = Fake::new(back("0.60.55")).script(vec![Ok(back("0.60.55")), Ok(going("0.60.55", "restarting", 0, None)), Err("down".into()), Ok(back("0.60.55")), Ok(told)]);
    let mut screen = Screen::default();
    assert_eq!(run(&server, &mut screen, &mut Script::default(), &rollback_options()).await, 1);
    assert!(screen.said_has("it did not answer"), "{:?}", screen.said);
}

#[tokio::test]
async fn check_and_a_run_with_no_terminal_show_why_the_last_upgrade_did_not_finish() {
    let mut failed = plan("0.60.54", "available");
    failed.failure = Some("The upgrade to 0.60.55 did not finish: it did not answer. 0.60.54 is running again.".into());
    for options in [Options { check: true, ..Options::default() }, Options::default()] {
        let mut screen = Screen::default();
        run(&Fake::new(failed.clone()), &mut screen, &mut Script::default(), &options).await;
        assert!(screen.said_has("Last attempt: The upgrade to 0.60.55 did not finish: it did not answer"), "{:?}", screen.said);
    }
}

#[tokio::test]
async fn a_connection_that_drops_while_agents_are_waited_for_is_not_a_rollback() {
    let server = Fake::new(plan("0.60.54", "available")).script(vec![
        Ok(at("0.60.54", "waiting", 1, None)),
        Err("blip".into()),
        Ok(at("0.60.54", "waiting", 1, None)),
        Ok(at("0.60.54", "restarting", 0, None)),
        Err("down".into()),
        Ok(plan("0.60.55", "up-to-date")),
    ]);
    let mut screen = Screen::default();
    assert_eq!(run(&server, &mut screen, &mut Script::default(), &yes()).await, 0);
    assert!(screen.said_has("Waiting for 1 agent to finish its turn."));
    assert!(!screen.said_has("did not finish"));
}

#[tokio::test]
async fn a_run_inside_an_agents_terminal_is_asked_for_and_does_not_upgrade() {
    let mut server = Fake::new(plan("0.60.54", "available"));
    server.upgrade = Ok(UpdateAnswer::Requested { version: "0.60.55".into() });
    let mut screen = Screen::default();
    assert_eq!(run(&server, &mut screen, &mut Script::default(), &yes()).await, 1);
    assert!(screen.said_has("inside an agent's terminal"));
    assert!(screen.said_has("approve it in the page"));
    assert!(screen.said_has("`agentmux update` in their own terminal"));
    assert!(!screen.said_has("Upgrading to"));
}

#[tokio::test]
async fn a_run_the_server_would_not_take_as_the_persons_says_what_it_said() {
    let mut server = Fake::new(plan("0.60.54", "available"));
    server.upgrade = Ok(UpdateAnswer::NotPerson { message: "could not be tied to the person's own terminal".into() });
    let mut screen = Screen::default();
    assert_eq!(run(&server, &mut screen, &mut Script::default(), &yes()).await, 1);
    assert!(screen.said_has("could not be tied to the person's own terminal"));
}

#[tokio::test]
async fn ctrl_c_while_agents_are_waited_for_cancels_the_upgrade_and_not_the_server() {
    let server = Fake::new(plan("0.60.54", "available")).script(vec![Ok(at("0.60.54", "waiting", 1, None))]);
    let mut screen = Screen::default();
    let mut pace = Script(VecDeque::from([Tick::Interrupt]));
    assert_eq!(run(&server, &mut screen, &mut pace, &yes()).await, 1);
    assert!(server.cancelled.get());
    assert!(screen.said_has("Cancelled. The server keeps running"));
}

#[tokio::test]
async fn ctrl_c_after_the_restart_began_stops_watching_and_cancels_nothing() {
    let server = Fake::new(plan("0.60.54", "available")).script(vec![Ok(at("0.60.54", "restarting", 0, None))]);
    let mut screen = Screen::default();
    let mut pace = Script(VecDeque::from([Tick::Interrupt]));
    assert_eq!(run(&server, &mut screen, &mut pace, &yes()).await, 3);
    assert!(!server.cancelled.get());
    assert!(screen.said_has("the upgrade goes on"));
}

#[tokio::test]
async fn a_download_that_failed_is_said_with_its_reason() {
    let server = Fake::new(plan("0.60.54", "available")).script(vec![Ok(at("0.60.54", "failed", 0, Some("the package failed its check")))]);
    let mut screen = Screen::default();
    assert_eq!(run(&server, &mut screen, &mut Script::default(), &yes()).await, 1);
    assert!(screen.said_has("did not start: the package failed its check"));
}

#[tokio::test]
async fn an_upgrade_cancelled_elsewhere_ends_the_watch_but_not_in_the_first_moments() {
    // Just after the server accepted, the download is not recorded yet: the watch goes on.
    let early = Fake::new(plan("0.60.54", "available")).script(vec![Ok(plan("0.60.54", "available")), Ok(plan("0.60.54", "available")), Ok(plan("0.60.55", "up-to-date"))]);
    let mut screen = Screen::default();
    assert_eq!(run(&early, &mut screen, &mut Script::default(), &yes()).await, 0);

    // A download that is gone for good (another tab pressed Cancel) is said.
    let mut gone = Fake::new(plan("0.60.54", "available"));
    gone.after = Ok(plan("0.60.54", "available"));
    let mut screen = Screen::default();
    assert_eq!(run(&gone, &mut screen, &mut Script::default(), &yes()).await, 1);
    assert!(screen.said_has("The upgrade was cancelled."));
}

#[tokio::test]
async fn the_watch_has_an_end() {
    let mut stuck = Fake::new(plan("0.60.54", "available"));
    stuck.after = Ok(at("0.60.54", "waiting", 1, None));
    let mut screen = Screen::default();
    assert_eq!(run(&stuck, &mut screen, &mut Script::default(), &yes()).await, 3);
    assert!(screen.said_has("Still not finished after 30 minutes"));
}

// ---- --rollback ----

fn back(current: &str) -> UpdatePlan {
    UpdatePlan { current: current.into(), state: "up-to-date".into(), install: "headless-user".into(), rollback_to: Some("0.60.54".into()), ..UpdatePlan::default() }
}

fn going(current: &str, state: &str, waiting_for: u32, error: Option<&str>) -> UpdatePlan {
    let rollback = Rollback { version: "0.60.54".into(), state: state.into(), waiting_for, error: error.map(str::to_string) };
    UpdatePlan { rollback: Some(rollback), ..back(current) }
}

fn rollback_options() -> Options {
    Options { rollback: true, yes: true, ..Options::default() }
}

#[tokio::test]
async fn a_rollback_with_nothing_to_go_back_to_says_why_and_asks_nothing() {
    let mut blocked = back("0.60.55");
    blocked.rollback_to = None;
    blocked.rollback_blocked = Some("there is no earlier version to go back to: this install has not been upgraded".into());
    let server = Fake::new(blocked.clone()).script(vec![Ok(blocked)]);
    let mut screen = Screen::default();
    assert_eq!(run(&server, &mut screen, &mut Script::default(), &rollback_options()).await, 1);
    assert!(screen.said_has("Cannot roll back: there is no earlier version"));
    assert!(server.rollbacks.borrow().is_empty());
}

#[tokio::test]
async fn rollback_check_says_where_it_would_go_and_changes_nothing() {
    let server = Fake::new(back("0.60.55")).script(vec![Ok(back("0.60.55"))]);
    let mut screen = Screen::default();
    assert_eq!(run(&server, &mut screen, &mut Script::default(), &Options { rollback: true, check: true, ..Options::default() }).await, 0);
    assert!(screen.said_has("Roll back AgentMux Headless 0.60.55 -> 0.60.54"));
    assert!(server.rollbacks.borrow().is_empty());
}

#[tokio::test]
async fn a_rollback_asks_first_and_a_bare_enter_is_no() {
    let server = Fake::new(back("0.60.55")).script(vec![Ok(back("0.60.55"))]);
    let mut screen = Screen::person("");
    assert_eq!(run(&server, &mut screen, &mut Script::default(), &Options { rollback: true, ..Options::default() }).await, 1);
    assert_eq!(screen.asked, vec!["Go back to 0.60.54 now? [y/N] ".to_string()]);
    assert!(server.rollbacks.borrow().is_empty());
    *server.statuses.borrow_mut() = VecDeque::from([Ok(back("0.60.55"))]);
    let mut screen = Screen::default();
    assert_eq!(run(&server, &mut screen, &mut Script::default(), &Options { rollback: true, ..Options::default() }).await, 3);
    assert!(screen.said_has("Add --yes"));
}

#[tokio::test]
async fn it_follows_a_rollback_through_the_restart_to_the_old_version() {
    let server = Fake::new(back("0.60.55")).script(vec![
        Ok(back("0.60.55")),
        Ok(going("0.60.55", "waiting", 1, None)),
        Ok(going("0.60.55", "restarting", 0, None)),
        Err("down".into()),
        Ok(back("0.60.54")),
    ]);
    let mut screen = Screen::default();
    let options = Options { now: true, ..rollback_options() };
    assert_eq!(run(&server, &mut screen, &mut Script::default(), &options).await, 0);
    assert_eq!(*server.rollbacks.borrow(), vec![true]);
    assert!(screen.said_has("Waiting for 1 agent to finish its turn."));
    assert!(screen.said_has("Rolled back to 0.60.54."));
}

#[tokio::test]
async fn a_rollback_that_did_not_happen_says_what_the_server_said() {
    let mut again = going("0.60.55", "restarting", 0, None);
    again.rollback = None;
    again.failure = Some("The upgrade to 0.60.54 did not finish: it did not answer".into());
    let server = Fake::new(back("0.60.55")).script(vec![Ok(back("0.60.55")), Ok(going("0.60.55", "restarting", 0, None)), Err("down".into()), Ok(again)]);
    let mut screen = Screen::default();
    assert_eq!(run(&server, &mut screen, &mut Script::default(), &rollback_options()).await, 1);
    assert!(screen.said_has("did not finish: it did not answer"));
    assert!(screen.said_has("0.60.55 is running again"));
    assert!(!screen.said_has("Rolled back"));
}

#[tokio::test]
async fn a_rollback_that_could_not_start_says_why() {
    let reason = "The rollback to 0.60.54 did not start: the helper could not be started.";
    let server = Fake::new(back("0.60.55")).script(vec![Ok(back("0.60.55")), Ok(going("0.60.55", "failed", 0, Some(reason)))]);
    let mut screen = Screen::default();
    assert_eq!(run(&server, &mut screen, &mut Script::default(), &rollback_options()).await, 1);
    assert!(screen.said_has(reason));
}

#[tokio::test]
async fn a_rollback_run_inside_an_agents_terminal_is_asked_for_and_does_not_go_back() {
    let mut server = Fake::new(back("0.60.55")).script(vec![Ok(back("0.60.55"))]);
    server.rolled = Ok(UpdateAnswer::RollbackRequested { version: "0.60.54".into() });
    let mut screen = Screen::default();
    assert_eq!(run(&server, &mut screen, &mut Script::default(), &rollback_options()).await, 1);
    assert!(screen.said_has("did not roll back"));
    assert!(screen.said_has("`agentmux update --rollback` in their own terminal"));
    assert!(!screen.said_has("Going back to"));
}

#[tokio::test]
async fn ctrl_c_while_a_rollback_waits_for_agents_cancels_it() {
    let server = Fake::new(back("0.60.55")).script(vec![Ok(back("0.60.55")), Ok(going("0.60.55", "waiting", 2, None))]);
    let mut screen = Screen::default();
    let mut pace = Script(VecDeque::from([Tick::Interrupt]));
    assert_eq!(run(&server, &mut screen, &mut pace, &rollback_options()).await, 1);
    assert!(server.cancelled.get());
    assert!(screen.said_has("Cancelled. The server keeps running"));
}

// ---- Following the server's record after an upgrade ----

fn record(dir: &std::path::Path, key_file: &str, port: u64) -> std::path::PathBuf {
    let path = dir.join("server.json");
    std::fs::write(&path, serde_json::json!({ "pid": 9, "version": "0.60.58", "key_file": key_file, "web_port": port }).to_string()).unwrap();
    path
}

#[test]
fn the_next_ask_uses_the_key_file_and_port_in_the_servers_record_not_the_ones_the_client_started_with() {
    let dir = tempfile::tempdir().unwrap();
    let state = record(dir.path(), "/data/0.60.58/srv-auth-key", 7391);
    let old = Some(std::path::PathBuf::from("/data/0.60.57/srv-auth-key"));
    assert_eq!(follow_record(Some(&state), Some(7390), old), (Some(7391), Some(std::path::PathBuf::from("/data/0.60.58/srv-auth-key"))));
}

#[test]
fn what_the_client_was_given_stands_without_a_usable_record() {
    let dir = tempfile::tempdir().unwrap();
    let given = (Some(7390u16), Some(std::path::PathBuf::from("/data/0.60.57/srv-auth-key")));
    assert_eq!(follow_record(None, given.0, given.1.clone()), given, "no variable");
    assert_eq!(follow_record(Some(&dir.path().join("server.json")), given.0, given.1.clone()), given, "no file");
    std::fs::write(dir.path().join("server.json"), "{ not json").unwrap();
    assert_eq!(follow_record(Some(&dir.path().join("server.json")), given.0, given.1.clone()), given, "not json");
    assert_eq!(follow_record(Some(&record(dir.path(), "", 7391)), given.0, given.1.clone()), given, "no key file");
    assert_eq!(follow_record(Some(&record(dir.path(), "/k", 0)), given.0, given.1.clone()), given, "no port");
    assert_eq!(follow_record(Some(&record(dir.path(), "/k", 70000)), given.0, given.1.clone()), given, "a port that is not one");
}

#[test]
fn the_agentmux_command_sets_the_variable_the_client_reads() {
    let client = include_str!("agentmux_cli/client.rs");
    assert!(client.contains(&format!("\"{STATE_FILE_ENV}\"")), "run_client must set {STATE_FILE_ENV} for the client it runs");
}
