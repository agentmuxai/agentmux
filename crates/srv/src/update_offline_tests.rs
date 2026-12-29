// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use std::cell::RefCell;
use std::collections::VecDeque;
use std::time::Duration;

use super::*;

fn available() -> UpdatePlan {
    UpdatePlan {
        state: "available".into(),
        current: "0.60.55".into(),
        latest: Some("0.60.56".into()),
        install: "headless-user".into(),
        folder: Some("/home/p/.agentmux/headless".into()),
        manager: Some("direct".into()),
        rollback_to: Some("0.60.54".into()),
        ..UpdatePlan::default()
    }
}

/// The machine, with what staging and leaving the plan come to and a note of what was done.
struct Fake {
    plan: UpdatePlan,
    staged: Result<String, String>,
    left: Result<(), String>,
    refusal: Option<String>,
    did: RefCell<Vec<String>>,
}

impl Fake {
    fn new(plan: UpdatePlan) -> Fake {
        Fake { plan, staged: Ok("0.60.56".into()), left: Ok(()), refusal: None, did: RefCell::default() }
    }
}

impl Machine for Fake {
    async fn plan(&self, ask: bool) -> UpdatePlan {
        self.did.borrow_mut().push(format!("plan ask={ask}"));
        self.plan.clone()
    }

    async fn stage(&self, progress: &mut dyn FnMut(&str, u64, u64)) -> Result<String, String> {
        self.did.borrow_mut().push("stage".into());
        progress("downloading", 0, 50_000_000);
        progress("downloading", 12_000_000, 50_000_000);
        progress("downloading", 30_000_000, 50_000_000);
        progress("unpacking", 50_000_000, 50_000_000);
        progress("ready", 50_000_000, 50_000_000);
        self.staged.clone()
    }

    fn refusal(&self) -> Option<String> {
        self.refusal.clone()
    }

    fn leave_plan(&self, to: &str, rollback: bool) -> Result<(), String> {
        self.did.borrow_mut().push(format!("plan {to} rollback={rollback}"));
        self.left.clone()
    }
}

/// The same machine for a Windows service: staged for `agentmux service update` to install.
struct ServiceFake(Fake);

impl Machine for ServiceFake {
    async fn plan(&self, ask: bool) -> UpdatePlan {
        self.0.plan(ask).await
    }

    async fn stage(&self, progress: &mut dyn FnMut(&str, u64, u64)) -> Result<String, String> {
        self.0.stage(progress).await
    }

    fn leave_plan(&self, to: &str, rollback: bool) -> Result<(), String> {
        self.0.leave_plan(to, rollback)
    }

    fn staged_exit(&self) -> i32 {
        OFFLINE_STAGED_SERVICE_EXIT
    }

