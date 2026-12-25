// Copyright 2025, Command Line Inc.
// Copyright 2025-2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! FileStore offset-based read/write operations.



use rusqlite::{params, OptionalExtension};

use super::core::{FileStore, PART_DATA_SIZE};
use super::counter::DROP_EPOCH_SQL;
use super::parts::load_parts;
use super::FileOpts;
use crate::backend::storage::error::StoreError;

impl FileStore {
    /// Write data at a specific offset.
    /// The offset must be <= current file size.
    #[allow(dead_code)]
    #[track_caller]
    pub fn write_at(
        &self,
        zone_id: &str,
        name: &str,
        offset: i64,
        data: &[u8],
    ) -> Result<(), StoreError> {
        if data.is_empty() {
            return Ok(());
        }

        let key = (zone_id.to_string(), name.to_string());
        let now = agentmux_common::time::now_ms();

        let pds = PART_DATA_SIZE as i64;

        // Size and opts read from the database in the same transaction as the
        // writes (see `write_txn`): a cached size can predate another
        // process's append, and writing with it would shrink the file.
        let written = self.write_txn(|tx| {
            let (size, opts_json): (i64, String) = tx
                .query_row(
                    "SELECT size, opts FROM db_wave_file WHERE zoneid = ?1 AND name = ?2",
                    params![zone_id, name],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )
                .optional()?
                .ok_or(StoreError::NotFound)?;
            let opts: FileOpts = serde_json::from_str(&opts_json).unwrap_or_default();
            if offset > size {
                return Err(StoreError::Other(format!(
                    "offset {} exceeds file size {}",
                    offset, size
                )));
            }

            let new_size = std::cmp::max(size, offset + data.len() as i64);

            // Handle circular file data truncation
            let (actual_offset, actual_data) = if opts.circular && opts.maxsize > 0 {
                let start_cir_offset = new_size - opts.maxsize;
                if start_cir_offset > 0 {
                    let end = offset + data.len() as i64;
                    if end <= start_cir_offset {
                        // Entire write is before the circular window — no-op
                        return Ok(None);
                    }
                    if offset < start_cir_offset {
                        let skip = (start_cir_offset - offset) as usize;
                        (start_cir_offset, &data[skip..])
                    } else {
                        (offset, data)
                    }
                } else {
                    (offset, data)
                }
            } else {
                (offset, data)
            };

            // Compute affected parts
            let start_part = (actual_offset / pds) as i32;
            let end_part = ((actual_offset + actual_data.len() as i64 - 1) / pds) as i32;
            let mut data_pos = 0usize;
            // A write into compressed parts writes into rows (frames.rs).
            super::frames::unframe(tx, zone_id, name, start_part, end_part)?;

            for part_idx in start_part..=end_part {
                let part_start = part_idx as i64 * pds;
                let offset_in_part = if part_idx == start_part {
                    (actual_offset - part_start) as usize
                } else {
                    0
                };

                // Load existing part if needed
                let mut part_data: Vec<u8> = tx
                    .query_row(
                        "SELECT data FROM db_file_data WHERE zoneid = ?1 AND name = ?2 AND partidx = ?3",
                        params![zone_id, name, part_idx],
                        |row| row.get(0),
                    )
                    .optional()?
                    .unwrap_or_default();
                // Ensure part is large enough
                if part_data.len() < offset_in_part {
                    part_data.resize(offset_in_part, 0);
                }

                // Copy data into part
                let remaining = actual_data.len() - data_pos;
                let space = PART_DATA_SIZE - offset_in_part;
                let to_copy = remaining.min(space);

                if offset_in_part < part_data.len() {
                    // Overwrite existing bytes
                    let overwrite_end = (offset_in_part + to_copy).min(part_data.len());
                    let overwrite_len = overwrite_end - offset_in_part;
                    part_data[offset_in_part..offset_in_part + overwrite_len]
                        .copy_from_slice(&actual_data[data_pos..data_pos + overwrite_len]);
                    if to_copy > overwrite_len {
                        part_data.extend_from_slice(
                            &actual_data[data_pos + overwrite_len..data_pos + to_copy],
                        );
                    }
                } else {
                    part_data.extend_from_slice(&actual_data[data_pos..data_pos + to_copy]);
                }

                super::parts::put_part(tx, zone_id, name, part_idx, &part_data)?;
                data_pos += to_copy;
            }

            // An in-place overwrite can change any line: the counter can't
            // follow it, so the epoch is dropped (counter.rs).
            tx.execute(
                &format!(
                    "UPDATE db_wave_file SET size = ?1, modts = ?2, {DROP_EPOCH_SQL}
                     WHERE zoneid = ?3 AND name = ?4"
                ),
                params![new_size, now, zone_id, name],
            )?;
            Ok(Some((new_size, start_part, end_part)))
        })?;
        let Some((new_size, start_part, end_part)) = written else {
            return Ok(());
        };

        // Update cache
        let mut cache = self.cache.lock().unwrap();
        if let Some(entry) = cache.get_mut(&key) {
            if let Some(ref mut f) = entry.file {
                f.size = new_size;
                f.modts = now;
            }
            // Invalidate cached data entries for affected parts
            for part_idx in start_part..=end_part {
                entry.data_entries.remove(&part_idx);
            }
        }

        Ok(())
    }

