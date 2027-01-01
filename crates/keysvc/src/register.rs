// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Registering the server a launcher started. The launcher, itself checked by the caller rules, names a process it
//! started suspended; the service holds that process's handle, checks it is the launcher's own child that has not yet
//! run and is in the install, and from then until it exits that process, and no other, may be given the key.

use crate::caller::{inspect, Inspected};
use crate::paths::{folder_of, is_under};
use crate::process;
use agentmux_common::keysvc::policy::{decide_as, Role, Rules, Verdict};
use agentmux_common::keysvc::protocol::Response;
use agentmux_common::keysvc::registry::{ChildFacts, Identity, Refusal, Registry};
use std::sync::{Arc, Mutex, MutexGuard};

/// What the connections share: the servers registered now.
#[derive(Default)]
pub struct Shared {
    registry: Mutex<Registry>,
}

impl Shared {
    pub fn registry(&self) -> MutexGuard<'_, Registry> {
        self.registry
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

/// The answer to a `register` for `child_pid` from the process `client`, which asked for a user in `session`.
pub fn register(
    shared: &Arc<Shared>,
    rules: &Rules,
    client: &Inspected,
    session: u32,
    child_pid: u32,
) -> Response {
    if let Verdict::Refuse(rule) = decide_as(Role::Launcher, rules, &client.caller) {
        return Response::Refused {
            rule: rule.name().into(),
        };
    }
    let (Some(launcher), Some(launcher_image)) = (client.identity, client.image_path.as_deref())
    else {
        return error("could not tell who is asking");
    };
    let mut child = inspect(child_pid, session);
    if let Verdict::Refuse(rule) = decide_as(Role::Child, rules, &child.caller) {
        return Response::Refused {
            rule: rule.name().into(),
        };
    }
    match register_child(shared, launcher, launcher_image, &mut child) {
        Ok(()) => Response::Done,
        Err(refusal) => Response::Refused {
            rule: refusal.name().into(),
        },
    }
}

/// The registry's own rules for `child`, with the facts Windows gives about it. On success the child's handle goes to a
/// thread that ends the registration when the child exits.
fn register_child(
    shared: &Arc<Shared>,
    launcher: Identity,
    launcher_image: &str,
    child: &mut Inspected,
) -> Result<(), Refusal> {
    let (Some(identity), Some(process), Some(child_image)) = (
        child.identity,
        child.process.take(),
        child.image_path.as_deref(),
    ) else {
        return Err(Refusal::NotLaunchersChild);
    };
    let parent_pid = process::parent_pid(identity.pid).unwrap_or(0);
    let parent = process::identity_of_pid(parent_pid).unwrap_or(Identity {
        pid: parent_pid,
        started: 0,
    });
    let facts = ChildFacts {
        identity,
        parent,
        suspended: process::is_suspended(identity.pid),
        under_install: folder_of(launcher_image).is_some_and(|dir| is_under(child_image, dir)),
    };
    shared.registry().register(launcher, &facts)?;
    let shared = shared.clone();
    std::thread::spawn(move || {
        process::wait_for_exit(&process);
        shared.registry().forget(identity);
    });
    Ok(())
}

fn error(message: &str) -> Response {
    Response::Error {
        message: message.into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::windows::process::CommandExt;
    use std::time::{Duration, Instant};

    const CREATE_SUSPENDED: u32 = 0x4;

    fn system32() -> String {
        format!(
            "{}\\System32",
            std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".into())
        )
    }

    fn me() -> (Identity, String) {
        (
            process::identity_of_pid(std::process::id()).unwrap(),
            format!("{}\\launcher.exe", system32()),
        )
    }

    fn suspended_child() -> std::process::Child {
        std::process::Command::new(format!("{}\\cmd.exe", system32()))
            .args(["/c", "exit"])
            .creation_flags(CREATE_SUSPENDED)
            .spawn()
            .unwrap()
    }

    fn register_pid(
        shared: &Arc<Shared>,
        launcher: (Identity, &str),
        pid: u32,
    ) -> Result<(), Refusal> {
        register_child(shared, launcher.0, launcher.1, &mut inspect(pid, 1))
    }

    #[test]
    fn a_suspended_child_of_the_launcher_in_the_install_is_registered_until_it_exits() {
        let shared = Arc::new(Shared::default());
        let (launcher, image) = me();
        let mut child = suspended_child();
        let at = process::identity_of_pid(child.id()).unwrap();
        assert_eq!(
            register_pid(&shared, (launcher, &image), child.id()),
            Ok(())
        );
        assert!(shared.registry().is_registered(at));
        child.kill().unwrap();
        let _ = child.wait();
        let until = Instant::now() + Duration::from_secs(10);
        while shared.registry().is_registered(at) && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(50));
        }
        assert!(
            !shared.registry().is_registered(at),
            "the registration ends when the child exits"
        );
    }

    #[test]
    fn a_second_child_is_refused_while_the_first_runs() {
        let shared = Arc::new(Shared::default());
        let (launcher, image) = me();
        let (mut first, mut second) = (suspended_child(), suspended_child());
        assert_eq!(
            register_pid(&shared, (launcher, &image), first.id()),
            Ok(())
        );
        assert_eq!(
            register_pid(&shared, (launcher, &image), second.id()),
            Err(Refusal::AlreadyRegistered)
        );
        for c in [&mut first, &mut second] {
            c.kill().unwrap();
            let _ = c.wait();
        }
    }

    #[test]
    fn a_child_of_another_process_a_child_outside_the_install_and_a_running_child_are_refused() {
        let shared = Arc::new(Shared::default());
        let (launcher, image) = me();
        let mut child = suspended_child();
        let someone_else = Identity {
            pid: launcher.pid + 4,
            started: launcher.started,
        };
        assert_eq!(
            register_pid(&shared, (someone_else, &image), child.id()),
            Err(Refusal::NotLaunchersChild)
        );
        assert_eq!(
            register_pid(
                &shared,
                (launcher, "C:\\Elsewhere\\launcher.exe"),
                child.id()
            ),
            Err(Refusal::OutsideInstall)
        );
        child.kill().unwrap();
        let _ = child.wait();
        let mut running = std::process::Command::new(format!("{}\\ping.exe", system32()))
            .args(["-n", "30", "127.0.0.1"])
            .spawn()
            .unwrap();
        assert_eq!(
            register_pid(&shared, (launcher, &image), running.id()),
            Err(Refusal::NotSuspended)
        );
        running.kill().unwrap();
        let _ = running.wait();
    }

    #[test]
    fn a_process_that_does_not_exist_is_refused() {
        let shared = Arc::new(Shared::default());
        let (launcher, image) = me();
        assert_eq!(
            register_pid(&shared, (launcher, &image), u32::MAX - 3),
            Err(Refusal::NotLaunchersChild)
        );
    }
}
