// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The helper's work: the status poller, the browser sign-in flow and the action handlers.

use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::Arc;
use std::time::{Duration, Instant};

use agentmux_local_proof::sync::Entry;

use super::auth::Auth;
use super::menu::{CANCEL_SIGNIN, CONFIRM_SIGNIN, OPEN_BROWSER, RESTART_UPDATE, STOP_HEADLESS};
use super::state::{Choice, PollOutcome, Shared};
use crate::ActionReceiver;

/// The sign-in steps' timings (a test passes tiny ones).
#[derive(Debug, Clone, Copy)]
pub struct SignInTimings {
    pub poll: Duration,
    pub enter_limit: Duration,
    pub confirm_limit: Duration,
}

impl Default for SignInTimings {
    fn default() -> Self {
        SignInTimings {
            poll: Duration::from_millis(500),
            enter_limit: Duration::from_secs(60),
            confirm_limit: Duration::from_secs(60),
        }
    }
}

pub const NO_BROWSER_NOTICE: &str = "Could not open a browser. Run `agentmux open --print` in a terminal.";
pub const CONFIRM_TIMEOUT_NOTICE: &str = "Sign-in timed out. Open in browser again.";
const STOP_FAILED_NOTICE: &str = "Could not stop AgentMux Headless.";

/// Wait for the browser to enter the code and show its phrase (up to the entry limit).
pub fn wait_for_phrase(auth: &dyn Auth, code: &str, timings: SignInTimings) -> Option<String> {
    let started = Instant::now();
    loop {
        match auth.entry(code) {
            Ok(Entry::Entered(phrase)) => return Some(phrase),
            Ok(Entry::Unused) => {
                let elapsed = started.elapsed();
                if elapsed >= timings.enter_limit {
                    return None;
                }
                std::thread::sleep(timings.poll.min(timings.enter_limit - elapsed));
            }
            _ => return None,
        }
    }
}

/// Show the phrase, wait for Confirm/Cancel (or the timeout), and send the answer to the server.
pub fn confirm_phrase(shared: &Shared, auth: &dyn Auth, code: &str, phrase: &str, timings: SignInTimings) {
    let (tx, rx) = mpsc::channel();
    shared.show_phrase(code, phrase, tx);
    shared.refresh();
    let notice = match rx.recv_timeout(timings.confirm_limit) {
        Ok(Choice::Confirm) => match auth.answer(code, true) {
            Ok(true) => None,
            Ok(false) => Some("That page was no longer waiting. Open in browser again.".to_string()),
            Err(e) => Some(format!("Could not confirm the sign-in: {e}")),
        },
        Ok(Choice::Cancel) => {
            let _ = auth.answer(code, false);
            None
        }
        Err(RecvTimeoutError::Timeout) => {
            let _ = auth.answer(code, false);
            Some(CONFIRM_TIMEOUT_NOTICE.to_string())
        }
        Err(RecvTimeoutError::Disconnected) => None,
    };
    shared.finish_signin(notice);
    shared.refresh();
}

fn finish_with_notice(shared: &Shared, notice: String) {
    shared.finish_signin(Some(notice));
    shared.refresh();
}

/// One complete **Open in browser** attempt: mint a code, open the browser, wait for the phrase,
/// wait for the person's confirm/cancel, and send their answer. Runs on a worker thread.
pub fn run_signin(shared: Arc<Shared>, auth: Arc<dyn Auth>, timings: SignInTimings) {
    shared.refresh();
    let code = match auth.mint_code() {
        Ok(code) => code,
        Err(e) => return finish_with_notice(&shared, format!("Could not start sign-in: {e}")),
    };
    let url = auth.sign_in_url(&code);
    if auth.open_browser(&url).is_err() {
        return finish_with_notice(&shared, NO_BROWSER_NOTICE.to_string());
    }
    let Some(phrase) = wait_for_phrase(&*auth, &code, timings) else {
        shared.finish_signin(None);
        shared.refresh();
        return;
    };
    confirm_phrase(&shared, &*auth, &code, &phrase, timings);
}

/// One status poll, updating the shared status line and update line. Returns `(outcome, visible change)`.
pub fn poll_once(shared: &Shared, auth: &dyn Auth) -> (PollOutcome, bool) {
    let health = auth.health();
    let health_ok = health.is_ok();
    let (outcome, mut changed) = shared.apply_health(health);
    if health_ok {
        changed |= shared.apply_update_status(auth.update_status());
    }
    (outcome, changed)
}

