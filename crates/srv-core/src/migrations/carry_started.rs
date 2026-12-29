// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A desktop version's copy of the older version's data, between the end of its preparation and the first start of that
//! version that gets as far as recording itself (`upgrade_notice::init`). Until then it is only a copy: the older
//! version keeps everything, and once that one has been started again, the next try copies afresh.

use std::io::ErrorKind;
use std::path::Path;

use super::carry_forward::{retire_carried_dirs, UNFINISHED_FILE};

/// In a version's `data/db/`: its copy is prepared, and it has not started on it yet. Written when the copy began.
pub(super) const NOT_STARTED_FILE: &str = "carry-not-started";

/// Beside [`NOT_STARTED_FILE`] when that one could not be removed: the version has started all the same.
const STARTED_FILE: &str = "carry-started";

/// Whether the version of `db_dir` has never started on the copy that is prepared there.
pub(super) fn never_started(db_dir: &Path) -> bool {
    db_dir.join(NOT_STARTED_FILE).exists() && !db_dir.join(STARTED_FILE).exists()
}

/// The copy in `db_dir` is prepared: the "unfinished" mark becomes "not started".
pub(super) fn mark_waiting(db_dir: &Path) -> std::io::Result<()> {
    std::fs::rename(db_dir.join(UNFINISHED_FILE), db_dir.join(NOT_STARTED_FILE))
}

/// The version of `data_dir` has started: the data is its own from here, and what was copied for it to hold in one place
/// leaves the older version. Does nothing for data without the mark.
pub(crate) fn mark_started(data_dir: &Path) {
    let db = data_dir.join("db");
    if !db.join(NOT_STARTED_FILE).exists() {
        return;
    }
    let first = never_started(&db);
    let removed = match std::fs::remove_file(db.join(NOT_STARTED_FILE)) {
        Err(e) if e.kind() != ErrorKind::NotFound => std::fs::write(db.join(STARTED_FILE), b"").map_err(|_| e),
        _ => Ok(()),
    };
    match removed {
        Ok(()) if first => retire_carried_dirs(data_dir),
        Ok(()) => {}
        Err(e) => tracing::warn!(error = %e, "carry-forward: couldn't record that this version has started on its data"),
    }
}

#[cfg(test)]
#[path = "carry_started_tests.rs"]
mod tests;
