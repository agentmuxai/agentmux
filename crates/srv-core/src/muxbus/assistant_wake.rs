// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The wake for connected assistants' tool calls: AgentMux Cloud sends a frame saying a call is waiting, and the loop that
//! pulls and answers them (`srv::server::assistant`) runs now instead of at its next timer. The frame carries nothing
//! else: what to pull is fetched with the person's own sign-in.

use std::sync::OnceLock;

use tokio::sync::Notify;

/// The one notifier the subscriber signals and the pull loop waits on.
pub fn notifier() -> &'static Notify {
    static WAKE: OnceLock<Notify> = OnceLock::new();
    WAKE.get_or_init(Notify::new)
}

/// Ask the pull loop to run now. A signal sent while the loop is busy is kept for its next wait.
pub fn kick() {
    notifier().notify_one();
}

#[cfg(test)]
mod tests {
    #[tokio::test]
    async fn a_kick_before_the_wait_is_not_lost() {
        super::kick();
        tokio::time::timeout(std::time::Duration::from_secs(1), super::notifier().notified()).await.expect("the kick was kept");
    }
}