/// Poll the server until the helper exits or the server has been gone past its grace.
pub fn poll_loop(shared: Arc<Shared>, auth: Arc<dyn Auth>, interval: Duration) {
    loop {
        if shared.is_exiting() {
            return;
        }
        let (outcome, changed) = poll_once(&shared, &*auth);
        if changed || outcome == PollOutcome::Exit {
            shared.refresh();
        }
        if outcome == PollOutcome::Exit {
            shared.request_exit();
            return;
        }
        if shared.wait_for_exit_timeout(interval) {
            return;
        }
    }
}

/// Stop the server the way `agentmux stop` does (the signed `/auth/shutdown` channel) and exit.
pub fn stop_server(shared: Arc<Shared>, auth: Arc<dyn Auth>) {
    match auth.shutdown() {
        Ok(true) => shared.request_exit(),
        _ => {
            shared.stop_failed(STOP_FAILED_NOTICE.to_string());
            shared.refresh();
        }
    }
}

/// Ask the server to start the staged Headless upgrade. Runs on a worker thread; on success the
/// menu keeps the updating line until the server stops (the helper then exits); a refusal shows
/// its reason and keeps the icon.
pub fn run_update(shared: Arc<Shared>, auth: Arc<dyn Auth>, version: String) {
    match auth.start_update(&version) {
        Ok(()) => shared.refresh(),
        Err(reason) => {
            shared.update_failed(reason);
            shared.refresh();
        }
    }
}

/// Handle one menu action id from the tray backend.
pub fn handle_action(action: &str, shared: &Arc<Shared>, auth: &Arc<dyn Auth>, timings: SignInTimings) {
    match action {
        OPEN_BROWSER => {
            if shared.begin_signin() {
                shared.refresh();
                let (shared, auth) = (shared.clone(), auth.clone());
                let _ = std::thread::Builder::new()
                    .name("agentmux-tray-signin".into())
                    .spawn(move || run_signin(shared, auth, timings));
            }
        }
        CONFIRM_SIGNIN => {
            if let Some(tx) = shared.choice_sender() {
                let _ = tx.send(Choice::Confirm);
            }
        }
        CANCEL_SIGNIN => {
            if let Some(tx) = shared.choice_sender() {
                let _ = tx.send(Choice::Cancel);
            }
        }
        RESTART_UPDATE => {
            if let Some(version) = shared.begin_update() {
                shared.refresh();
                let (shared, auth) = (shared.clone(), auth.clone());
                let _ = std::thread::Builder::new()
                    .name("agentmux-tray-update".into())
                    .spawn(move || run_update(shared, auth, version));
            }
        }
        STOP_HEADLESS => {
            if shared.begin_stop() {
                shared.refresh();
                let (shared, auth) = (shared.clone(), auth.clone());
                let _ = std::thread::Builder::new().name("agentmux-tray-stop".into()).spawn(move || stop_server(shared, auth));
            }
        }
        _ => {}
    }
}

/// Drain the tray action ids until the helper exits.
pub fn action_loop(rx: ActionReceiver, shared: Arc<Shared>, auth: Arc<dyn Auth>, timings: SignInTimings) {
    loop {
        match rx.recv_timeout(Duration::from_millis(100)) {
            Ok(action) => handle_action(&action, &shared, &auth, timings),
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return,
        }
        if shared.is_exiting() {
            return;
        }
    }
}

