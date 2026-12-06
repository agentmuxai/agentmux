// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Whether an exec in a container is still alive.

use super::{ContainerError, ContainerManager};

impl ContainerManager {
    /// Whether the exec is still running, by the Docker socket: a finished exec with no code is not.
    pub async fn exec_running(&self, exec_id: &str) -> Result<bool, ContainerError> {
        Ok(self.inner.docker.inspect_exec(exec_id).await?.running == Some(true))
    }
}
