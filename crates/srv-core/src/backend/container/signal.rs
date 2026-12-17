// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Signalling one container turn's CLI (`ContainerManager::signal_turn`).

use bollard::exec::{CreateExecOptions, StartExecOptions};

use super::{ContainerError, ContainerManager};

/// What `signal_turn` runs: `$1` is the signal, `$2` the turn's prompt path. The pattern is the wrapper's label and that
/// path as they stand in its command line (`agentmux-turn <path> <cli> ...`, `container_turn_exec`), so this shell's own
/// line (`agentmux-signal <signal> <path>`) is not matched; the signal goes to the wrapper's children, the CLI.
pub(crate) const SIGNAL_TURN_SCRIPT: &str = r#"for p in $(pgrep -f -- "agentmux-turn $2"); do pkill "$1" -P "$p"; done"#;

impl ContainerManager {
    /// Signal the CLI of one turn, and only that one: the wrapper `container_turn_exec` starts is found by the turn's own
    /// prompt path (a fresh id for each turn, in the wrapper's argv), and its child, the CLI, gets the signal. A name
    /// match (`signal_exec_process`) reaches every process in the container whose command line has the name: another
    /// block's turn in a shared container, and the tool's own shell, whose line holds `~/.claude/`. The wrapper is left
    /// to finish: its `rm -f` then removes the prompt, and the exec ends by itself with the CLI's status. Whatever the
    /// CLI had started (a command in the background) is not signalled and lives on under the container's init.
    ///
    /// Fire-and-forget (detached), like `signal_exec_process`; nothing to signal (the turn is already over) is not an
    /// error. Requires `pgrep` and `pkill` (procps), as the install reaper does.
    pub async fn signal_turn(&self, container_name: &str, prompt_path: &str, force: bool) -> Result<(), ContainerError> {
        let signal = if force { "-KILL" } else { "-TERM" };
        let cmd: Vec<&str> = vec!["sh", "-c", SIGNAL_TURN_SCRIPT, "agentmux-signal", signal, prompt_path];
        let exec = self
            .inner
            .docker
            .create_exec(
                container_name,
                CreateExecOptions { cmd: Some(cmd), attach_stdout: Some(false), attach_stderr: Some(false), ..Default::default() },
            )
            .await?;
        self.inner.docker.start_exec(&exec.id, Some(StartExecOptions { detach: true, ..Default::default() })).await?;
        Ok(())
    }
}
