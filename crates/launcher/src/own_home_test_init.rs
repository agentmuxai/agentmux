// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Runs once before this test program's tests. They log, and on Windows a folder made private is compared with the home: all of
//! that gets a temporary home, not the one of the person who runs the tests.

#[ctor::ctor(unsafe)]
fn use_an_own_home() {
    agentmux_common::home::name_a_temp_one_for_tests();
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_test_that_names_no_home_gets_a_temporary_one() {
        let home = agentmux_common::home::dir().expect("a home");
        assert!(home.starts_with(agentmux_common::home::temp_folder_for_tests()), "{}", home.display());
    }
}
