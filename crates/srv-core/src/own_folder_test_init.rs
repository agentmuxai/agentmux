// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Runs once before this test program's tests, while it has one thread: see `test_support::use_an_own_agentmux_folder`.

#[ctor::ctor(unsafe)]
fn use_an_own_agentmux_folder() {
    crate::test_support::use_an_own_agentmux_folder();
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_test_never_gets_the_machines_own_folder() {
        let _env = crate::test_support::ISOLATED_AUTH_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let own = dirs::home_dir().expect("a home").join(".agentmux");
        let config = crate::backend::base::get_mux_config_dir();
        assert!(!config.starts_with(&own), "{}", config.display());
        let state = crate::registry::resolve_state_root().expect("a folder of its own");
        assert!(!state.starts_with(&own), "{}", state.display());
    }

    /// The home the account has, whatever `HOME` says.
    #[cfg(unix)]
    fn accounts_home() -> std::path::PathBuf {
        use std::os::unix::ffi::OsStringExt;
        // SAFETY: the entry is read before anything else can ask for another, and a null answer or folder is not read.
        unsafe {
            let entry = libc::getpwuid(libc::getuid());
            assert!(!entry.is_null() && !(*entry).pw_dir.is_null(), "this account has a home");
            std::ffi::OsString::from_vec(std::ffi::CStr::from_ptr((*entry).pw_dir).to_bytes().to_vec()).into()
        }
    }

    /// A test that names no home writes its notes, logins and shell files into one that goes when the tests end.
    #[cfg(unix)]
    #[test]
    fn a_test_never_gets_the_persons_home() {
        let _env = crate::test_support::ISOLATED_AUTH_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        if crate::identity::secret_store::stand_in::real_is_asked_for() {
            return;
        }
        let home = dirs::home_dir().expect("a home");
        assert!(home.is_dir());
        assert_ne!(home, accounts_home());
        assert!(home.starts_with(std::env::temp_dir().canonicalize().unwrap()), "{}", home.display());
    }
}
