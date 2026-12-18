// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Telling the Windows Vault key service which server this launcher just started. The server is started suspended; before
//! it runs, the service is told its process id and holds the process, so that it, and no process started later or by
//! someone else, can be given the Vault key (docs/specs/SPEC_WINDOWS_VAULT_KEY_ONLY_AGENTMUX_CAN_UNLOCK_2026_12_17.md).
//! Nothing here stops the server from starting: with no service installed it is the same as before.

use agentmux_common::keysvc::client::{call, ClientError};
use agentmux_common::keysvc::protocol::{Request, Response};
use std::sync::mpsc;
use std::time::Duration;

/// Longest the launcher waits for the service before it starts the server without a registration.
const WAIT: Duration = Duration::from_secs(3);

#[derive(Debug, PartialEq, Eq)]
pub enum Outcome {
    Registered,
    /// No service on the machine: nothing to tell.
    NotInstalled,
    /// The service turned the launcher or the server away: the name of the rule.
    Refused(String),
    Failed(String),
}

fn outcome_of(answer: Result<Response, ClientError>) -> Outcome {
    match answer {
        Ok(Response::Done) => Outcome::Registered,
        Ok(Response::Refused { rule }) => Outcome::Refused(rule),
        Ok(other) => Outcome::Failed(format!("unexpected answer {other:?}")),
        Err(ClientError::Unavailable(_)) => Outcome::NotInstalled,
        Err(e) => Outcome::Failed(e.to_string()),
    }
}

/// Register `child_pid`, a server started suspended by this launcher.
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub fn register(child_pid: u32) -> Outcome {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(call(&Request::Register { pid: child_pid }));
    });
    match rx.recv_timeout(WAIT) {
        Ok(answer) => outcome_of(answer),
        Err(_) => Outcome::Failed("no answer in time".into()),
    }
}

/// [`register`], with what happened written to the launcher's log. A service that is not installed is not worth a line.
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub fn register_and_log(child_pid: u32) {
    match register(child_pid) {
        Outcome::NotInstalled => {}
        Outcome::Registered => crate::log(&format!("key service: server {child_pid} registered")),
        Outcome::Refused(rule) => crate::log(&format!("key service: server {child_pid} not registered ({rule})")),
        Outcome::Failed(why) => crate::log(&format!("key service: server {child_pid} not registered ({why})")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn io() -> std::io::Error {
        std::io::Error::other("x")
    }

    #[test]
    fn what_the_service_says_becomes_one_outcome() {
        assert_eq!(outcome_of(Ok(Response::Done)), Outcome::Registered);
        assert_eq!(outcome_of(Ok(Response::Refused { rule: "not-suspended".into() })), Outcome::Refused("not-suspended".into()));
        assert_eq!(outcome_of(Err(ClientError::Unavailable(io()))), Outcome::NotInstalled);
        assert!(matches!(outcome_of(Err(ClientError::Io(io()))), Outcome::Failed(_)));
        assert!(matches!(outcome_of(Ok(Response::Error { message: "no".into() })), Outcome::Failed(_)));
    }

    #[test]
    fn with_no_service_on_this_machine_nothing_is_registered_and_nothing_waits() {
        if cfg!(windows) {
            return;
        }
        let began = std::time::Instant::now();
        assert_eq!(register(4242), Outcome::NotInstalled);
        assert!(began.elapsed() < Duration::from_secs(2));
    }
}
