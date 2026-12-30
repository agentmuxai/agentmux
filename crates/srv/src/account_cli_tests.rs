// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use std::cell::RefCell;
use std::collections::VecDeque;
use std::time::Duration;

use super::*;

fn standing_of(connected: bool, email: &str, login_state: &str) -> AccountAnswer {
    AccountAnswer::Status {
        offered: true,
        connected,
        email: Some(email.to_string()).filter(|e| !e.is_empty()),
        needs_reauth: false,
        login_state: login_state.to_string(),
        login_error: None,
    }
}

fn failed(why: &str) -> AccountAnswer {
    AccountAnswer::Status { offered: true, connected: false, email: None, needs_reauth: false, login_state: "failed".into(), login_error: Some(why.into()) }
}

/// A server that answers `status` from a script (then the last one again) and records what else it was asked.
struct Fake {
    statuses: RefCell<VecDeque<Result<AccountAnswer, String>>>,
    last: RefCell<Option<Result<AccountAnswer, String>>>,
    begin: Result<AccountAnswer, String>,
    /// What a pasted code is answered with.
    code: Result<AccountAnswer, String>,
    disconnect: Result<AccountAnswer, String>,
    asked: RefCell<Vec<(String, Option<String>)>>,
}

impl Fake {
    fn new(statuses: Vec<Result<AccountAnswer, String>>) -> Fake {
        Fake {
            statuses: RefCell::new(statuses.into()),
            last: RefCell::default(),
            begin: Ok(AccountAnswer::Begun { url: "https://auth.example.test/authorize?x=1".into() }),
            code: Ok(AccountAnswer::CodeTaken),
            disconnect: Ok(AccountAnswer::SignedOut { sign_out_url: None, not_revoked: None }),
            asked: RefCell::default(),
        }
    }

    fn did(&self, action: &str) -> usize {
        self.asked.borrow().iter().filter(|(a, _)| a == action).count()
    }
}

impl AccountServer for Fake {
    async fn ask(&self, action: &str, value: Option<&str>) -> Result<AccountAnswer, String> {
        self.asked.borrow_mut().push((action.to_string(), value.map(str::to_string)));
        match action {
            "status" => {
                let next = self.statuses.borrow_mut().pop_front();
                match next {
                    Some(n) => {
                        *self.last.borrow_mut() = Some(n.clone());
                        n
                    }
                    None => self.last.borrow().clone().unwrap_or_else(|| Err("no more answers".into())),
                }
            }
            "begin" => self.begin.clone(),
            "code" => self.code.clone(),
            "disconnect" => self.disconnect.clone(),
            _ => Ok(AccountAnswer::Cancelled { waiting: true }),
        }
    }
}

#[derive(Default)]
struct Screen {
    terminal: bool,
    said: Vec<String>,
    asked: Vec<String>,
    answers: VecDeque<String>,
    opened: Vec<String>,
    can_open: bool,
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
    async fn open_browser(&mut self, url: &str) -> bool {
        self.opened.push(url.to_string());
        self.can_open
    }
}

impl Screen {
    fn person(answer: &str) -> Screen {
        Screen { terminal: true, answers: VecDeque::from([answer.to_string()]), ..Screen::default() }
    }

    /// A person who pastes the code the sign-in page showed them.
    fn pasting() -> Screen {
        Screen::person("the-code")
    }

    fn said_has(&self, text: &str) -> bool {
        self.said.iter().any(|l| l.contains(text))
    }
}

#[derive(Default)]
struct Script(VecDeque<Tick>);

impl Pace for Script {
    async fn tick(&mut self) -> Tick {
        self.0.pop_front().unwrap_or(Tick::Next)
    }
}

fn sign_in() -> Action {
    Action::SignIn { provider: None, print: false }
}

#[tokio::test]
async fn status_says_plainly_whether_an_account_is_connected() {
    for (answer, says) in [
        (standing_of(true, "pat@example.test", "idle"), "connected: the AgentMux account pat@example.test"),
        (standing_of(false, "", "idle"), "not connected (`agentmux account sign-in` connects one)"),
        (standing_of(false, "", "waiting"), "a sign-in is waiting for the browser"),
        (AccountAnswer::Status { offered: false, connected: false, email: None, needs_reauth: false, login_state: "idle".into(), login_error: None }, "not offered on this server"),
        (AccountAnswer::Status { offered: true, connected: true, email: None, needs_reauth: true, login_state: "idle".into(), login_error: None }, "needs signing in again"),
    ] {
        let server = Fake::new(vec![Ok(answer)]);
        let mut screen = Screen::default();
        assert_eq!(run(&server, &mut screen, &mut Script::default(), &Action::Status { json: false }).await, 0);
        assert!(screen.said_has(says), "{says}: {:?}", screen.said);
    }
}

