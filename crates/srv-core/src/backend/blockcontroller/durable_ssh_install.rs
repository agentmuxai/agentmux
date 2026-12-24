// Copyright 2025-2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What a durable SSH pane does when no helper answers on the host: installing it, what to do
//! when that fails, and what the host printed instead.

use std::sync::atomic::Ordering;
use std::time::Duration;

use agentmux_remote::frame::{Decoder, Frame};

use super::{helper_path, Run};
use crate::backend::remote::helper_consent::{self, Need};
use crate::backend::remote::{helper_install, sessions};

/// How long each `ssh` of a closing pane's `end` may take.
const END_LIMIT: Duration = Duration::from_secs(10);

/// Why the helper was not installed: `refused` by the person or a setting (asking again changes nothing), or the
/// install itself failed.
pub(super) struct InstallFailed {
    pub(super) refused: bool,
    pub(super) why: String,
}

/// What a pane does about a helper it could not install.
pub(super) enum Missing {
    /// It never had a session: go on without one.
    Plain(String),
    /// Refused, with a session there: say this and wait for the person.
    WaitForUser(String),
    /// The install failed, with a session there: try again.
    Retry,
}

/// The frames in `bytes`. `None` when they are not the helper's protocol: before the attach, their
/// first line is then kept in `unreadable`, to show as the reason.
pub(super) fn frames_of(decoder: &mut Decoder, bytes: &[u8], attached: bool, unreadable: &mut Option<String>) -> Option<Vec<Frame>> {
    let frames = decoder.push(bytes).ok();
    if frames.is_none() && !attached {
        *unreadable = String::from_utf8_lossy(bytes)
            .lines()
            .map(str::trim)
            .find(|l| !l.is_empty())
            .map(|l| l.chars().take(200).collect());
    }
    frames
}

/// `stderr`, with what the host printed instead of the helper answering.
pub(super) fn with_host_line(stderr: String, unreadable: Option<String>) -> String {
    match unreadable {
        Some(line) => format!("{}\nthe host printed {line:?} instead of the helper answering", stderr.trim_end()),
        None => stderr,
    }
}

impl Run {
    /// The attach found no helper: install it, once. `None` when that worked (attach again),
    /// otherwise what to do about not having it.
    pub(super) async fn helper_missing(&self, installed_once: &mut bool, ever_attached: bool, noted_drop: &mut bool) -> Option<Missing> {
        let failed = if *installed_once {
            InstallFailed { refused: false, why: format!("it still isn't runnable after installing it ({})", helper_path()) }
        } else {
            *installed_once = true;
            self.install_helper().await.err()?
        };
        // A pane that had a session keeps it: the upgrade left the helper out, not the session.
        if !ever_attached && self.read_offset() == 0 {
            return Some(Missing::Plain(failed.why));
        }
        let why = failed.why;
        if failed.refused {
            let line = format!(
                "The session on {} is kept, but AgentMux's helper isn't installed there: {why}. To install it, set this host's helper to Always in Connectors > Remotes, then press to try again.",
                self.conn
            );
            return Some(Missing::WaitForUser(line));
        }
        *installed_once = false;
        if !*noted_drop {
            self.note(&format!(
                "AgentMux's helper couldn't be installed on {}: {why}. The session there is kept; trying again…",
                self.conn
            ))
            .await;
            *noted_drop = true;
        }
        Some(Missing::Retry)
    }

    /// Put this version's helper on the host (`helper_install::ensure`), saying so in the pane, once the user has said
    /// yes (`helper_consent`), or with no new question for the upgrade [`Run::upgrades_a_waiting_session`] names. `Err`
    /// says why not.
    pub(super) async fn install_helper(&self) -> Result<(), InstallFailed> {
        // After another pane's Not now, or (durable only by default) its failed try, this asks nothing and installs
        // nothing (`Need`).
        let need = Need::Terminal { by_default: self.by_default };
        // Read before the yes is looked for: a removal confirmed from here on takes it back.
        let before = helper_install::removals(&self.conn);
        if !self.upgrades_a_waiting_session(need).await {
            helper_consent::allow_install(&self.conn, Some(&self.block_id), need)
                .await
                .map_err(|why| InstallFailed { refused: true, why })?;
        }
        helper_install::ensure(&self.host, &self.conn, &self.session, before, |size| {
            self.note_owned(format!(
                "Installing AgentMux's helper on {} ({} KB, in ~/.agentmux-remote) so this pane can stay alive…",
                self.conn,
                size / 1024
            ))
        })
        .await
        .map_err(|e| InstallFailed { refused: false, why: format!("installing it failed: {e}") })
    }

    /// Whether installing now is the upgrade of a session this pane has waiting, held by an older helper, on a host
    /// where the person said yes before. Everything else is asked about (spec §4.9).
    pub(super) async fn upgrades_a_waiting_session(&self, need: Need) -> bool {
        self.read_offset() > 0
            && helper_consent::upgrade_without_asking(&self.conn, Some(&self.block_id), need)
            && sessions::older_helper_holds(&self.host, &self.session).await
    }

    /// End the session on the host: a pane closed while disconnected must not leave its shell running there with
    /// nothing able to reach it. Best effort, bounded; the person is told when it may still be running.
    pub(super) async fn end_remote(&self) {
        let Some(line) = self.end_or_say_why().await else { return };
        tracing::warn!(connection = %self.conn, session = %self.session, "a closed pane's session could not be ended");
        let router = self.broker.as_ref().and_then(crate::backend::notify::router::get);
        if let Some(router) = router {
            router.session_left_running(&format!("session:{}", self.session), &self.conn, line);
        }
    }

    /// [`Run::end_remote`] without the telling: what to tell, when the session this pane had may still be running.
    pub(super) async fn end_or_say_why(&self) -> Option<String> {
        let run = |cmd: String| {
            let host = &self.host;
            async move { host.run(&cmd, None, END_LIMIT).await }
        };
        let why = sessions::end_held(run, &self.session).await.err()?;
        self.had_session.load(Ordering::SeqCst).then(|| {
            format!(
                "The session this pane had on {} may still be running there ({why}). End it from Connectors > Remotes > Sessions.",
                self.conn
            )
        })
    }
}
