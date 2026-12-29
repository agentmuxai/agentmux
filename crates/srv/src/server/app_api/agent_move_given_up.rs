// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A move that was given up here while the other computer could not be told. It holds this computer's one place there until it is ended, and
//! the next move there would be refused. So it is noted, and ended there before the next move to that computer.
//!
//! A note names one move by its id, and the signer that offered it. The other computer ends a move only for the signer that offered it, and
//! only while it is offered or arriving, never one it is placing or has placed: a note can end that one move and nothing else.

use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::json;

use super::signer::{MoveSigner, MoveStep, Signed};
use super::Journal;
use crate::server::remote_ops::op::{OpStatus, RemoteOpResult};
use crate::server::remote_ops::send;
use crate::server::state::AppState;

/// The other computer keeps nothing of a move for longer than this.
const KEPT_MS: i64 = 24 * 60 * 60 * 1000;
/// How long someone who gives a move up waits for the other computer to be told.
const TELL_FOR: Duration = Duration::from_secs(6);
const REASON: &str = "a move that was given up is ended";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct GivenUp {
    move_id: String,
    dest_install: String,
    signed: Signed,
    agent: String,
    at_ms: i64,
}

fn dir() -> PathBuf {
    super::journals_dir().join("given-up")
}

fn path_in(dir: &Path, move_id: &str) -> PathBuf {
    dir.join(format!("{move_id}.json"))
}

/// Whether nothing is left to end there: it was ended, or that computer says that it knows no such move or that the move is past ending.
fn is_over(result: &RemoteOpResult) -> bool {
    match result.status {
        OpStatus::Done => true,
        OpStatus::Refused => matches!(result.refused_reason.as_deref(), Some("unknown_move" | "wrong_state")),
        _ => false,
    }
}

/// Ends the move of `journal` there, because it is given up here, or notes that it has to be ended. The computer that answers to the host's
/// name now is told only when it is the one the move was offered to.
pub(super) async fn give_up(state: &AppState, signer: &MoveSigner, agent: &str, journal: &Journal) {
    if journal.dest_install.is_empty() {
        return;
    }
    let same = send::resolve_peer(&state.lan_discovery.get_instances(), &journal.host).is_ok_and(|peer| peer.install_id == journal.dest_install);
    let told = match same {
        true => tokio::time::timeout(TELL_FOR, signer.call(state, &journal.host, MoveStep::Abort, json!({ "move_id": journal.move_id }), REASON)).await.ok(),
        false => None,
    };
    if !told.is_some_and(|answer| is_over(&answer)) {
        note(signer, agent, &journal.dest_install, &journal.move_id);
    }
}

/// Notes that the move `move_id` has to be ended at `dest_install`.
pub(super) fn note(signer: &MoveSigner, agent: &str, dest_install: &str, move_id: &str) {
    let given_up = GivenUp { move_id: move_id.to_string(), dest_install: dest_install.to_string(), signed: signer.signed(), agent: agent.to_string(), at_ms: agentmux_common::time::now_ms() };
    if let Err(error) = write_in(&dir(), &given_up) {
        tracing::warn!(move_id, %error, "agent move: that a move was given up could not be noted; the other computer lets go of it by itself after a day");
    }
}

fn write_in(dir: &Path, given_up: &GivenUp) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)?;
    std::fs::write(path_in(dir, &given_up.move_id), serde_json::to_vec(given_up)?)
}

/// The moves that are still to be ended at `dest_install`; the notes that are a day old are dropped.
fn owed_in(dir: &Path, dest_install: &str, now_ms: i64) -> Vec<GivenUp> {
    let mut owed = Vec::new();
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let path = entry.path();
        let Some(given_up) = std::fs::read(&path).ok().and_then(|bytes| serde_json::from_slice::<GivenUp>(&bytes).ok()) else { continue };
        if now_ms - given_up.at_ms > KEPT_MS {
            let _ = std::fs::remove_file(&path);
        } else if given_up.dest_install == dest_install {
            owed.push(given_up);
        }
    }
    owed
}

/// Before the next move to `host`, which is the computer `dest_install`: the moves that were given up are ended there. One that cannot be
/// ended now stays noted, and the other computer then says itself why it takes no further move.
pub(super) async fn end_there(state: &AppState, host: &str, dest_install: &str) {
    for given_up in owed_in(&dir(), dest_install, agentmux_common::time::now_ms()) {
        let signer = MoveSigner::of_given_up(&given_up.signed, &given_up.agent);
        let answer = signer.call(state, host, MoveStep::Abort, json!({ "move_id": given_up.move_id }), REASON).await;
        if is_over(&answer) {
            let _ = std::fs::remove_file(path_in(&dir(), &given_up.move_id));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_note_is_for_one_computer_and_is_dropped_after_a_day() {
        let keep = tempfile::tempdir().unwrap();
        let one = |id: &str, dest: &str, at_ms: i64| GivenUp { move_id: id.into(), dest_install: dest.into(), signed: Signed::Computer, agent: "Walker".into(), at_ms };
        let now = 10 * KEPT_MS;
        let fresh = one("m1", "there", now - 1000);
        for note in [&fresh, &one("m2", "elsewhere", now), &one("m3", "there", now - KEPT_MS - 1)] {
            write_in(keep.path(), note).unwrap();
        }
        std::fs::write(keep.path().join("odd.json"), b"{").unwrap();
        assert_eq!(owed_in(keep.path(), "there", now), vec![fresh]);
        assert!(!path_in(keep.path(), "m3").exists(), "the old one is dropped");
        assert!(path_in(keep.path(), "m2").exists(), "another computer's stays");
        assert!(owed_in(&keep.path().join("none"), "there", now).is_empty());
    }

    #[test]
    fn a_move_is_over_there_only_when_that_computer_says_so() {
        assert!(is_over(&RemoteOpResult::done(json!({}))));
        assert!(is_over(&RemoteOpResult::refused("unknown_move")));
        assert!(is_over(&RemoteOpResult::refused("wrong_state")), "it is placed there: nothing to end");
        for reason in ["unknown_sender", "unverified_sender", "busy", "remote_ops_off"] {
            assert!(!is_over(&RemoteOpResult::refused(reason)), "{reason}");
        }
        assert!(!is_over(&RemoteOpResult::failed("couldn't reach that machine")));
    }
}