#[tokio::test]
async fn status_as_json_is_the_servers_answer_on_one_line() {
    let server = Fake::new(vec![Ok(standing_of(true, "pat@example.test", "idle"))]);
    let mut screen = Screen::default();
    assert_eq!(run(&server, &mut screen, &mut Script::default(), &Action::Status { json: true }).await, 0);
    let v: serde_json::Value = serde_json::from_str(&screen.said[0]).unwrap();
    assert_eq!((v["result"].as_str(), v["connected"].as_bool(), v["email"].as_str()), (Some("status"), Some(true), Some("pat@example.test")));
}

#[tokio::test]
async fn a_server_that_does_not_answer_is_could_not() {
    let server = Fake::new(vec![Err("cannot reach the server".into())]);
    let mut screen = Screen::default();
    assert_eq!(run(&server, &mut screen, &mut Script::default(), &Action::Status { json: false }).await, 3);
    assert!(screen.said_has("cannot reach the server"));
}

#[tokio::test]
async fn sign_in_prints_the_address_opens_it_and_ends_when_the_server_says_connected() {
    let server = Fake::new(vec![Ok(standing_of(false, "", "idle")), Ok(standing_of(false, "", "waiting")), Ok(standing_of(true, "pat@example.test", "idle"))]);
    let mut screen = Screen { can_open: true, ..Screen::pasting() };
    let action = Action::SignIn { provider: Some("Google".into()), print: false };
    assert_eq!(run(&server, &mut screen, &mut Script::default(), &action).await, 0);
    assert_eq!(screen.asked, ["Code: "]);
    assert_eq!(server.asked.borrow().iter().find(|(a, _)| a == "code").unwrap().1.as_deref(), Some("the-code"));
    assert_eq!(screen.opened, ["https://auth.example.test/authorize?x=1"]);
    assert!(screen.said_has("https://auth.example.test/authorize?x=1") && screen.said_has("Connected: the AgentMux account pat@example.test."));
    assert_eq!(server.asked.borrow().iter().find(|(a, _)| a == "begin").unwrap().1.as_deref(), Some("Google"));
}

#[tokio::test]
async fn sign_in_with_print_opens_no_browser() {
    let server = Fake::new(vec![Ok(standing_of(false, "", "idle")), Ok(standing_of(true, "pat@example.test", "idle"))]);
    let mut screen = Screen { can_open: true, ..Screen::pasting() };
    assert_eq!(run(&server, &mut screen, &mut Script::default(), &Action::SignIn { provider: None, print: true }).await, 0);
    assert!(screen.opened.is_empty() && screen.said_has("https://auth.example.test/authorize?x=1"));
}

#[tokio::test]
async fn sign_in_says_so_when_one_is_already_connected_and_starts_nothing() {
    let server = Fake::new(vec![Ok(standing_of(true, "pat@example.test", "idle"))]);
    let mut screen = Screen::default();
    assert_eq!(run(&server, &mut screen, &mut Script::default(), &sign_in()).await, 0);
    assert!(screen.said_has("Already connected") && server.did("begin") == 0);
}

#[tokio::test]
async fn sign_in_reports_why_it_failed() {
    let server = Fake::new(vec![Ok(standing_of(false, "", "idle")), Ok(failed("Cognito returned error: access_denied"))]);
    let mut screen = Screen::pasting();
    assert_eq!(run(&server, &mut screen, &mut Script::default(), &sign_in()).await, 1);
    assert!(screen.said_has("did not complete: Cognito returned error: access_denied"));
}

#[tokio::test]
async fn a_sign_in_the_server_would_not_start_ends_at_once() {
    let mut server = Fake::new(vec![Ok(standing_of(false, "", "idle"))]);
    server.begin = Ok(AccountAnswer::Unavailable { message: "AgentMux Cloud sign-in isn't configured".into() });
    let mut screen = Screen::default();
    assert_eq!(run(&server, &mut screen, &mut Script::default(), &sign_in()).await, 1);
    assert!(screen.said_has("isn't configured"));
    server.begin = Ok(AccountAnswer::NotPerson { message: "nothing was changed".into() });
    let mut screen = Screen::default();
    assert_eq!(run(&server, &mut screen, &mut Script::default(), &sign_in()).await, 1);
    assert!(screen.said_has("nothing was changed"));
}

