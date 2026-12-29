// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! One way to copy a SQLite database file: `VACUUM INTO` a temporary file
//! beside the destination, then rename it into place.
//!
//! Used by every copy srv makes of a store: the copy-forward of a previous
//! version's databases (`migrations/carry_forward.rs`), the pre-migration
//! snapshot (`snapshot.rs`) and the pre-migration backup
//! (`migrations/runner.rs`). A plain file copy of a database in WAL mode can
//! miss committed writes that are still only in its `-wal` file, and other
//! processes may hold the shared stores open while a copy is taken;
//! `VACUUM INTO` reads through SQLite, so the copy holds every committed
//! write. The source is opened read-only, so copying never writes to it.

use std::path::Path;

/// Why [`try_copy_database`] made no copy.
pub struct CopyFailure {
    pub why: String,
    /// SQLite found `src` itself damaged, or no database: another try can't end otherwise.
    pub damaged: bool,
}

impl From<String> for CopyFailure {
    fn from(why: String) -> Self {
        Self { why, damaged: false }
    }
}

fn sqlite_failure(what: String) -> impl FnOnce(rusqlite::Error) -> CopyFailure {
    use rusqlite::ErrorCode::{DatabaseCorrupt, NotADatabase};
    move |e| CopyFailure {
        why: format!("{what}: {e}"),
        damaged: matches!(&e, rusqlite::Error::SqliteFailure(f, _) if matches!(f.code, DatabaseCorrupt | NotADatabase)),
    }
}

/// A consistent copy of the SQLite database `src` at `dst`. `dst` is replaced
/// if it exists; a failed copy leaves no partial file behind.
pub fn copy_database(src: &Path, dst: &Path) -> Result<(), String> {
    try_copy_database(src, dst).map_err(|e| e.why)
}

