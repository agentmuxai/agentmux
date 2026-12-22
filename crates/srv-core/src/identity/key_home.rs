// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Where the Vault key lives when the Windows key service is on (docs/specs/SPEC_WINDOWS_VAULT_KEY_ONLY_AGENTMUX_CAN_UNLOCK_2026_12_17.md,
//! section 4): moving it there, and reading it afterwards. Both are written against three small traits, so each step and each
//! failure is tested with no Windows and no service.
//!
//! **Moving.** Put the key in the service; read it back and compare; record that the service is the home; only then remove the old copy.
//! A failure at any step leaves the key where it was, or in both places, never nowhere. A crash after the home is recorded and before
//! the old copy is removed is finished by the next start.
//!
//! **Reading.** When the service is the home, only the service is asked. If it cannot be reached or refuses, there is no key: the caller
//! must not make a new one, and must not look in the old home.

use zeroize::Zeroizing;

/// The old home of the key (the Credential Manager, or the file store).
pub trait OldHome {
    fn read(&self) -> Result<Option<Zeroizing<String>>, String>;
    fn remove(&self) -> Result<(), String>;
}

/// The key service, as the server's client for it answers.
pub trait Service {
    fn put(&self, key: &str) -> Result<(), String>;
    fn get(&self) -> Result<Option<Zeroizing<String>>, String>;
}

/// The record in the data folder of which home is the key's.
pub trait Record {
    fn service_is_home(&self) -> bool;
    fn set_service_home(&self) -> Result<(), String>;
}

/// What a move did.
#[derive(Debug, PartialEq, Eq)]
pub enum Moved {
    /// There was no key in the old home, and the service is not yet the home: nothing to move.
    NothingToMove,
    /// The service is the home and holds the key; the old copy is gone.
    Done,
    /// The service is the home, but the old copy could not be removed: the next start tries again.
    OldCopyLeft(String),
}

/// Why a move stopped. The key is where it was, or in both places.
#[derive(Debug, PartialEq, Eq)]
pub enum MoveError {
    ReadOld(String),
    Put(String),
    ReadBack(String),
    /// The service answered with a key other than the one it was given, or none.
    Differs,
    Record(String),
}

fn same(a: &str, b: &Zeroizing<String>) -> bool {
    a == b.as_str()
}

/// Moves the key to the service, or finishes a move a crash cut short.
pub fn move_to_service(old: &dyn OldHome, service: &dyn Service, record: &dyn Record) -> Result<Moved, MoveError> {
    let Some(key) = old.read().map_err(MoveError::ReadOld)? else {
        return Ok(if record.service_is_home() { Moved::Done } else { Moved::NothingToMove });
    };
    if record.service_is_home() {
        // A crash left two copies. The old one goes only if the service has the same key.
        return finish(old, service, &key);
    }
    service.put(&key).map_err(MoveError::Put)?;
    verify(service, &key)?;
    record.set_service_home().map_err(MoveError::Record)?;
    Ok(removed(old))
}

fn finish(old: &dyn OldHome, service: &dyn Service, key: &Zeroizing<String>) -> Result<Moved, MoveError> {
    verify(service, key)?;
    Ok(removed(old))
}

fn verify(service: &dyn Service, key: &str) -> Result<(), MoveError> {
    match service.get().map_err(MoveError::ReadBack)? {
        Some(back) if same(key, &back) => Ok(()),
        _ => Err(MoveError::Differs),
    }
}

fn removed(old: &dyn OldHome) -> Moved {
    match old.remove() {
        Ok(()) => Moved::Done,
        Err(e) => Moved::OldCopyLeft(e),
    }
}

/// Why the key could not be read.
#[derive(Debug, PartialEq, Eq)]
pub enum ReadError {
    /// The service is the home and did not give the key: reached or not, it was refused or failed. The Vault stays sealed.
    ServiceUnavailable(String),
    Old(String),
}

