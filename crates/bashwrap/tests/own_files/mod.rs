// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Where the real program, started by a test, keeps what it keeps under the person's home: its log, the folder an agent's last command
//! ended in, and the calls its hook recorded. The program is not a test program, and on Windows no variable moves its home.

use std::path::PathBuf;

const LOG_FILE: &str = "bashwrap-debug.log";

fn folder() -> PathBuf {
    agentmux_common::home::name_a_temp_one_for_tests().join("bashwrap")
}

/// For `Command::envs`: all of it goes into a folder of this test program's own, which is removed when the program ends.
pub fn vars() -> [(&'static str, PathBuf); 3] {
    [
        ("AGENTMUX_BASHWRAP_LOG_FILE", folder().join(LOG_FILE)),
        ("AGENTMUX_BASHWRAP_CWD_STATE_FILE", folder().join("last.cwd")),
        ("AGENTMUX_BASHWRAP_CALLS_DIR", folder().join("calls")),
    ]
}

/// The program a test ran wrote its log where [`vars`] says.
pub fn assert_used() {
    let log = folder().join(LOG_FILE);
    assert!(log.is_file(), "the program wrote its log somewhere else than {}", log.display());
}