#[tokio::test]
async fn a_server_that_does_not_offer_the_sign_in_is_not_asked_to_start_one() {
    let off = AccountAnswer::Status { offered: false, connected: false, email: None, needs_reauth: false, login_state: "idle".into(), login_error: None };
    let server = Fake::new(vec![Ok(off)]);
    let mut screen = Screen::default();
    assert_eq!(run(&server, &mut screen, &mut Script::default(), &sign_in()).await, 1);
    assert!(screen.said_has("not offered") && server.did("begin") == 0);
}

#[tokio::test]
async fn ctrl_c_cancels_the_sign_in_on_the_server() {
    let server = Fake::new(vec![Ok(standing_of(false, "", "idle")), Ok(standing_of(false, "", "waiting"))]);
    let mut screen = Screen::pasting();
    let mut pace = Script(VecDeque::from([Tick::Next, Tick::Interrupt]));
    assert_eq!(run(&server, &mut screen, &mut pace, &sign_in()).await, 1);
    assert_eq!(server.did("cancel"), 1);
    assert!(screen.said_has("Cancelled"));
}

#[tokio::test]
async fn a_sign_in_that_never_ends_is_cancelled_at_the_limit() {
    let server = Fake::new(vec![Ok(standing_of(false, "", "idle")), Ok(standing_of(false, "", "waiting"))]);
    let mut screen = Screen::pasting();
    assert_eq!(run(&server, &mut screen, &mut Script::default(), &sign_in()).await, 3);
    assert_eq!(server.did("cancel"), 1);
    assert!(screen.said_has("did not finish in time"));
}

#[tokio::test]
async fn a_sign_in_with_no_code_pasted_is_cancelled() {
    let server = Fake::new(vec![Ok(standing_of(false, "", "idle"))]);
    let mut screen = Screen::default();
    assert_eq!(run(&server, &mut screen, &mut Script::default(), &sign_in()).await, 1);
    assert_eq!((server.did("code"), server.did("cancel")), (0, 1));
    assert!(screen.said_has("No code was taken"));
}

#[tokio::test]
async fn a_code_that_is_not_taken_is_asked_again_a_few_times_then_the_sign_in_is_cancelled() {
    let mut server = Fake::new(vec![Ok(standing_of(false, "", "idle"))]);
    server.code = Ok(AccountAnswer::Unavailable { message: "that does not look like a sign-in code".into() });
    let mut screen = Screen { terminal: true, answers: VecDeque::from(["a b".to_string(), "c d".to_string(), "e f".to_string(), "g".to_string()]), ..Screen::default() };
    assert_eq!(run(&server, &mut screen, &mut Script::default(), &sign_in()).await, 1);
    assert_eq!((server.did("code"), server.did("cancel")), (3, 1));
    assert!(screen.said_has("does not look like a sign-in code"));
}

#[tokio::test]
async fn a_blink_of_the_connection_does_not_end_the_wait() {
    let server = Fake::new(vec![Ok(standing_of(false, "", "idle")), Err("socket closed".into()), Ok(standing_of(true, "pat@example.test", "idle"))]);
    let mut screen = Screen::pasting();
    assert_eq!(run(&server, &mut screen, &mut Script::default(), &sign_in()).await, 0);
}

#[tokio::test]
async fn sign_out_asks_first_and_does_nothing_on_no() {
    let server = Fake::new(vec![Ok(standing_of(true, "pat@example.test", "idle"))]);
    let mut screen = Screen::person("n");
    assert_eq!(run(&server, &mut screen, &mut Script::default(), &Action::SignOut { yes: false }).await, 1);
    assert!(screen.asked[0].contains("pat@example.test") && server.did("disconnect") == 0 && screen.said_has("Nothing was changed"));
    let server = Fake::new(vec![Ok(standing_of(true, "pat@example.test", "idle"))]);
    let mut screen = Screen::person("y");
    assert_eq!(run(&server, &mut screen, &mut Script::default(), &Action::SignOut { yes: false }).await, 0);
    assert_eq!(server.did("disconnect"), 1);
    assert!(screen.said_has("Signed out"));
}

#[tokio::test]
async fn sign_out_opens_the_sign_out_page_for_a_person_and_only_prints_it_otherwise() {
    let page = "https://auth.example.test/logout?client_id=c";
    for (at_a_terminal, opened) in [(true, 1), (false, 0)] {
        let mut server = Fake::new(vec![Ok(standing_of(true, "pat@example.test", "idle"))]);
        server.disconnect = Ok(AccountAnswer::SignedOut { sign_out_url: Some(page.into()), not_revoked: Some("the sign-in service did not answer in time".into()) });
        let mut screen = Screen { terminal: at_a_terminal, can_open: true, ..Screen::default() };
        assert_eq!(run(&server, &mut screen, &mut Script::default(), &Action::SignOut { yes: true }).await, 0);
        assert_eq!(screen.opened.len(), opened);
        assert!(screen.said_has(page) && screen.said_has("was not revoked: the sign-in service did not answer in time"), "{:?}", screen.said);
    }
}

