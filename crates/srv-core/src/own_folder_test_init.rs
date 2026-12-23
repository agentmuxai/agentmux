// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Runs once before this test program's tests, while it has one thread: see `test_support::use_an_own_agentmux_folder`.

#[ctor::ctor(unsafe)]
fn use_an_own_agentmux_folder() {
    crate::test_support::use_an_own_agentmux_folder();
}

#[test]
fn a_test_never_gets_the_machines_own_folder() {
    let _env = crate::test_support::ISOLATED_AUTH_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let own = dirs::home_dir().expect("a home").join(".agentmux");
    let config = crate::backend::base::get_mux_config_dir();
    assert!(!config.starts_with(&own), "{}", config.display());
    let state = crate::registry::resolve_state_root().expect("a folder of its own");
    assert!(!state.starts_with(&own), "{}", state.display());
}