/// The server holds the write end of our stdin: EOF (or a line) means it stopped or asked us to quit.
pub fn watch_stdin(shared: Arc<Shared>) {
    use std::io::Read;
    let mut buf = [0u8; 32];
    loop {
        match std::io::stdin().read(&mut buf) {
            Ok(0) | Err(_) => break,
            Ok(_) => break, // the server asked us to quit (or wrote something): end the helper
        }
    }
    shared.request_exit();
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::helper::args::{HelperArgs, DEFAULT_CHANNEL};
    use crate::helper::auth::{Health, UpdateDownload, UpdateStatus};
    use crate::helper::menu::RESTART_UPDATE;
    use crate::MenuEntry;
    use std::path::PathBuf;
    use std::sync::Mutex;

    type AnswerLog = Vec<(String, bool)>;

    struct FakeAuth {
        entries: Mutex<Vec<Result<Entry, String>>>,
        answers: Mutex<AnswerLog>,
        codes: Mutex<Vec<String>>,
        open: Mutex<Result<(), String>>,
        health: Mutex<Result<Health, String>>,
        update: Mutex<Result<UpdateStatus, String>>,
        start_update: Mutex<Result<(), String>>,
        started_updates: Mutex<Vec<String>>,
        shutdown: Mutex<Result<bool, String>>,
        opened: Mutex<Vec<String>>,
    }

    impl FakeAuth {
        fn ok() -> Arc<FakeAuth> {
            Arc::new(FakeAuth {
                entries: Mutex::new(Vec::new()),
                answers: Mutex::new(Vec::new()),
                codes: Mutex::new(Vec::new()),
                open: Mutex::new(Ok(())),
                health: Mutex::new(Ok(Health { status: "ok".into(), working: 0 })),
                update: Mutex::new(Ok(UpdateStatus::default())),
                start_update: Mutex::new(Ok(())),
                started_updates: Mutex::new(Vec::new()),
                shutdown: Mutex::new(Ok(true)),
                opened: Mutex::new(Vec::new()),
            })
        }
        fn with_entries(self: &Arc<Self>, entries: Vec<Result<Entry, String>>) -> Arc<FakeAuth> {
            *self.entries.lock().unwrap() = entries;
            self.clone()
        }
        fn with_staged_update(self: &Arc<Self>, version: &str) -> Arc<FakeAuth> {
            *self.update.lock().unwrap() = Ok(UpdateStatus {
                state: "available".into(),
                latest: Some(version.into()),
                can_download: true,
                download_blocked: None,
                download: Some(UpdateDownload { version: version.into(), state: "ready".into(), error: None }),
            });
            self.clone()
        }
    }

    impl Auth for FakeAuth {
        fn sign_in_url(&self, code: &str) -> String {
            format!("http://127.0.0.1:7380/auth/enter#{code}")
        }
        fn mint_code(&self) -> Result<String, String> {
            let code = format!("code-{}", self.codes.lock().unwrap().len() + 1);
            self.codes.lock().unwrap().push(code.clone());
            Ok(code)
        }
        fn entry(&self, _code: &str) -> Result<Entry, String> {
            let mut entries = self.entries.lock().unwrap();
            if entries.len() > 1 {
                entries.remove(0)
            } else {
                entries.pop().unwrap_or(Ok(Entry::Unused))
            }
        }
        fn answer(&self, code: &str, accept: bool) -> Result<bool, String> {
            self.answers.lock().unwrap().push((code.to_string(), accept));
            Ok(true)
        }
        fn health(&self) -> Result<Health, String> {
            self.health.lock().unwrap().clone()
        }
        fn update_status(&self) -> Result<UpdateStatus, String> {
            self.update.lock().unwrap().clone()
        }
        fn start_update(&self, version: &str) -> Result<(), String> {
            self.started_updates.lock().unwrap().push(version.to_string());
            self.start_update.lock().unwrap().clone()
        }
        fn shutdown(&self) -> Result<bool, String> {
            self.shutdown.lock().unwrap().clone()
        }
        fn open_browser(&self, url: &str) -> Result<(), String> {
            self.opened.lock().unwrap().push(url.to_string());
            self.open.lock().unwrap().clone()
        }
    }

    fn args() -> HelperArgs {
        HelperArgs {
            port: 7380,
            key_file: PathBuf::from("/k"),
            channel: DEFAULT_CHANNEL.into(),
            home: PathBuf::from("/h"),
            version: "1.2.3".into(),
            login_start: false,
        }
    }

    fn running() -> Arc<Shared> {
        let shared = Arc::new(Shared::new(args()));
        shared.apply_health(Ok(Health { status: "ok".into(), working: 0 }));
        shared
    }

    fn fast() -> SignInTimings {
        SignInTimings { poll: Duration::from_millis(1), enter_limit: Duration::from_millis(100), confirm_limit: Duration::from_millis(100) }
    }

    fn labels(shared: &Shared) -> Vec<String> {
        shared.menu_entries().into_iter().filter_map(|e| match e { MenuEntry::Item { label, .. } => Some(label), _ => None }).collect()
    }

    #[test]
    fn open_in_browser_confirm_sends_the_answer_and_clears_the_transient_rows() {
        let auth = FakeAuth::ok().with_entries(vec![Ok(Entry::Entered("kela-mivo".into()))]);
        let shared = running();
        assert!(shared.begin_signin());
        let auth2 = auth.clone();
        let shared2 = shared.clone();
        let timing = fast();
        let worker = std::thread::spawn(move || run_signin(shared2, auth2, timing));
        while shared.pending().is_none() {
            std::thread::sleep(Duration::from_millis(2));
        }
        assert!(labels(&shared).contains(&"Confirm browser sign-in: kela-mivo".to_string()));
        shared.choice_sender().unwrap().send(Choice::Confirm).unwrap();
        worker.join().unwrap();
        assert_eq!(*auth.answers.lock().unwrap(), vec![("code-1".to_string(), true)]);
        assert!(shared.pending().is_none());
        assert!(!labels(&shared).iter().any(|l| l.starts_with("Confirm browser sign-in")));
        assert_eq!(*auth.opened.lock().unwrap(), vec!["http://127.0.0.1:7380/auth/enter#code-1"]);
    }

    #[test]
    fn cancel_sends_accept_false_and_signs_nothing_in() {
        let auth = FakeAuth::ok().with_entries(vec![Ok(Entry::Entered("kela-mivo".into()))]);
        let shared = running();
        assert!(shared.begin_signin());
        let auth2 = auth.clone();
        let shared2 = shared.clone();
        let timing = fast();
        let worker = std::thread::spawn(move || run_signin(shared2, auth2, timing));
        while shared.pending().is_none() {
            std::thread::sleep(Duration::from_millis(2));
        }
        shared.choice_sender().unwrap().send(Choice::Cancel).unwrap();
        worker.join().unwrap();
        assert_eq!(*auth.answers.lock().unwrap(), vec![("code-1".to_string(), false)]);
        assert!(shared.pending().is_none());
    }

    #[test]
    fn a_confirm_timeout_discards_the_pending_session_and_says_so() {
        let auth = FakeAuth::ok().with_entries(vec![Ok(Entry::Entered("kela-mivo".into()))]);
        let shared = running();
        assert!(shared.begin_signin());
        run_signin(shared.clone(), auth.clone(), SignInTimings { poll: Duration::from_millis(1), enter_limit: Duration::from_millis(50), confirm_limit: Duration::from_millis(20) });
        assert_eq!(*auth.answers.lock().unwrap(), vec![("code-1".to_string(), false)]);
        assert!(shared.pending().is_none());
        assert!(labels(&shared).contains(&CONFIRM_TIMEOUT_NOTICE.to_string()));
    }

    #[test]
    fn no_browser_shows_the_notice_and_tells_the_person_to_run_open_print() {
        let auth = FakeAuth::ok();
        *auth.open.lock().unwrap() = Err("no launcher".into());
        let shared = running();
        assert!(shared.begin_signin());
        run_signin(shared.clone(), auth.clone(), fast());
        assert!(labels(&shared).contains(&NO_BROWSER_NOTICE.to_string()));
        assert!(auth.answers.lock().unwrap().is_empty(), "nothing was confirmed");
        assert!(shared.pending().is_none());
    }

    #[test]
    fn a_browser_that_never_enters_the_code_ends_the_attempt_quietly() {
        let auth = FakeAuth::ok().with_entries(vec![Ok(Entry::Unused)]);
        let shared = running();
        assert!(shared.begin_signin());
        run_signin(shared.clone(), auth.clone(), SignInTimings { poll: Duration::from_millis(1), enter_limit: Duration::from_millis(5), confirm_limit: Duration::from_millis(5) });
        assert!(shared.pending().is_none());
        assert!(auth.answers.lock().unwrap().is_empty());
    }

    #[test]
    fn stop_calls_the_shutdown_channel_and_exits_the_helper() {
        let auth = FakeAuth::ok();
        let shared = running();
        assert!(shared.begin_stop());
        let auth2 = auth.clone();
        let shared2 = shared.clone();
        std::thread::spawn(move || stop_server(shared2, auth2)).join().unwrap();
        assert!(shared.is_exiting());
    }

    #[test]
    fn a_refused_stop_keeps_the_helper_up_with_a_notice() {
        let auth = FakeAuth::ok();
        *auth.shutdown.lock().unwrap() = Ok(false);
        let shared = running();
        assert!(shared.begin_stop());
        stop_server(shared.clone(), auth.clone());
        assert!(!shared.is_exiting());
        assert!(labels(&shared).contains(&"Could not stop AgentMux Headless.".to_string()));
    }

    #[test]
    fn action_loop_routes_confirm_cancel_and_stop_ids() {
        let (tx, rx) = mpsc::channel();
        let auth = FakeAuth::ok();
        let shared = running();
        let shared2 = shared.clone();
        let auth2 = auth.clone();
        let loop_thread = std::thread::spawn(move || action_loop(rx, shared2, auth2, fast()));
        // Nothing pending: confirm/cancel are ignored.
        tx.send(CONFIRM_SIGNIN.to_string()).unwrap();
        tx.send(CANCEL_SIGNIN.to_string()).unwrap();
        tx.send("unknown".to_string()).unwrap();
        tx.send(STOP_HEADLESS.to_string()).unwrap();
        loop_thread.join().unwrap();
        assert!(shared.is_exiting(), "Stop exits the helper");
    }

    #[test]
    fn poll_loop_exits_when_the_server_stays_gone() {
        let auth = FakeAuth::ok();
        *auth.health.lock().unwrap() = Err("gone".into());
        let shared = Arc::new(Shared::new(args()));
        shared.apply_health(Ok(Health { status: "ok".into(), working: 0 }));
        let s = shared.clone();
        let a = auth.clone();
        let poller = std::thread::spawn(move || poll_loop(s, a, Duration::from_millis(1)));
        assert!(shared.wait_for_exit_timeout(Duration::from_secs(2)), "the helper exits instead of becoming an orphan");
        poller.join().unwrap();
    }

    #[test]
    fn poll_once_brings_in_both_the_health_and_update_status_answers() {
        let auth = FakeAuth::ok().with_staged_update("0.60.89");
        let shared = Shared::new(args());
        let (outcome, changed) = poll_once(&shared, &*auth);
        assert_eq!((outcome, changed), (PollOutcome::Continue, true));
        assert!(labels(&shared).contains(&"Restart to update to v0.60.89".to_string()));
        assert!(shared.begin_update().is_some());
    }

    #[test]
    fn restart_to_update_calls_the_upgrade_and_shows_the_waiting_line_until_the_server_stops() {
        let auth = FakeAuth::ok().with_staged_update("0.60.89");
        let shared = running();
        shared.apply_update_status(auth.update_status());
        let (tx, rx) = mpsc::channel();
        let shared2 = shared.clone();
        let auth2 = auth.clone();
        let loop_thread = std::thread::spawn(move || action_loop(rx, shared2, auth2, fast()));
        tx.send(RESTART_UPDATE.to_string()).unwrap();
        while auth.started_updates.lock().unwrap().is_empty() {
            std::thread::sleep(Duration::from_millis(2));
        }
        assert_eq!(*auth.started_updates.lock().unwrap(), vec!["0.60.89".to_string()]);
        assert!(!shared.is_exiting(), "the helper waits while the server restarts");
        assert!(labels(&shared).contains(&"Updating to v0.60.89 — waiting for agents".to_string()));
        // A second Restart click while updating does nothing.
        tx.send(RESTART_UPDATE.to_string()).unwrap();
        std::thread::sleep(Duration::from_millis(20));
        assert_eq!(auth.started_updates.lock().unwrap().len(), 1);
        tx.send(STOP_HEADLESS.to_string()).unwrap();
        std::thread::sleep(Duration::from_millis(20));
        assert!(!shared.is_exiting(), "Stop is disabled while the restart waits");
        drop(tx);
        loop_thread.join().unwrap();
    }

    #[test]
    fn a_refused_restart_shows_the_reason_and_keeps_the_icon_and_the_staged_offer() {
        let auth = FakeAuth::ok().with_staged_update("0.60.89");
        *auth.start_update.lock().unwrap() = Err("this install can't upgrade itself here".into());
        let shared = running();
        shared.apply_update_status(auth.update_status());
        let version = shared.begin_update().expect("the staged offer is clickable");
        assert_eq!(version, "0.60.89");
        run_update(shared.clone(), auth.clone(), version);
        assert!(!shared.is_exiting(), "a refusal keeps the helper up");
        let m = shared.menu_entries();
        assert!(labels(&shared).contains(&"this install can't upgrade itself here".to_string()));
        assert!(m.iter().any(|e| matches!(e, MenuEntry::Item { id, enabled: true, .. } if id == RESTART_UPDATE)), "{m:?}");
    }
}