/// The key from its home. With the service as the home, only the service is asked: no fallback to the old home, and `Ok(None)` from
/// it is an error too (the key is gone or unopenable), never a reason to make a new one.
pub fn read_key(old: &dyn OldHome, service: &dyn Service, record: &dyn Record) -> Result<Option<Zeroizing<String>>, ReadError> {
    if record.service_is_home() {
        return match service.get() {
            Ok(Some(key)) => Ok(Some(key)),
            Ok(None) => Err(ReadError::ServiceUnavailable("the service has no key for this user".into())),
            Err(e) => Err(ReadError::ServiceUnavailable(e)),
        };
    }
    old.read().map_err(ReadError::Old)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::{Cell, RefCell};

    const KEY: &str = "made-up-test-key-0001";

    /// The three homes in one place, each able to fail at its Nth call.
    #[derive(Default)]
    struct World {
        old: RefCell<Option<String>>,
        service: RefCell<Option<String>>,
        home: Cell<bool>,
        calls: Cell<usize>,
        fail_at: Cell<Option<usize>>,
        /// The service answers a read with this instead of what it holds.
        wrong_answer: RefCell<Option<String>>,
    }

    impl World {
        fn with_old() -> World {
            let w = World::default();
            *w.old.borrow_mut() = Some(KEY.into());
            w
        }
        fn step(&self) -> Result<(), String> {
            let n = self.calls.get() + 1;
            self.calls.set(n);
            if self.fail_at.get() == Some(n) { Err(format!("injected failure at call {n}")) } else { Ok(()) }
        }
        /// The key is never lost: it is in the old home, or it is in the service and the service is the home.
        fn kept(&self) -> bool {
            self.old.borrow().as_deref() == Some(KEY) || (self.home.get() && self.service.borrow().as_deref() == Some(KEY))
        }
    }

    impl OldHome for World {
        fn read(&self) -> Result<Option<Zeroizing<String>>, String> {
            self.step()?;
            Ok(self.old.borrow().clone().map(Zeroizing::new))
        }
        fn remove(&self) -> Result<(), String> {
            self.step()?;
            *self.old.borrow_mut() = None;
            Ok(())
        }
    }

    impl Service for World {
        fn put(&self, key: &str) -> Result<(), String> {
            self.step()?;
            *self.service.borrow_mut() = Some(key.into());
            Ok(())
        }
        fn get(&self) -> Result<Option<Zeroizing<String>>, String> {
            self.step()?;
            let answer = self.wrong_answer.borrow().clone().or_else(|| self.service.borrow().clone());
            Ok(answer.map(Zeroizing::new))
        }
    }

    impl Record for World {
        fn service_is_home(&self) -> bool {
            self.home.get()
        }
        fn set_service_home(&self) -> Result<(), String> {
            self.step()?;
            self.home.set(true);
            Ok(())
        }
    }

    #[test]
    fn a_move_with_nothing_wrong_ends_with_the_service_as_the_only_home() {
        let w = World::with_old();
        assert_eq!(move_to_service(&w, &w, &w), Ok(Moved::Done));
        assert!(w.old.borrow().is_none() && w.home.get() && w.service.borrow().as_deref() == Some(KEY));
    }

    #[test]
    fn a_failure_at_any_step_never_leaves_the_key_nowhere_and_the_next_start_finishes_the_move() {
        for n in 1..=6 {
            let w = World::with_old();
            w.fail_at.set(Some(n));
            let first = move_to_service(&w, &w, &w);
            assert!(w.kept(), "the key was lost by a failure at call {n}: {first:?}");
            w.fail_at.set(None);
            assert_eq!(move_to_service(&w, &w, &w), Ok(Moved::Done), "the retry after a failure at call {n}");
            assert!(w.kept() && w.old.borrow().is_none() && w.home.get(), "after the retry for call {n}");
        }
    }

    #[test]
    fn a_failure_to_remove_the_old_copy_is_reported_and_the_service_is_already_the_home() {
        let w = World::with_old();
        w.fail_at.set(Some(5));
        assert!(matches!(move_to_service(&w, &w, &w), Ok(Moved::OldCopyLeft(_))));
        assert!(w.home.get() && w.old.borrow().is_some() && w.kept());
    }

    #[test]
    fn a_service_that_gives_back_another_key_or_an_empty_one_is_not_the_home_and_the_old_copy_stays() {
        for answer in ["another-key", ""] {
            let w = World::with_old();
            *w.wrong_answer.borrow_mut() = Some(answer.to_string());
            assert_eq!(move_to_service(&w, &w, &w), Err(MoveError::Differs));
            assert!(!w.home.get() && w.old.borrow().as_deref() == Some(KEY));
        }
    }

    #[test]
    fn with_no_key_anywhere_there_is_nothing_to_move() {
        let w = World::default();
        assert_eq!(move_to_service(&w, &w, &w), Ok(Moved::NothingToMove));
        assert!(!w.home.get());
    }

    #[test]
    fn with_the_service_as_the_home_only_the_service_is_asked_and_its_failure_is_never_a_fallback() {
        let w = World::default();
        *w.old.borrow_mut() = Some("an-old-copy".into());
        *w.service.borrow_mut() = Some(KEY.into());
        w.home.set(true);
        assert_eq!(read_key(&w, &w, &w).unwrap().as_deref().map(String::as_str), Some(KEY));
        w.fail_at.set(Some(w.calls.get() + 1));
        assert!(matches!(read_key(&w, &w, &w), Err(ReadError::ServiceUnavailable(_))));
        w.fail_at.set(None);
        *w.service.borrow_mut() = None;
        assert!(matches!(read_key(&w, &w, &w), Err(ReadError::ServiceUnavailable(_))), "no key at the service is an error, not a reason to make one");
    }

    #[test]
    fn before_the_move_the_old_home_is_read_and_the_service_is_not_asked() {
        let w = World::with_old();
        assert_eq!(read_key(&w, &w, &w).unwrap().as_deref().map(String::as_str), Some(KEY));
        assert_eq!(w.calls.get(), 1, "one call, to the old home");
    }
}
