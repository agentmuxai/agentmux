// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The one place that runs the program of this machine's service manager (`schtasks`, `systemctl`, `launchctl`).
//!
//! What a service manager knows a service by is a name of the whole machine (or login), not a file under a folder: a test that
//! is given a temp home still names the person's own service. So in a test program nothing here starts a program: a test says
//! what the manager answers ([`stand_in::answers`]) and reads what it was asked.

/// What the program said.
pub struct Said {
    pub ok: bool,
    pub out: String,
    pub err: String,
}

/// Run `program` with `args`. `Err` when it cannot be run at all.
#[cfg(not(test))]
pub fn run(program: &str, args: &[&str]) -> Result<Said, String> {
    use agentmux_common::win32::NoWindow;
    let out = std::process::Command::new(program).args(args).stdin(std::process::Stdio::null()).no_window().output().map_err(|e| format!("cannot run {program}: {e}"))?;
    let text = |bytes: &[u8]| String::from_utf8_lossy(bytes).into_owned();
    Ok(Said { ok: out.status.success(), out: text(&out.stdout), err: text(&out.stderr) })
}

/// The XML of the Scheduled Task `name`, asked for as UTF-8 so every letter of its paths is intact; `None` when the
/// scheduler has no such task.
#[cfg(not(test))]
pub fn task_xml(name: &str) -> Option<String> {
    let out = agentmux_common::task_scheduler::query_xml_command(name).stdin(std::process::Stdio::null()).output().ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

/// In a test program the stand-in answers this question too.
#[cfg(test)]
pub fn task_xml(name: &str) -> Option<String> {
    run("schtasks", &["/Query", "/TN", name, "/XML"]).ok().filter(|said| said.ok).map(|said| said.out)
}

#[cfg(test)]
pub use stand_in::run;

#[cfg(test)]
pub mod stand_in {
    use super::Said;
    use std::cell::RefCell;

    type Answer = Box<dyn Fn(&str) -> bool>;

    thread_local! {
        static ANSWER: RefCell<Option<Answer>> = const { RefCell::new(None) };
        static ASKED: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
    }

    /// From now on, on this test's thread, a command the manager is given succeeds when `answer` says so.
    pub fn answers(answer: impl Fn(&str) -> bool + 'static) {
        ANSWER.with(|a| *a.borrow_mut() = Some(Box::new(answer)));
        ASKED.with(|a| a.borrow_mut().clear());
    }

    /// The commands the manager was given since [`answers`], in order.
    pub fn asked() -> Vec<String> {
        ASKED.with(|a| a.borrow().clone())
    }

    /// Only asks what the manager knows; every other command changes something.
    fn is_a_question(args: &[&str]) -> bool {
        args.first().is_some_and(|a| ["/Query", "print"].contains(a))
    }

    /// Without [`answers`] the manager knows no service, and a command that would change one fails the test.
    pub fn run(program: &str, args: &[&str]) -> Result<Said, String> {
        let line = format!("{program} {}", args.join(" "));
        ASKED.with(|a| a.borrow_mut().push(line.clone()));
        let ok = ANSWER.with(|a| match a.borrow().as_ref() {
            Some(answer) => answer(&line),
            None if is_a_question(args) => false,
            None => panic!("a test asked this machine's own service manager for `{line}`: say what it answers with manager_program::stand_in::answers"),
        });
        Ok(Said { ok, out: String::new(), err: if ok { String::new() } else { "no such service".to_string() } })
    }

    #[test]
    #[should_panic(expected = "a test asked this machine's own service manager for `schtasks /Delete /TN AgentMux Headless /F`")]
    fn a_test_that_would_change_the_machines_own_service_fails() {
        let _ = run("schtasks", &["/Delete", "/TN", "AgentMux Headless", "/F"]);
    }
}