/// [`copy_database`], telling a damaged source apart from every other failure.
pub fn try_copy_database(src: &Path, dst: &Path) -> Result<(), CopyFailure> {
    let tmp = dst.with_extension("db.copying");
    let _ = std::fs::remove_file(&tmp);
    let result = (|| {
        let conn = rusqlite::Connection::open_with_flags(
            src,
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )
        .map_err(sqlite_failure(format!("open {}", src.display())))?;
        conn.busy_timeout(std::time::Duration::from_secs(5)).map_err(|e| e.to_string())?;
        let tmp_str = tmp.to_str().ok_or_else(|| "the data path isn't UTF-8".to_string())?;
        conn.execute("VACUUM INTO ?1", [tmp_str])
            .map_err(sqlite_failure(format!("copy {}", src.display())))?;
        drop(conn);
        std::fs::rename(&tmp, dst).map_err(|e| format!("rename into {}: {e}", dst.display()).into())
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    result
}

/// A consistent copy of the SQLite database `src` at `dst` that leaves out
/// every row of `zone_tables` whose `zoneid` starts with `zone_prefix`.
///
/// The copy is written row by row, so the left-out rows' bytes are never
/// written to any file (a `VACUUM INTO` followed by a `DELETE` would write
/// them to the copy first and leave them in its free pages). The source is
/// opened read-only and read inside one transaction, so the copy is
/// consistent, and `dst` is replaced if it exists; a failed copy leaves no
/// partial file behind. Tables are created and filled first, then indexes,
/// triggers and views, so no trigger fires while the rows are copied.
/// Row ids of tables without an integer primary key are not preserved. A
/// database with a virtual table is refused.
pub fn copy_database_excluding_zones(
    src: &Path,
    dst: &Path,
    zone_prefix: &str,
    zone_tables: &[&str],
) -> Result<(), String> {
    use rusqlite::types::Value;

    let tmp = dst.with_extension("db.copying");
    let _ = std::fs::remove_file(&tmp);
    let result = (|| {
        let from = rusqlite::Connection::open_with_flags(
            src,
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )
        .map_err(|e| format!("open {}: {e}", src.display()))?;
        from.busy_timeout(std::time::Duration::from_secs(5)).map_err(|e| e.to_string())?;
        let to = rusqlite::Connection::open(&tmp).map_err(|e| format!("create {}: {e}", tmp.display()))?;

        from.execute_batch("BEGIN").map_err(|e| e.to_string())?;
        to.execute_batch("BEGIN").map_err(|e| e.to_string())?;

        let objects: Vec<(String, String, String)> = {
            let mut stmt = from
                .prepare("SELECT type, name, sql FROM sqlite_master WHERE sql IS NOT NULL AND name NOT LIKE 'sqlite_%' ORDER BY rowid")
                .map_err(|e| e.to_string())?;
            let rows = stmt
                .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
                .map_err(|e| e.to_string())?;
            rows.collect::<Result<_, _>>().map_err(|e: rusqlite::Error| e.to_string())?
        };
        if objects.iter().any(|(_, _, sql)| sql.trim_start().to_ascii_uppercase().starts_with("CREATE VIRTUAL")) {
            return Err("a virtual table can't be copied row by row".to_string());
        }
        let quote = |name: &str| format!("\"{}\"", name.replace('"', "\"\""));

        for (kind, name, sql) in &objects {
            if kind != "table" {
                continue;
            }
            to.execute_batch(sql).map_err(|e| format!("create table {name}: {e}"))?;
            let columns: Vec<String> = {
                let mut stmt = from.prepare(&format!("PRAGMA table_info({})", quote(name))).map_err(|e| e.to_string())?;
                let names = stmt.query_map([], |r| r.get::<_, String>(1)).map_err(|e| e.to_string())?;
                names.collect::<Result<_, _>>().map_err(|e: rusqlite::Error| e.to_string())?
            };
            let list = columns.iter().map(|c| quote(c)).collect::<Vec<_>>().join(", ");
            let filtered = zone_tables.contains(&name.as_str());
            if filtered && !columns.iter().any(|c| c == "zoneid") {
                return Err(format!("{name} has no zoneid column to filter on"));
            }
            let select = if filtered {
                format!("SELECT {list} FROM {} WHERE substr(\"zoneid\", 1, ?1) IS NOT ?2", quote(name))
            } else {
                format!("SELECT {list} FROM {}", quote(name))
            };
            let marks = vec!["?"; columns.len()].join(", ");
            let mut insert = to
                .prepare(&format!("INSERT INTO {} ({list}) VALUES ({marks})", quote(name)))
                .map_err(|e| e.to_string())?;
            let mut stmt = from.prepare(&select).map_err(|e| e.to_string())?;
            let queried = if filtered {
                stmt.query(rusqlite::params![zone_prefix.chars().count() as i64, zone_prefix])
            } else {
                stmt.query([])
            };
            let mut rows = queried.map_err(|e| format!("read {name}: {e}"))?;
            while let Some(row) = rows.next().map_err(|e| format!("read {name}: {e}"))? {
                let values: Vec<Value> =
                    (0..columns.len()).map(|i| row.get(i)).collect::<Result<_, _>>().map_err(|e| e.to_string())?;
                insert.execute(rusqlite::params_from_iter(values)).map_err(|e| format!("write {name}: {e}"))?;
            }
        }
        for (kind, name, sql) in &objects {
            if kind != "table" {
                to.execute_batch(sql).map_err(|e| format!("create {kind} {name}: {e}"))?;
            }
        }
        for pragma in ["user_version", "application_id"] {
            let value: i64 = from.query_row(&format!("PRAGMA {pragma}"), [], |r| r.get(0)).map_err(|e| e.to_string())?;
            to.execute_batch(&format!("PRAGMA {pragma} = {value}")).map_err(|e| e.to_string())?;
        }
        to.execute_batch("COMMIT").map_err(|e| e.to_string())?;
        from.execute_batch("COMMIT").map_err(|e| e.to_string())?;
        drop(to);
        drop(from);
        std::fs::rename(&tmp, dst).map_err(|e| format!("rename into {}: {e}", dst.display()))
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use rusqlite::Connection;

    fn wal_db_with_uncheckpointed_row(path: &Path) -> Connection {
        let conn = Connection::open(path).unwrap();
        conn.execute_batch(
            "PRAGMA journal_mode=WAL;
             PRAGMA wal_autocheckpoint=0;
             CREATE TABLE t (v TEXT);
             INSERT INTO t VALUES ('committed');",
        )
        .unwrap();
        conn
    }

    #[test]
    fn the_copy_includes_writes_still_in_the_wal() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("src.db");
        // Kept open, so the row stays in src.db-wal, not src.db.
        let _writer = wal_db_with_uncheckpointed_row(&src);

        let plain = dir.path().join("plain.db");
        std::fs::copy(&src, &plain).unwrap();
        let plain_rows: Result<i64, _> =
            Connection::open(&plain).unwrap().query_row("SELECT COUNT(*) FROM t", [], |r| r.get(0));
        assert!(plain_rows.is_err() || plain_rows.unwrap() == 0, "a plain copy misses the WAL");

        let dst = dir.path().join("dst.db");
        copy_database(&src, &dst).unwrap();
        let v: String = Connection::open(&dst).unwrap().query_row("SELECT v FROM t", [], |r| r.get(0)).unwrap();
        assert_eq!(v, "committed");
        assert!(!dst.with_extension("db.copying").exists(), "no temporary file is left behind");
    }

    fn zoned_db(path: &Path) {
        let conn = Connection::open(path).unwrap();
        conn.execute_batch(
            "CREATE TABLE zone_rows (zoneid TEXT NOT NULL, name TEXT NOT NULL, data BLOB, PRIMARY KEY (zoneid, name));
             CREATE TABLE other (zoneid TEXT, v TEXT);
             CREATE TABLE log (n INTEGER PRIMARY KEY, why TEXT);
             CREATE INDEX zone_rows_name ON zone_rows (name);
             CREATE TRIGGER zone_rows_log AFTER INSERT ON zone_rows BEGIN INSERT INTO log (why) VALUES ('insert'); END;
             INSERT INTO zone_rows VALUES ('agent:a:current', 'output', x'4d41524b45522d41');
             INSERT INTO zone_rows VALUES ('agent:a:archive:1', 'output', 'MARKER-B');
             INSERT INTO zone_rows VALUES ('block-1', 'term', 'terminal text');
             INSERT INTO zone_rows VALUES ('AGENT:upper', 'x', 'kept: the prefix is case sensitive');
             INSERT INTO other VALUES ('agent:a:current', 'not a zone table, copied whole');
             DELETE FROM log;
             PRAGMA user_version = 7;",
        )
        .unwrap();
    }

    #[test]
    fn a_copy_without_zones_leaves_the_excluded_rows_out_of_every_byte() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("src.db");
        zoned_db(&src);
        let dst = dir.path().join("dst.db");
        copy_database_excluding_zones(&src, &dst, "agent:", &["zone_rows"]).unwrap();

        let conn = Connection::open(&dst).unwrap();
        let kept: Vec<String> = conn
            .prepare("SELECT zoneid FROM zone_rows ORDER BY zoneid")
            .unwrap()
            .query_map([], |r| r.get(0))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        assert_eq!(kept, vec!["AGENT:upper", "block-1"]);
        let other: i64 = conn.query_row("SELECT COUNT(*) FROM other", [], |r| r.get(0)).unwrap();
        assert_eq!(other, 1, "a table that is not named is copied whole");
        let v: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0)).unwrap();
        assert_eq!(v, 7);
        // The index and the trigger came with it; the trigger did not fire for the copied rows.
        let schema: i64 = conn
            .query_row("SELECT COUNT(*) FROM sqlite_master WHERE name IN ('zone_rows_name', 'zone_rows_log')", [], |r| r.get(0))
            .unwrap();
        assert_eq!(schema, 2);
        let fired: i64 = conn.query_row("SELECT COUNT(*) FROM log", [], |r| r.get(0)).unwrap();
        assert_eq!(fired, 0);
        drop(conn);

        for entry in std::fs::read_dir(dir.path()).unwrap().flatten() {
            if entry.path() == src || entry.path().to_string_lossy().contains("src.db") {
                continue;
            }
            let bytes = std::fs::read(entry.path()).unwrap();
            assert!(!bytes.windows(8).any(|w| w == b"MARKER-B" || w == b"MARKER-A"), "{:?} holds an excluded row", entry.path());
        }
        assert!(!dst.with_extension("db.copying").exists());
    }

    #[test]
    fn a_zone_table_without_a_zoneid_column_is_refused_and_leaves_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("src.db");
        zoned_db(&src);
        let dst = dir.path().join("dst.db");
        assert!(copy_database_excluding_zones(&src, &dst, "agent:", &["log"]).is_err());
        assert!(!dst.exists());
        assert!(!dst.with_extension("db.copying").exists());
    }

    #[test]
    fn a_failed_copy_leaves_nothing_behind() {
        let dir = tempfile::tempdir().unwrap();
        let dst = dir.path().join("dst.db");
        assert!(copy_database(&dir.path().join("missing.db"), &dst).is_err());
        assert!(!dst.exists());
        assert!(!dst.with_extension("db.copying").exists());
    }
}
