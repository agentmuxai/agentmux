// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The backup taken before a batch of migrations, and its pruning. Moved out
//! of `runner.rs` to keep it under the 1500-line limit.

use std::path::Path;

/// Copy the stores a migration batch may write to
/// `<home>/shared/backups/pre-migration-<version>-<ts>/`, as a splash step.
/// `objects.db` is skipped when this process copied it forward from the
/// previous version: that version's folder still holds it untouched.
pub(super) fn backup_stores(home: &Path, shared_store_path: &Path, data_dir: &Path) -> std::io::Result<()> {
    let skip_objects = crate::migrations::carry_forward::carried_forward_this_run();
    crate::boot_timing::step("backup", "Backing up your data", || {
        backup_stores_to(home, shared_store_path, data_dir, skip_objects)
    })
}

fn backup_stores_to(home: &Path, shared_store_path: &Path, data_dir: &Path, skip_objects: bool) -> std::io::Result<()> {
    let version = env!("CARGO_PKG_VERSION");
    let ts = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let identity_store = super::own_state::identity_store_beside(home, shared_store_path);
    let state = identity_store.parent().map(Path::to_path_buf).unwrap_or_else(|| home.join("shared"));
    let backup_dir = state.join("backups").join(format!("pre-migration-{}-{}", version, ts));
    let new = !backup_dir.exists();
    std::fs::create_dir_all(&backup_dir)?;
    let copied = copy_stores(shared_store_path, &identity_store, data_dir, &backup_dir, skip_objects);
    // A partial folder is no backup, and on a full disk each retry would leave one more.
    if copied.is_err() && new {
        let _ = std::fs::remove_dir_all(&backup_dir);
    }
    prune_old_backups(&state);
    copied
}

fn copy_stores(shared_store_path: &Path, identity_store: &Path, data_dir: &Path, backup_dir: &Path, skip_objects: bool) -> std::io::Result<()> {
    // VACUUM INTO, not a file copy: other processes hold the shared stores open
    // and a file copy misses their -wal. Global migrations write identity-store.db.
    let objects_db = data_dir.join("db").join("objects.db");
    for (src, name) in [(shared_store_path, "store.db"), (objects_db.as_path(), "objects.db"), (identity_store, "identity-store.db")] {
        if src.exists() && !(skip_objects && name == "objects.db") {
            crate::backend::storage::db_copy::copy_database(src, &backup_dir.join(name)).map_err(std::io::Error::other)?;
        }
    }
    Ok(())
}

/// Removes backups older than 30 days, and of each version all but the first (from before anything of that version ran)
/// and the newest: a start that fails and is retried would otherwise add a full copy of the stores each time.
fn prune_old_backups(state: &Path) {
    let backups_dir = state.join("backups");
    let cutoff = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
        .saturating_sub(30 * 24 * 60 * 60); // 30 days

    let Ok(entries) = std::fs::read_dir(&backups_dir) else { return };
    let mut per_version: std::collections::HashMap<String, Vec<(u64, std::path::PathBuf)>> = Default::default();
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().to_string();
        // "pre-migration-<version>-<ts>"
        let Some((of, ts)) = name.rsplit_once('-').and_then(|(of, ts)| Some((of, ts.parse::<u64>().ok()?))) else { continue };
        if ts < cutoff {
            let _ = std::fs::remove_dir_all(&path);
        } else if let Some(version) = of.strip_prefix("pre-migration-") {
            per_version.entry(version.to_string()).or_default().push((ts, path));
        }
    }
    for mut backups in per_version.into_values() {
        backups.sort();
        backups.pop();
        for (_, between) in backups.into_iter().skip(1) {
            let _ = std::fs::remove_dir_all(between);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn db(path: &Path) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        rusqlite::Connection::open(path).unwrap().execute_batch("CREATE TABLE t (v);").unwrap();
    }

    fn backed_up(home: &Path) -> Vec<String> {
        let dir = std::fs::read_dir(home.join("shared/backups")).unwrap().next().unwrap().unwrap().path();
        let mut names: Vec<String> =
            std::fs::read_dir(dir).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
        names.sort();
        names
    }

    #[test]
    fn the_backup_covers_the_shared_stores_and_objects_db() {
        let home = tempfile::tempdir().unwrap();
        let data = tempfile::tempdir().unwrap();
        db(&home.path().join("shared/store.db"));
        db(&home.path().join("shared/identity-store.db"));
        db(&data.path().join("db/objects.db"));
        backup_stores_to(home.path(), &home.path().join("shared/store.db"), data.path(), false).unwrap();
        assert_eq!(backed_up(home.path()), vec!["identity-store.db", "objects.db", "store.db"]);
    }

    #[test]
    fn retries_keep_only_the_first_and_the_newest_backup_of_a_version() {
        let home = tempfile::tempdir().unwrap();
        let data = tempfile::tempdir().unwrap();
        db(&home.path().join("shared/store.db"));
        let backups = home.path().join("shared/backups");
        let version = env!("CARGO_PKG_VERSION");
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs();
        let earlier: Vec<String> = [300, 200, 100].iter().map(|ago| format!("pre-migration-{version}-{}", now - ago)).collect();
        let other = format!("pre-migration-0.1.0-{}", now - 400);
        for name in earlier.iter().chain([&other]) {
            std::fs::create_dir_all(backups.join(name)).unwrap();
        }
        backup_stores_to(home.path(), &home.path().join("shared/store.db"), data.path(), false).unwrap();
        let left: Vec<String> = std::fs::read_dir(&backups).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
        assert_eq!(left.len(), 3, "{left:?}");
        assert!(left.contains(&earlier[0]) && left.contains(&other), "{left:?}");
        assert!(!left.contains(&earlier[1]) && !left.contains(&earlier[2]), "{left:?}");
    }

    #[test]
    fn a_backup_that_fails_leaves_no_partial_folder() {
        let home = tempfile::tempdir().unwrap();
        let data = tempfile::tempdir().unwrap();
        db(&home.path().join("shared/store.db"));
        std::fs::write(home.path().join("shared/identity-store.db"), "not a database, and long enough to be read as one").unwrap();
        assert!(backup_stores_to(home.path(), &home.path().join("shared/store.db"), data.path(), false).is_err());
        assert_eq!(std::fs::read_dir(home.path().join("shared/backups")).unwrap().count(), 0);
    }

    #[test]
    fn after_a_copy_forward_objects_db_is_not_backed_up_again() {
        let home = tempfile::tempdir().unwrap();
        let data = tempfile::tempdir().unwrap();
        db(&home.path().join("shared/store.db"));
        db(&data.path().join("db/objects.db"));
        backup_stores_to(home.path(), &home.path().join("shared/store.db"), data.path(), true).unwrap();
        assert_eq!(backed_up(home.path()), vec!["store.db"]);
    }
}
