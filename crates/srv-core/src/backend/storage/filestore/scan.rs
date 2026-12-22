// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Reading everything a store holds, for whoever must know that something is nowhere in it. The other reads serve a lost
//! or damaged part as blank text; these say so.

use std::collections::HashMap;

use super::core::{FileStore, PART_DATA_SIZE};
use super::parts::{is_corrupt, load_range};
use crate::backend::storage::error::StoreError;

/// Parts read at a time (4 MiB).
const PARTS: i64 = 64;

impl FileStore {
    /// The zone, name and creation time of every file.
    pub fn every_file(&self) -> Result<Vec<(String, String, i64)>, StoreError> {
        self.read_conn(|conn| {
            let mut stmt = conn.prepare("SELECT zoneid, name, createdts FROM db_wave_file")?;
            let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
            Ok(rows.collect::<Result<_, _>>()?)
        })
    }

    /// Gives `each` the content of a file, piece by piece. `false` when a part of it is lost or damaged, which ends the
    /// read; a file that isn't there has no content.
    pub fn scan_file(&self, zone_id: &str, name: &str, mut each: impl FnMut(&[u8])) -> Result<bool, StoreError> {
        let Some(file) = self.read_conn(|conn| super::trim::file_row(conn, zone_id, name))? else { return Ok(true) };
        let part_size = PART_DATA_SIZE as i64;
        let mut at = file.data_start_idx();
        while at < file.size {
            let first = at / part_size;
            let last = ((file.size - 1) / part_size).min(first + PARTS - 1);
            let read = self.read_conn(|conn| match super::frames::in_snapshot(conn, || load_range(conn, zone_id, name, first as i32, last as i32)) {
                Err(StoreError::Sqlite(e)) if is_corrupt(&e) => Ok(None),
                parts => parts.map(Some),
            })?;
            let Some(parts): Option<HashMap<i32, Vec<u8>>> = read else { return Ok(false) };
            for idx in first..=last {
                let from = (at - idx * part_size) as usize;
                let to = (file.size - idx * part_size).min(part_size) as usize;
                let Some(piece) = parts.get(&(idx as i32)).and_then(|part| part.get(from..to)) else { return Ok(false) };
                each(piece);
                at = (idx + 1) * part_size;
            }
        }
        Ok(true)
    }
}
