// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A desktop version's copy of the older version's data, between the end of its preparation and the first start of that
//! version that gets as far as recording itself (`upgrade_notice::init`). Until then it is only a copy: the older
//! version keeps everything, and once that one has been started again or has worked on, the next try copies afresh.
//! From that start the copy is provisional, as a Headless's is (`carry_forward::confirm_copy`).

use std::io::ErrorKind;
use std::path::Path;
use std::time::{Duration, SystemTime};

use super::carry_forward::{make_provisional, CONFIRM_AFTER, PROVISIONAL_FILE, UNFINISHED_FILE};
use crate::backend::old_versions::databases_written;

/// In a version's `data/db/`: its copy is prepared, and it has not started on it yet. Written when the copy began.
pub(super) const NOT_STARTED_FILE: &str = "carry-not-started";

/// Beside [`NOT_STARTED_FILE`] when that one could not be removed: the version has started all the same.
const STARTED_FILE: &str = "carry-started";

/// How long a prepared copy is taken as it is: the start that follows the preparation asks once more whether anything needs
/// preparing, and an older version that still runs writes all the time.
const JUST_PREPARED: Duration = Duration::from_secs(2 * 60);

/// A desktop is often closed before [`CONFIRM_AFTER`]. This long after its first start, a version nobody went back from is
/// confirmed when it starts again.
const SETTLED_AFTER: Duration = Duration::from_secs(24 * 60 * 60);

/// Whether the version of `db_dir` has never started on the copy that is prepared there.
pub(super) fn never_started(db_dir: &Path) -> bool {
    db_dir.join(NOT_STARTED_FILE).exists() && !db_dir.join(STARTED_FILE).exists()
}

/// The copy in `db_dir` is prepared: the "unfinished" mark becomes "not started".
pub(super) fn mark_waiting(db_dir: &Path) -> std::io::Result<()> {
    std::fs::rename(db_dir.join(UNFINISHED_FILE), db_dir.join(NOT_STARTED_FILE))
}

/// Whether the older version in `older` wrote to its databases after they were copied to `db_dir`, where nobody has worked
/// yet: it ran on the whole time, so its start doesn't say it. When something else only touched the files, the same data is
/// copied once more.
pub(super) fn written_since(older: &Path, db_dir: &Path) -> bool {
    let just_prepared = databases_written(db_dir).ok().flatten().is_none_or(|at| younger_than(at, JUST_PREPARED));
    let copied = std::fs::metadata(db_dir.join(NOT_STARTED_FILE)).and_then(|m| m.modified());
    !just_prepared && matches!((databases_written(older), copied), (Ok(Some(written)), Ok(copied)) if written > copied)
}

fn younger_than(at: SystemTime, age: Duration) -> bool {
    at.elapsed().map_or(true, |since| since < age)
}

/// How long the version of `data_dir`, starting now, serves before its copy is confirmed.
pub fn confirm_after(data_dir: &Path, hostless: bool) -> Duration {
    let first_start = std::fs::metadata(data_dir.join("db").join(PROVISIONAL_FILE)).and_then(|m| m.modified());
    let settled = !hostless && first_start.is_ok_and(|at| !younger_than(at, SETTLED_AFTER));
    if settled { Duration::ZERO } else { CONFIRM_AFTER }
}

/// The version of `data_dir` has started: people work in its data from here, and it is its own once it is confirmed. Does
/// nothing for data without the mark.
pub(crate) fn mark_started(data_dir: &Path) {
    let db = data_dir.join("db");
    if !db.join(NOT_STARTED_FILE).exists() {
        return;
    }
    if never_started(&db) {
        make_provisional(data_dir);
    }
    let removed = match std::fs::remove_file(db.join(NOT_STARTED_FILE)) {
        Err(e) if e.kind() != ErrorKind::NotFound => std::fs::write(db.join(STARTED_FILE), b"").map_err(|_| e),
        _ => Ok(()),
    };
    if let Err(e) = removed {
        tracing::warn!(error = %e, "carry-forward: couldn't record that this version has started on its data");
    }
}

#[cfg(test)]
#[path = "carry_started_tests.rs"]
mod tests;
