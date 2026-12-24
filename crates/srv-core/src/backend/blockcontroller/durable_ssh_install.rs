// Copyright 2025-2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What a durable SSH pane does when no helper answers on the host: installing it, what to do
//! when that fails, and what the host printed instead.

use agentmux_remote::frame::{Decoder, Frame};

use super::{helper_path, Run};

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
            let line = format!("The session on {} is kept, but AgentMux's helper isn't installed there: {why}. Press to try again.", self.conn);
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
}
