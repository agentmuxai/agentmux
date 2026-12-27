// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What a repair of the shared transcript store that worked ([`repair`]) does with the notices of the damage
//! ([`damage`]): it closes them, and one new notice says what came of it. A notice of damage asks for a restart; left
//! open after the repair it would ask for one again and again.
//!
//! Each version of AgentMux keeps its own notices, but the store and the record of its last repair are shared. So this
//! runs at every start and goes by that record: a repair another version ran settles this version's notices too.

use std::collections::BTreeSet;
use std::path::Path;

use agentmux_common::incidents::{self, Incident};

use super::damage::{self, INCIDENT_KIND};
use crate::backend::storage::filestore::repair::{self, Last, Outcome};

/// The `kind` of the notice that says what a repair did.
pub const REPAIRED_KIND: &str = "transcript_repaired";

/// The `kind` of the notice that says conversations are still to be put back.
pub const WAITING_KIND: &str = "transcript_restore_waiting";

/// What that notice says, while a start can still put them back and after a repair was given up.
const TRIED_AGAIN: &str = "AgentMux couldn't put the damaged conversations back from other copies at this start. It tries again the next time it starts.";
const AFTER_A_REPAIR: &str = "AgentMux couldn't repair the database, so damaged conversations from an earlier repair are not put back yet. It puts them back after a repair that works.";

/// Agents named in the notice; the rest are counted.
const NAMED: usize = 3;

/// At a start, once a repair that was asked for has had its turn (`ran`, if there was one) and before the store opens.
pub fn settle_at_start(db: &Path, ran: Option<&Outcome>, now_ms: u64) {
    if let Some(dir) = std::env::var_os("AGENTMUX_DATA_DIR").filter(|d| !d.is_empty()) {
        settle(Path::new(&dir), &settling(db, ran, now_ms));
        say_if_given_up(Path::new(&dir), db);
        say_if_owed(Path::new(&dir), db, ran.is_some(), now_ms);
    }
}

/// What settles the notices older than it, in order: the rebuilds the record still carries, the last repair, when it worked
/// and is finished, and this start's check that found the store sound, which leaves no record.
fn settling(db: &Path, ran: Option<&Outcome>, now_ms: u64) -> Vec<Last> {
    let (asked, last) = repair::status(db);
    // The record is written before the rebuilt store is moved in. While the repair is still asked for, that may have failed.
    // While conversations are still to be put back, it is the start that does it which tells.
    if asked.is_some() || owed(last.as_ref()) {
        return Vec::new();
    }
    let earlier = last.as_ref().map(|l| l.earlier.clone()).unwrap_or_default();
    let repaired = last.filter(|l| l.error.is_none());
    let sound = matches!(ran, Some(Outcome::NotNeeded)).then(|| Last { at_ms: now_ms, ..Default::default() });
    earlier.into_iter().chain(repaired).chain(sound).collect()
}

/// Whether conversations of the last repair are still to be put back.
fn owed(last: Option<&Last>) -> bool {
    last.is_some_and(|l| l.restore_pending)
}

/// A start that tried a repair and left conversations to be put back says so, once, beside the notices of the damage,
/// which stay open. It closes when none are left.
fn say_if_owed(dir: &Path, db: &Path, tried: bool, now_ms: u64) {
    let (asked, last) = repair::status(db);
    // While the repair is still asked for, the record may be of a swap that failed.
    if asked.is_some() {
        return;
    }
    let path = dir.join(incidents::FILE_NAME);
    let open: Vec<Incident> = incidents::read(&path, usize::MAX).into_iter().filter(|i| i.acknowledged_at_ms.is_none()).collect();
    let said = || open.iter().filter(|i| i.kind == WAITING_KIND);
    let close = || said().try_for_each(|i| incidents::append_ack(&path, &i.id, now_ms));
    let written = match last.filter(|l| owed(Some(l))) {
        None => close(),
        Some(last) => {
            let line = if last.error.is_some() { AFTER_A_REPAIR } else { TRIED_AGAIN };
            // A start that tried says where things stand. One that tried nothing only corrects a line that no longer holds:
            // another version's repair was given up.
            let due = tried && open.iter().any(|i| i.kind == INCIDENT_KIND) || last.error.is_some() && said().next().is_some();
            if !due || said().any(|i| i.did.iter().any(|d| d == line)) {
                Ok(())
            } else {
                let mut i = Incident::new(WAITING_KIND, "Some saved conversations are not put back yet", "srv");
                i.did.push(line.to_string());
                // The new one first: if it can't be written, one that says otherwise stays.
                incidents::append(&path, &i).and_then(|()| close())
            }
        }
    };
    if let Err(e) = written {
        tracing::warn!(error = %e, "history repair: couldn't update the notice of what is still to be put back");
    }
}

