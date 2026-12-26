// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The one place that answers "where is the person's home folder?".
//!
//! A test program must never write into the real one, and on Windows the system answers for the account, whatever `HOME` or
//! `USERPROFILE` says, so a variable can't keep a test out of it. A test program therefore names the home it uses
//! ([`name_for_tests`]). One that has named none is stopped by [`dir`] with what to do, instead of getting the real folder.
//! `checkout_guard!`, which every test program of the workspace has, says that a program is one ([`this_is_a_test_program`]); so does
//! naming a home.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{OnceLock, PoisonError, RwLock};

static IS_TEST_PROGRAM: AtomicBool = AtomicBool::new(false);
static NAMED: RwLock<Option<PathBuf>> = RwLock::new(None);

/// The person's home folder: the account's, or in a test program the one it named.
///
/// Panics in a test program that named none.
pub fn dir() -> Option<PathBuf> {
    if !IS_TEST_PROGRAM.load(Ordering::Acquire) {
        return dirs::home_dir();
    }
    Some(the_named_one(NAMED.read().unwrap_or_else(PoisonError::into_inner).clone()))
}

fn the_named_one(named: Option<PathBuf>) -> PathBuf {
    named.expect(
        "this test asked for the home folder and its program named none, so it would have used the person's own: name one with \
         `agentmux_common::home::name_for_tests`",
    )
}

/// Marks this process as a test program, for the rest of its life. Run by `checkout_guard!` before the tests start.
#[doc(hidden)]
pub fn this_is_a_test_program() {
    IS_TEST_PROGRAM.store(true, Ordering::Release);
}

/// What [`dir`] answers from now on in this test program. The name before it comes back when the answer is dropped; a home for all of
/// the program's tests is kept with [`Named::for_all_tests`].
#[must_use = "the home is unnamed again when this is dropped"]
pub fn name_for_tests(home: &Path) -> Named {
    this_is_a_test_program();
    Named { before: NAMED.write().unwrap_or_else(PoisonError::into_inner).replace(home.to_path_buf()) }
}

/// Names a home in the temp folder for all of this program's tests, unless it has one, and answers with the one it has. The folder is
/// not made here. What a test makes in it goes when the program ends.
pub fn name_a_temp_one_for_tests() -> PathBuf {
    this_is_a_test_program();
    let mut named = NAMED.write().unwrap_or_else(PoisonError::into_inner);
    named.get_or_insert_with(a_temp_one).clone()
}

/// The temp folder, with its links followed: on macOS it is behind one, and code that follows links would not take a folder in a home
/// there for one of its own. As the system gives it on Windows, where the resolved path starts with `\\?\`.
pub fn temp_folder_for_tests() -> PathBuf {
    let temp = std::env::temp_dir();
    #[cfg(unix)]
    let temp = std::fs::canonicalize(&temp).unwrap_or(temp);
    temp
}

fn a_temp_one() -> PathBuf {
    static TEMP: OnceLock<PathBuf> = OnceLock::new();
    extern "C" {
        fn atexit(at_exit: extern "C" fn()) -> std::ffi::c_int;
    }
    extern "C" fn remove() {
        if let Some(home) = TEMP.get() {
            let _ = std::fs::remove_dir_all(home);
        }
    }
    TEMP.get_or_init(|| {
        // SAFETY: `remove` takes nothing, does not unwind and stays for as long as the program does.
        unsafe { atexit(remove) };
        temp_folder_for_tests().join(format!("agentmux-tests-home-{}", std::process::id()))
    })
    .clone()
}

/// A home named by [`name_for_tests`].
pub struct Named {
    before: Option<PathBuf>,
}

impl Named {
    /// Keeps it for as long as the program runs.
    pub fn for_all_tests(self) {
        std::mem::forget(self);
    }
}

impl Drop for Named {
    fn drop(&mut self) {
        *NAMED.write().unwrap_or_else(PoisonError::into_inner) = self.before.take();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[should_panic(expected = "name one with `agentmux_common::home::name_for_tests`")]
    fn a_test_program_that_named_no_home_is_stopped() {
        the_named_one(None);
    }

    #[test]
    fn a_test_gets_the_home_it_named_until_it_is_done_with_it() {
        let _lock = crate::TEST_ENV_LOCK.lock().unwrap_or_else(PoisonError::into_inner);
        assert!(IS_TEST_PROGRAM.load(Ordering::Acquire), "`checkout_guard!` said so before the tests started");
        let before = dir();
        assert_ne!(before, dirs::home_dir(), "the tests of this crate have a home of their own");
        {
            let _named = name_for_tests(Path::new("/a/home/of/this/test"));
            assert_eq!(dir().as_deref(), Some(Path::new("/a/home/of/this/test")));
        }
        assert_eq!(dir(), before, "the one before it is back");
        assert_eq!(Some(name_a_temp_one_for_tests()), before, "a program that has a home keeps it");
    }
}