#[tokio::test]
async fn sign_out_without_a_terminal_needs_yes_and_with_yes_asks_nothing() {
    let server = Fake::new(vec![Ok(standing_of(true, "pat@example.test", "idle"))]);
    let mut screen = Screen::default();
    assert_eq!(run(&server, &mut screen, &mut Script::default(), &Action::SignOut { yes: false }).await, 3);
    assert_eq!(server.did("disconnect"), 0);
    let server = Fake::new(vec![Ok(standing_of(true, "pat@example.test", "idle"))]);
    let mut screen = Screen::default();
    assert_eq!(run(&server, &mut screen, &mut Script::default(), &Action::SignOut { yes: true }).await, 0);
    assert!(screen.asked.is_empty() && server.did("disconnect") == 1);
}

#[tokio::test]
async fn sign_out_with_no_account_says_so_and_asks_nothing() {
    let server = Fake::new(vec![Ok(standing_of(false, "", "idle"))]);
    let mut screen = Screen::person("y");
    assert_eq!(run(&server, &mut screen, &mut Script::default(), &Action::SignOut { yes: false }).await, 0);
    assert!(screen.said_has("No AgentMux account is connected") && screen.asked.is_empty());
    // A sign-in that holds only a refresh token reads as not connected: the server's idempotent sign-out is asked anyway.
    assert_eq!(server.did("disconnect"), 1);
}

#[tokio::test]
async fn clearing_another_gateways_state_still_says_what_was_not_revoked() {
    let mut server = Fake::new(vec![Ok(standing_of(false, "", "other_gateway"))]);
    server.disconnect = Ok(AccountAnswer::SignedOut { sign_out_url: None, not_revoked: Some("for staging, the sign-in service could not be reached".into()) });
    let mut screen = Screen::default();
    assert_eq!(run(&server, &mut screen, &mut Script::default(), &Action::SignOut { yes: true }).await, 0);
    assert!(screen.said_has("Cleared.") && screen.said_has("was not revoked: for staging, the sign-in service could not be reached"), "{:?}", screen.said);
}

#[tokio::test]
async fn a_sign_out_the_server_cannot_do_says_so_even_when_no_account_shows() {
    let mut server = Fake::new(vec![Ok(standing_of(false, "", "idle"))]);
    server.disconnect = Ok(AccountAnswer::Unavailable { message: "the keychain is locked".into() });
    let mut screen = Screen::default();
    assert_eq!(run(&server, &mut screen, &mut Script::default(), &Action::SignOut { yes: true }).await, 1);
    assert!(screen.said_has("the keychain is locked") && !screen.said_has("No AgentMux account"));
}

#[tokio::test]
async fn a_cancelled_sign_in_again_is_not_a_success_while_the_account_still_needs_it() {
    let needs_it = AccountAnswer::Status { offered: true, connected: true, email: Some("pat@example.test".into()), needs_reauth: true, login_state: "idle".into(), login_error: None };
    let waiting = AccountAnswer::Status { offered: true, connected: true, email: Some("pat@example.test".into()), needs_reauth: true, login_state: "waiting".into(), login_error: None };
    let server = Fake::new(vec![Ok(needs_it.clone()), Ok(waiting), Ok(needs_it)]);
    let mut screen = Screen::pasting();
    assert_eq!(run(&server, &mut screen, &mut Script::default(), &sign_in()).await, 1);
    assert!(screen.said_has("still needs signing in again") && !screen.said_has("Connected:"));
}

#[tokio::test]
async fn a_start_that_failed_on_the_way_ends_whatever_it_began() {
    let mut server = Fake::new(vec![Ok(standing_of(false, "", "idle"))]);
    server.begin = Err("could not reach the server".into());
    let mut screen = Screen::default();
    assert_eq!(run(&server, &mut screen, &mut Script::default(), &sign_in()).await, 3);
    assert_eq!(server.did("cancel"), 1);
    assert!(screen.said_has("could not reach the server"));
}

#[tokio::test]
async fn an_agents_run_that_the_server_would_not_obey_is_told_so() {
    let mut server = Fake::new(vec![Ok(standing_of(true, "", "idle"))]);
    server.disconnect = Ok(AccountAnswer::NotPerson { message: "nothing was changed".into() });
    let mut screen = Screen::default();
    assert_eq!(run(&server, &mut screen, &mut Script::default(), &Action::SignOut { yes: true }).await, 1);
    assert!(screen.said_has("nothing was changed") && !screen.said_has("Signed out"));
}