    /// Read data at a specific offset and size.
    /// For circular files, adjusts offset if it falls before valid data range.
    /// Returns (adjusted_offset, data).
    ///
    /// Reads on a connection of its own, so an append never waits for it: the history scan reads whole
    /// conversations through here, and on a loaded machine one step takes seconds.
    #[track_caller]
    pub fn read_at(
        &self,
        zone_id: &str,
        name: &str,
        offset: i64,
        size: i64,
    ) -> Result<(i64, Vec<u8>), StoreError> {
        // One snapshot for the row and the parts: a trim (trim.rs) between the two would delete parts this
        // read was about to load, and the offset returned would be earlier than the body.
        self.read_conn(|conn| super::frames::in_snapshot(conn, || read_window(conn, zone_id, name, offset, size)))?
            .ok_or(StoreError::NotFound)
    }
}

/// [`FileStore::read_at`] on `conn`; `None` when there is no such file.
fn read_window(
    conn: &rusqlite::Connection,
    zone_id: &str,
    name: &str,
    offset: i64,
    size: i64,
) -> Result<Option<(i64, Vec<u8>)>, StoreError> {
    let Some(file) = super::trim::file_row(conn, zone_id, name)? else { return Ok(None) };

    if file.size == 0 {
        return Ok(Some((0, Vec::new())));
    }

    let data_len = file.data_length();
    let data_start = file.data_start_idx();

    // Adjust offset for circular files
    let mut actual_offset = offset;
    let mut actual_size = if size == 0 { data_len } else { size };

    if data_start > 0 {
        if actual_offset < data_start {
            let skip = data_start - actual_offset;
            actual_offset = data_start;
            // "To the end" is the whole window from its start, not the
            // window less what was skipped before it.
            if size != 0 {
                actual_size -= skip;
            }
        }
        if actual_size <= 0 {
            return Ok(Some((data_start, Vec::new())));
        }
    }

    // Clamp to available data
    if actual_offset >= file.size {
        return Ok(Some((actual_offset, Vec::new())));
    }
    let available = file.size - actual_offset;
    actual_size = actual_size.min(available);

    if actual_size <= 0 {
        return Ok(Some((actual_offset, Vec::new())));
    }

    let pds = PART_DATA_SIZE as i64;
    let start_part = (actual_offset / pds) as i32;
    let end_part = ((actual_offset + actual_size - 1) / pds) as i32;

    // Load parts from DB, past a damaged one (parts.rs).
    let parts_map = load_parts(conn, zone_id, name, start_part, end_part, file.size)?;

    // Assemble result
    let mut result = Vec::with_capacity(actual_size as usize);
    for part_idx in start_part..=end_part {
        if let Some(part_data) = parts_map.get(&part_idx) {
            let part_start = part_idx as i64 * pds;
            let skip = if part_start < actual_offset {
                (actual_offset - part_start) as usize
            } else {
                0
            };
            let remaining = actual_size as usize - result.len();
            // Not past the file's size (a tail row's slack, parts.rs `tail_capacity`).
            let content = part_data.len().min((file.size - part_start).max(0) as usize);
            let take = remaining.min(content.saturating_sub(skip));
            if take > 0 {
                result.extend_from_slice(&part_data[skip..skip + take]);
            }
        }
    }

    Ok(Some((actual_offset, result)))
}