    fn switch_line(&self) -> &'static str {
        "  service line"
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

fn yes() -> Options {
    Options { yes: true, ..Options::default() }
}

#[tokio::test]
async fn it_stages_the_release_and_leaves_the_plan_for_the_switch() {
    let machine = Fake::new(available());
    let mut screen = Screen::default();
    assert_eq!(run(&machine, &mut screen, &yes()).await, OFFLINE_STAGED_EXIT);
    assert_eq!(*machine.did.borrow(), ["plan ask=true", "stage", "plan 0.60.56 rollback=false"]);
    assert!(screen.said_has("AgentMux Headless 0.60.55 -> 0.60.56"));
    assert!(screen.said_has("No server is running"));
    assert!(screen.said_has("Downloading AgentMux Headless 0.60.56"));
    assert!(screen.said_has("Checking and unpacking it"));
    assert_eq!(screen.said.iter().filter(|l| l.contains("% of 50 MB")).count(), 2, "the download is told at each fifth it passes: 40% and 60%");
}

#[tokio::test]
async fn check_prints_the_plan_and_changes_nothing() {
    let machine = Fake::new(available());
    let mut screen = Screen::default();
    assert_eq!(run(&machine, &mut screen, &Options { check: true, ..Options::default() }).await, 0);
    assert_eq!(*machine.did.borrow(), ["plan ask=true"]);
    assert!(screen.said_has("0.60.55 -> 0.60.56"));
}

#[tokio::test]
async fn it_asks_first_and_a_bare_enter_is_no() {
    let machine = Fake::new(available());
    let mut screen = Screen::person("");
    assert_eq!(run(&machine, &mut screen, &Options::default()).await, 1);
    assert_eq!(screen.asked, ["Upgrade to 0.60.56 now? [y/N] "]);
    assert_eq!(*machine.did.borrow(), ["plan ask=true"]);
    let mut screen = Screen::default();
    assert_eq!(run(&machine, &mut screen, &Options::default()).await, 3);
    assert!(screen.said_has("Add --yes"));
    let mut screen = Screen::person("y");
    assert_eq!(run(&machine, &mut screen, &Options::default()).await, OFFLINE_STAGED_EXIT);
}

#[tokio::test]
async fn what_the_plan_alone_settles_is_said_before_anything_is_downloaded() {
    let mut up_to_date = available();
    up_to_date.state = "up-to-date".into();
    let machine = Fake::new(up_to_date);
    let mut screen = Screen::default();
    assert_eq!(run(&machine, &mut screen, &yes()).await, 0);
    assert!(screen.said_has("is up to date"));
    let mut blocked = available();
    blocked.blocked = Some("AgentMux 0.60.54 is using the shared folder".into());
    let machine = Fake::new(blocked);
    let mut screen = Screen::default();
    assert_eq!(run(&machine, &mut screen, &yes()).await, 1);
    assert!(screen.said_has("shared folder"));
    assert_eq!(*machine.did.borrow(), ["plan ask=true"], "nothing was downloaded");
}

#[tokio::test]
async fn only_the_latest_release_can_be_asked_for() {
    let machine = Fake::new(available());
    let mut screen = Screen::default();
    let wanted = Options { version: Some("0.60.50".into()), ..yes() };
    assert_eq!(run(&machine, &mut screen, &wanted).await, 1);
    assert!(screen.said_has("only the latest release, 0.60.56"));
    assert_eq!(*machine.did.borrow(), ["plan ask=true"]);
    let same = Options { version: Some("0.60.56".into()), ..yes() };
    assert_eq!(run(&machine, &mut Screen::default(), &same).await, OFFLINE_STAGED_EXIT);
}

#[tokio::test]
async fn a_download_that_failed_says_why_and_leaves_no_plan() {
    let mut machine = Fake::new(available());
    machine.staged = Err("the download doesn't match the checksum GitHub lists for it".into());
    let mut screen = Screen::default();
    assert_eq!(run(&machine, &mut screen, &yes()).await, 3);
    assert!(screen.said_has("doesn't match the checksum"));
    assert!(!machine.did.borrow().iter().any(|d| d.starts_with("plan 0.")));
}

#[tokio::test]
async fn a_switch_that_is_refused_when_the_plan_is_made_says_why() {
    let mut machine = Fake::new(available());
    machine.left = Err("AgentMux 0.60.54 is using the shared folder".into());
    let mut screen = Screen::default();
    assert_eq!(run(&machine, &mut screen, &yes()).await, 1);
    assert!(screen.said_has("shared folder"));
}

#[tokio::test]
async fn a_rollback_goes_to_the_recorded_version_without_asking_github() {
    let machine = Fake::new(available());
    let mut screen = Screen::default();
    let options = Options { rollback: true, ..yes() };
    assert_eq!(run(&machine, &mut screen, &options).await, OFFLINE_STAGED_EXIT);
    assert_eq!(*machine.did.borrow(), ["plan ask=false", "plan 0.60.54 rollback=true"]);
    assert!(screen.said_has("Roll back AgentMux Headless 0.60.55 -> 0.60.54"));
}

#[tokio::test]
async fn a_rollback_with_nothing_to_go_back_to_says_why() {
    let mut nothing = available();
    nothing.rollback_to = None;
    nothing.rollback_blocked = Some("there is no earlier version to go back to: this install has not been upgraded".into());
    let machine = Fake::new(nothing);
    let mut screen = Screen::default();
    assert_eq!(run(&machine, &mut screen, &Options { rollback: true, ..yes() }).await, 1);
    assert!(screen.said_has("Cannot roll back: there is no earlier version"));
    let mut screen = Screen::person("n");
    let ask = Options { rollback: true, check: true, ..Options::default() };
    assert_eq!(run(&Fake::new(available()), &mut screen, &ask).await, 0, "--check asks nothing");
}

#[tokio::test]
async fn a_service_is_staged_and_ends_with_its_own_exit_code_and_line() {
    let machine = ServiceFake(Fake::new(available()));
    let mut screen = Screen::default();
    assert_eq!(run(&machine, &mut screen, &yes()).await, OFFLINE_STAGED_SERVICE_EXIT);
    assert!(screen.said_has("service line") && !screen.said_has("No server is running"));
    assert!(machine.0.did.borrow().iter().any(|d| d == "stage"));
}

#[tokio::test]
async fn a_run_that_is_not_shown_to_be_the_persons_only_looks() {
    let machine = Fake { refusal: Some("not the person's".into()), ..Fake::new(available()) };
    for options in [yes(), Options { rollback: true, ..yes() }] {
        let mut screen = Screen::person("y");
        assert_eq!(run(&machine, &mut screen, &options).await, 1);
        assert_eq!(screen.said, ["agentmux update: not the person's"]);
        assert!(screen.asked.is_empty() && machine.did.borrow().is_empty(), "nothing is asked, downloaded or left");
    }
    for rollback in [false, true] {
        let mut screen = Screen::default();
        assert_eq!(run(&machine, &mut screen, &Options { check: true, rollback, ..Options::default() }).await, 0);
        assert!(!screen.said_has("not the person's"), "looking is open to every run");
    }
    assert!(machine.did.borrow().iter().all(|did| did.starts_with("plan ask=")));
}
