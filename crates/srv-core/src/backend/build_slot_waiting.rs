// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Notices a build slot held long while others have waited long, and says so to the holder's agent. A hung run that
//! keeps using CPU (a test that loops) is not idle, and its owner otherwise learns of the queue behind it from the
//! others. Never stops anything.

use std::collections::HashMap;
use std::path::Path;

use agentmux_common::build_slot::{self as slot, SlotHolder};

/// The slot is held this long and the oldest waiter has waited this long.
pub const LONG_SECS: u64 = 10 * 60;

/// One lane whose line waits behind a long hold.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Crowded {
    pub holder: SlotHolder,
    pub held_secs: u64,
    pub waiting: usize,
    pub oldest_wait_secs: u64,
}

/// When each live ticket in `queue` was written first, in epoch seconds: the start of its name (`<epoch>-<pid>`).
fn queued_since(queue: &Path, now: u64) -> Vec<u64> {
    let Ok(tickets) = std::fs::read_dir(queue) else { return Vec::new() };
    tickets
        .flatten()
        .filter(|t| {
            let touched = t.metadata().and_then(|m| m.modified()).ok();
            let touched = touched.and_then(|at| at.duration_since(std::time::UNIX_EPOCH).ok());
            touched.is_some_and(|at| now.saturating_sub(at.as_secs()) <= slot::TICKET_MAX_SECS)
        })
        // A dot-file (a ticket being written, or a withdrawal) does not start with a number.
        .filter_map(|t| t.file_name().to_str()?.split_once('-')?.0.parse().ok())
        .collect()
}

/// The lanes under `root` where a hold and a wait have both passed [`LONG_SECS`] at `now`. Where a lane has several
/// slots, its longest hold is the one named.
pub fn crowded(root: &Path, now: u64) -> Vec<Crowded> {
    [("slot", "queue"), ("slot-light", "queue-light")]
        .iter()
        .filter_map(|(first, queue)| {
            let since = queued_since(&root.join(queue), now);
            let oldest_wait_secs = now.saturating_sub(*since.iter().min()?);
            let holder = std::iter::once(first.to_string())
                .chain((2..=16).map(|n| format!("{first}-{n}")))
                .filter_map(|name| slot::read_holder_at(&root.join(name), now))
                .min_by_key(|h| h.since_ms)?;
            let held_secs = now.saturating_sub(holder.since_ms / 1000);
            (held_secs >= LONG_SECS && oldest_wait_secs >= LONG_SECS).then_some(Crowded { holder, held_secs, waiting: since.len(), oldest_wait_secs })
        })
        .collect()
}

/// Which holds have been told of their line, so each hears of it at most once every `again` seconds.
#[derive(Debug, Default)]
pub struct Told(HashMap<String, u64>);

impl Told {
    pub fn due(&mut self, token: &str, now: u64, again: u64) -> bool {
        self.0.retain(|_, at| now.saturating_sub(*at) < again);
        if self.0.contains_key(token) {
            return false;
        }
        self.0.insert(token.to_string(), now);
        true
    }
}

/// What the holder's agent is told.
pub fn note_text(c: &Crowded) -> String {
    let command: String = c.holder.command.chars().map(|ch| if ch.is_control() { ' ' } else { ch }).collect();
    let process = c.holder.process_id().map(|pid| format!(" (process id {pid})")).unwrap_or_default();
    format!(
        "{waiting} other run(s) wait for the build slot you hold, the oldest for {oldest} min. You have held it for {held} min: {command}\n\
         If the run is working and still wanted, do nothing. If it is hung or no longer needed, end it{process} so the others can start. \
         AgentMux has not stopped it.",
        waiting = c.waiting,
        oldest = c.oldest_wait_secs / 60,
        held = c.held_secs / 60,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn touched(path: &Path, at: u64) {
        let file = std::fs::File::options().write(true).create(true).truncate(false).open(path).unwrap();
        file.set_modified(std::time::UNIX_EPOCH + Duration::from_secs(at)).unwrap();
    }

    /// A slot held since `start` and a queue with one ticket written at `queued`, both alive at `now`.
    fn lane(root: &Path, dir: &str, queue: &str, start: u64, queued: u64, now: u64) {
        let slot = root.join(dir);
        std::fs::create_dir_all(&slot).unwrap();
        std::fs::write(slot.join("owner"), format!("agent=lazo\npid=700\nwinpid=700\ntoken=tok-{dir}\nstart={start}\ncmd=npx vitest\n")).unwrap();
        touched(&slot.join("heartbeat"), now);
        std::fs::create_dir_all(root.join(queue)).unwrap();
        touched(&root.join(queue).join(format!("{queued}-41")), now);
    }

    const NOW: u64 = 2_000_000;

    #[test]
    fn a_long_hold_with_a_long_wait_is_reported_on_either_lane() {
        for (dir, queue) in [("slot", "queue"), ("slot-light", "queue-light")] {
            let tmp = tempfile::tempdir().unwrap();
            lane(tmp.path(), dir, queue, NOW - 13 * 60, NOW - 11 * 60, NOW);
            // A ticket nobody touches, and a withdrawal: neither is a waiter.
            touched(&tmp.path().join(queue).join(format!("{}-7", NOW - 3600)), NOW - 3600);
            touched(&tmp.path().join(queue).join(format!(".withdrawn-{}-8", NOW - 3600)), NOW);
            let found = crowded(tmp.path(), NOW);
            assert_eq!(found.len(), 1, "{dir}: {found:?}");
            assert_eq!((found[0].waiting, found[0].held_secs, found[0].oldest_wait_secs), (1, 13 * 60, 11 * 60));
            let text = note_text(&found[0]);
            assert!(text.contains("1 other run") && text.contains("13 min: npx vitest") && text.contains("has not stopped it"), "{text}");
        }
    }

    #[test]
    fn a_short_hold_or_a_short_wait_or_an_empty_line_says_nothing() {
        for (start, queued) in [(NOW - 9 * 60, NOW - 30 * 60), (NOW - 30 * 60, NOW - 9 * 60)] {
            let tmp = tempfile::tempdir().unwrap();
            lane(tmp.path(), "slot", "queue", start, queued, NOW);
            assert!(crowded(tmp.path(), NOW).is_empty());
        }
        let tmp = tempfile::tempdir().unwrap();
        lane(tmp.path(), "slot", "queue", NOW - 3600, NOW - 3600, NOW);
        std::fs::remove_file(tmp.path().join("queue").join(format!("{}-41", NOW - 3600))).unwrap();
        assert!(crowded(tmp.path(), NOW).is_empty(), "nobody waits");
    }

    #[test]
    fn a_hold_is_told_once_until_the_time_to_say_it_again() {
        let mut told = Told::default();
        assert!(told.due("a", NOW, 3600));
        assert!(!told.due("a", NOW + 60, 3600));
        assert!(told.due("b", NOW + 60, 3600), "another holder");
        assert!(told.due("a", NOW + 3600, 3600));
    }
}
