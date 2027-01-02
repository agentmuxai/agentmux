// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! How an App Server's process ended: the signal, the end of its error output, and the class of the exit.

use std::process::ExitStatus;
use std::sync::atomic::Ordering;

use super::{AppServerError, AppServerExit, AppServerProcess};
use crate::backend::blockcontroller::core;

impl AppServerProcess {
    /// The signal that ended the process, once it has ended and when one did.
    pub(in crate::backend::blockcontroller) fn exit_signal(&self) -> Option<i32> {
        self.exit_status.borrow().as_ref()?.as_ref().ok().and_then(core::exit_signal)
    }

    /// Resolves once the process has ended. It does not keep the process, as one that holds the `Arc` would.
    pub(in crate::backend::blockcontroller) fn ended(&self) -> impl std::future::Future<Output = ()> + Send + 'static {
        let mut exit_status = self.exit_status.clone();
        async move {
            let _ = exit_status.wait_for(Option::is_some).await;
        }
    }

    /// The end of what the process wrote to its error output so far.
    pub(in crate::backend::blockcontroller) fn stderr_snapshot(&self) -> String {
        self.stderr_tail.lock().unwrap().snapshot()
    }

    pub(super) fn classify_exit(&self, status: ExitStatus) -> AppServerExit {
        let stderr_tail = self.stderr_snapshot();
        if let Some(AppServerError::Protocol(message)) = self.transport.failure() {
            return AppServerExit::ProtocolViolation {
                message,
                stderr_tail,
            };
        }
        if !self.transport.is_initialized() {
            return AppServerExit::BeforeInitialize {
                code: status.code(),
                stderr_tail,
            };
        }
        if !status.success() {
            return AppServerExit::NonZero {
                code: status.code(),
                stderr_tail,
            };
        }
        if self.shutdown_requested.load(Ordering::Acquire) {
            AppServerExit::Clean {
                code: status.code(),
                stderr_tail,
            }
        } else {
            AppServerExit::UnexpectedEof { stderr_tail }
        }
    }
}
