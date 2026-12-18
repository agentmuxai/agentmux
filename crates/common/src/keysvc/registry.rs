// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Which server the launcher has registered, and who may be given the key. A process is told apart by its id and the
//! time it was created, never by its id alone, so an id Windows has handed to another process is not the same process.
//! The facts about each process come from Windows; the decision is made here, so every rule is tested on every platform.

use std::collections::HashMap;

/// A process: its id and its creation time.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Identity {
    pub pid: u32,
    pub started: u64,
}

/// What Windows says about the process a launcher asks to register.
#[derive(Debug, Clone, Copy)]
pub struct ChildFacts {
    pub identity: Identity,
    /// The process that created it.
    pub parent: Identity,
    /// Whether it has not yet run: its only thread is still suspended.
    pub suspended: bool,
    /// Whether its image is in the folder the launcher's own image is in, or below it.
    pub under_install: bool,
}

/// Why a registration was turned away. `name` is what the answer says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    NotLaunchersChild,
    NotSuspended,
    OutsideInstall,
    AlreadyRegistered,
}

impl Refusal {
    pub fn name(self) -> &'static str {
        match self {
            Refusal::NotLaunchersChild => "not-launcher-child",
            Refusal::NotSuspended => "not-suspended",
            Refusal::OutsideInstall => "outside-install",
            Refusal::AlreadyRegistered => "already-registered",
        }
    }
}

/// The servers registered, by child, with the launcher that registered each. Nothing is kept on disk.
#[derive(Debug, Default)]
pub struct Registry {
    launcher_of: HashMap<Identity, Identity>,
}

impl Registry {
    /// Registers `child` for `launcher` when it is the launcher's own child, has not run yet, is in the install, and the
    /// launcher has no server registered that is still running.
    pub fn register(&mut self, launcher: Identity, child: &ChildFacts) -> Result<(), Refusal> {
        if child.parent != launcher || child.identity == launcher {
            return Err(Refusal::NotLaunchersChild);
        }
        if !child.under_install {
            return Err(Refusal::OutsideInstall);
        }
        if !child.suspended {
            return Err(Refusal::NotSuspended);
        }
        if self.launcher_of.values().any(|l| *l == launcher) {
            return Err(Refusal::AlreadyRegistered);
        }
        self.launcher_of.insert(child.identity, launcher);
        Ok(())
    }

    /// Whether `process` is a registered server.
    pub fn is_registered(&self, process: Identity) -> bool {
        self.launcher_of.contains_key(&process)
    }

    /// Ends the registration of `child`, which has exited. The launcher may register another.
    pub fn forget(&mut self, child: Identity) {
        self.launcher_of.remove(&child);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LAUNCHER: Identity = Identity { pid: 10, started: 1000 };
    const CHILD: Identity = Identity { pid: 20, started: 2000 };

    fn child() -> ChildFacts {
        ChildFacts { identity: CHILD, parent: LAUNCHER, suspended: true, under_install: true }
    }

    #[test]
    fn a_suspended_child_of_the_launcher_in_the_install_is_registered() {
        let mut r = Registry::default();
        assert_eq!(r.register(LAUNCHER, &child()), Ok(()));
        assert!(r.is_registered(CHILD));
    }

    #[test]
    fn a_process_with_the_same_id_but_another_creation_time_is_not_the_registered_server() {
        let mut r = Registry::default();
        r.register(LAUNCHER, &child()).unwrap();
        assert!(!r.is_registered(Identity { pid: CHILD.pid, started: CHILD.started + 1 }));
        assert!(!r.is_registered(Identity { pid: CHILD.pid + 1, started: CHILD.started }));
    }

    #[test]
    fn each_rule_refuses_alone_and_names_itself() {
        let cases: Vec<(Refusal, Box<dyn Fn(&mut ChildFacts)>)> = vec![
            (Refusal::NotLaunchersChild, Box::new(|c| c.parent = Identity { pid: 99, started: 1 })),
            (Refusal::NotLaunchersChild, Box::new(|c| c.parent = Identity { pid: LAUNCHER.pid, started: LAUNCHER.started + 1 })),
            (Refusal::NotLaunchersChild, Box::new(|c| c.identity = LAUNCHER)),
            (Refusal::OutsideInstall, Box::new(|c| c.under_install = false)),
            (Refusal::NotSuspended, Box::new(|c| c.suspended = false)),
        ];
        for (refusal, change) in cases {
            let mut c = child();
            change(&mut c);
            assert_eq!(Registry::default().register(LAUNCHER, &c), Err(refusal), "{}", refusal.name());
        }
    }

    #[test]
    fn a_second_registration_is_refused_until_the_first_server_has_gone() {
        let mut r = Registry::default();
        r.register(LAUNCHER, &child()).unwrap();
        let second = ChildFacts { identity: Identity { pid: 30, started: 3000 }, ..child() };
        assert_eq!(r.register(LAUNCHER, &second), Err(Refusal::AlreadyRegistered));
        r.forget(CHILD);
        assert!(!r.is_registered(CHILD));
        assert_eq!(r.register(LAUNCHER, &second), Ok(()));
    }

    #[test]
    fn another_launcher_may_register_its_own_child() {
        let mut r = Registry::default();
        r.register(LAUNCHER, &child()).unwrap();
        let other = Identity { pid: 11, started: 1100 };
        let theirs = ChildFacts { identity: Identity { pid: 40, started: 4000 }, parent: other, ..child() };
        assert_eq!(r.register(other, &theirs), Ok(()));
    }

    #[test]
    fn every_refusal_has_words_for_the_person() {
        for r in [Refusal::NotLaunchersChild, Refusal::NotSuspended, Refusal::OutsideInstall, Refusal::AlreadyRegistered] {
            assert_ne!(crate::keysvc::policy::Rule::words(r.name()), "the key service refused this program");
        }
    }
}