/// The repair that open notices ask a restart for was given up: each says so instead. A notice written since has a request
/// of its own.
fn say_if_given_up(dir: &Path, db: &Path) {
    let (None, Some(last)) = repair::status(db) else { return };
    if last.error.is_none() {
        return;
    }
    let path = dir.join(incidents::FILE_NAME);
    for old in incidents::read(&path, usize::MAX) {
        if old.kind != INCIDENT_KIND || old.acknowledged_at_ms.is_some() || old.at_ms >= last.at_ms {
            continue;
        }
        let Some(again) = damage::without_a_repair(&old) else { continue };
        // The new one first: if it can't be written, the old one stays.
        if let Err(e) = incidents::append(&path, &again).and_then(|()| incidents::append_ack(&path, &old.id, again.at_ms)) {
            tracing::warn!(error = %e, id = %old.id, "history repair: couldn't say that the repair was given up");
        }
    }
}

/// Close the open notices of damage in `dir` that are older than what was done since, and record what was done: `done`,
/// oldest first. Returns the new notices; none when no notice of damage was open.
fn settle(dir: &Path, done: &[Last]) -> Vec<Incident> {
    let path = dir.join(incidents::FILE_NAME);
    let open: Vec<Incident> = incidents::read(&path, usize::MAX)
        .into_iter()
        .filter(|i| i.kind == INCIDENT_KIND && i.acknowledged_at_ms.is_none())
        .collect();
    let mut left: Vec<&Incident> = open.iter().collect();
    let mut told = Vec::new();
    for last in done {
        let covers = |i: &Incident| i.at_ms < last.at_ms;
        // A rebuild is told even when an older one covers the same notices: it has its own losses and kept copy. A check
        // that rebuilt nothing is told only for damage no rebuild covers.
        let news = if last.before_bytes > 0 { open.iter().any(covers) } else { left.iter().any(|i| covers(i)) };
        if news {
            told.push(notice(last));
            left.retain(|i| !covers(i));
        }
    }
    // The new notices first: if one can't be written, the old ones stay.
    if let Err(e) = told.iter().try_for_each(|i| incidents::append(&path, i)) {
        tracing::warn!(error = %e, "history repair: couldn't record what it did as a notice");
        return Vec::new();
    }
    let Some(at_ms) = told.first().map(|i| i.at_ms) else { return told };
    for i in open.iter().filter(|i| !left.iter().any(|l| l.id == i.id)) {
        if let Err(e) = incidents::append_ack(&path, &i.id, at_ms) {
            tracing::warn!(error = %e, id = %i.id, "history repair: couldn't close the notice of the damage");
        }
    }
    tracing::info!(closed = open.len() - left.len(), "history repair: the notices of the damage are closed");
    told
}

fn notice(last: &Last) -> Incident {
    // Known before the rebuilt store is moved in, so a repair that was cut off right after it has it too.
    let rebuilt = last.before_bytes > 0;
    let (what, did) = if rebuilt {
        ("The shared history database was repaired", "AgentMux rebuilt it from everything it could still read, and the rebuilt database passed its check.")
    } else {
        ("The shared history database is sound again", "AgentMux checked it at the start and found no damage, so it was not rebuilt.")
    };
    let mut i = Incident::new(REPAIRED_KIND, what, "srv");
    i.did.push(did.to_string());
    if !last.damaged_zones.is_empty() {
        // The record doesn't say how many were found.
        i.did.push("It also looked for an older whole copy of each damaged conversation, and put back any it found.".to_string());
    }
    if let Some(name) = Path::new(&last.kept_as).file_name() {
        i.did.push(format!("The damaged file is kept as {} in shared/agents/transcripts.", name.to_string_lossy()));
    }
    i.did.push("You need not do anything.".to_string());
    if last.rows_lost > 0 {
        i.lost.push(lost(last));
    } else if rebuilt && !last.original_verified {
        i.lost.push("Perhaps nothing. AgentMux couldn't make sure that the damaged file holds nothing more.".to_string());
    }
    i
}

/// What could not be read, and whose it was. "At least": what the damaged index no longer lists is not counted.
fn lost(last: &Last) -> String {
    let pieces = if last.rows_lost == 1 { "At least 1 piece of saved data".to_string() } else { format!("At least {} pieces of saved data", last.rows_lost) };
    let lost_in = last.damaged_zones.iter().filter(|z| !last.put_back_only.contains(z));
    let whose: BTreeSet<String> = lost_in.map(|z| damage::owner_of(z)).collect();
    let mut names: Vec<String> = whose.iter().take(NAMED).cloned().collect();
    if whose.len() > NAMED {
        names.push(format!("{} more", whose.len() - NAMED));
    }
    match names.pop() {
        None => format!("{pieces} on the damaged pages."),
        Some(only) if names.is_empty() => format!("{pieces} on the damaged pages, from {only}."),
        Some(end) => format!("{pieces} on the damaged pages, from {} and {end}.", names.join(", ")),
    }
}

#[cfg(test)]
#[path = "repaired_tests.rs"]
mod tests;
