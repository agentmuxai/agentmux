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
        let own = accounts_home().join(".agentmux");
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

    /// Windows answers for the account.
    #[cfg(windows)]
    fn accounts_home() -> std::path::PathBuf {
        dirs::home_dir().expect("this account has a home")
    }

    /// A test that names no home writes its notes, logins and shell files into one that goes when the tests end.
    #[test]
    fn a_test_never_gets_the_persons_home() {
        let _env = crate::test_support::ISOLATED_AUTH_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        if crate::identity::secret_store::stand_in::real_is_asked_for() {
            return;
        }
        let home = agentmux_common::home::dir().expect("a home");
        assert!(home.is_dir());
        assert_ne!(home, accounts_home());
        assert!(home.canonicalize().unwrap().starts_with(std::env::temp_dir().canonicalize().unwrap()), "{}", home.display());
        assert_eq!(crate::backend::base::get_home_dir(), home);
        for var in if cfg!(windows) { &["HOME", "USERPROFILE"][..] } else { &["HOME"] } {
            assert_eq!(std::env::var_os(var).map(std::path::PathBuf::from).as_ref(), Some(&home), "{var}");
        }
    }

    /// `agentmux_common::home` is the one place that asks the system where the home is: it keeps a test out of the real one.
    #[test]
    fn nothing_else_asks_the_system_for_the_home() {
        const MAY: &[(&str, &str)] = &[
            ("common/src/home.rs", "the one place"),
            ("srv-core/src/test_support.rs", "finds Rust's own tools, and the real home for a keychain test run by hand"),
            ("srv-core/src/own_folder_test_init.rs", "compares a test's home with the account's"),
        ];
        let crates = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
        let mut folders: Vec<_> = ["common", "srv-core", "srv", "bashwrap", "launcher", "mcp"].iter().map(|c| crates.join(c).join("src")).collect();
        let (mut read, mut asking) = (0, Vec::new());
        while let Some(folder) = folders.pop() {
            for entry in std::fs::read_dir(&folder).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    folders.push(path);
                } else if path.extension().is_some_and(|e| e == "rs") {
                    read += 1;
                    let name = path.strip_prefix(crates).unwrap().to_string_lossy().replace('\\', "/");
                    let asks = std::fs::read_to_string(&path).unwrap().lines().any(|l| !l.trim_start().starts_with("//") && l.contains(concat!("dirs::", "home_dir")));
                    if asks && !MAY.iter().any(|(file, _)| *file == name) {
                        asking.push(name);
                    }
                }
            }
        }
        assert!(read > 100, "the crates' sources are where they were: {read} files read");
        assert!(asking.is_empty(), "use `agentmux_common::home::dir()` instead of asking the system: {asking:?}");
    }
}
