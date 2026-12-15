// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Muse Code's Windows sandbox, which its shell tool runs inside. It needs a one-time, administrator-approved setup
//! (`muse sandbox windows setup`); until it has run, every shell command of the agent fails with "sandbox enforcement
//! unavailable". `muse sandbox windows check` reads the state without changing anything, so a Muse pane can say so
//! at its start instead of leaving the agent with a shell that is dead for no visible reason. AgentMux never runs the
//! setup by itself: it raises a Windows administrator prompt, which is the person's to see coming.

#[cfg(any(windows, test))]
use serde_json::json;

/// Whether the output of `muse sandbox windows check` says the setup has not been done (`status=setup_required`).
/// Any other answer, or none, says nothing: the agent's own error is then the only word it has.
#[cfg(any(windows, test))]
pub(super) fn setup_required(check_output: &str) -> bool {
    check_output.lines().any(|line| line.trim() == "status=setup_required")
}

/// The line for the pane when the sandbox has not been set up.
#[cfg(any(windows, test))]
pub(super) fn setup_required_line() -> String {
    let message = "Muse Code's Windows sandbox needs a one-time setup, so its shell tool can't run commands yet. \
                   Run `muse sandbox windows setup` once; Windows then asks for administrator approval.";
    json!({ "jsonrpc": "2.0", "id": null, "error": { "code": -32603, "message": message } }).to_string()
}

/// Asks `cli_command` (`muse`) for the sandbox state; true when the setup is still to do. A check that cannot run or
/// takes over ten seconds counts as no answer.
#[cfg(windows)]
pub(super) async fn needs_setup(cli_command: &str) -> bool {
    let mut cmd = crate::backend::pane_env::make_external_cli_cmd(cli_command);
    cmd.args(["sandbox", "windows", "check"]).kill_on_drop(true);
    cmd.stdin(std::process::Stdio::null());
    let Ok(Ok(out)) = tokio::time::timeout(std::time::Duration::from_secs(10), cmd.output()).await else {
        return false;
    };
    setup_required(&String::from_utf8_lossy(&out.stdout))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_unready_sandbox_is_the_one_the_setup_is_for() {
        let out = "backend=windows_elevated\nstatus=setup_required\nreason=sandbox users are not ready\r\nsandbox_users_ready=false\n";
        assert!(setup_required(out));
        assert!(setup_required("status=setup_required\r\n"));
    }

    #[test]
    fn any_other_answer_says_nothing() {
        assert!(!setup_required("backend=windows_elevated\nstatus=ready\n"));
        assert!(!setup_required(""));
        assert!(!setup_required("unknown sandbox command `check`"));
        assert!(!setup_required("reason=status=setup_required"));
    }

    #[test]
    fn the_pane_line_is_an_error_that_names_the_command() {
        let line: serde_json::Value = serde_json::from_str(&setup_required_line()).unwrap();
        assert!(line["id"].is_null());
        let message = line["error"]["message"].as_str().unwrap();
        assert!(message.contains("muse sandbox windows setup"));
        assert!(message.contains("administrator"));
    }
}
