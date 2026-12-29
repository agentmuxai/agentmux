// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The backup taken before a batch of migrations, and its pruning. Moved out
//! of `runner.rs` to keep it under the 1500-line limit.

use std::path::Path;

/// The name a copy has until it is whole: a folder that ends like this is never counted as a backup.
const PARTIAL: &str = ".partial";

/// Another AgentMux of this computer shares the backups folder, so what was made this lately is not pruned as "between".
const RECENT_SECS: u64 = 60 * 60;

/// The file in a backup that says which data folder it was made from. The desktop app and Headless share the backups
/// folder and each has its own `objects.db`, so only backups of one data folder stand between each other.
const SOURCE: &str = "source-data-dir";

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
    let backups = state.join("backups");
    // Copied under a name of its own, then renamed: a start killed mid-copy must not leave what reads as a backup.
    let partial = backups.join(format!("pre-migration-{version}-{ts}.{}{PARTIAL}", std::process::id()));
    std::fs::create_dir_all(&partial)?;
    let copied = copy_stores(shared_store_path, &identity_store, data_dir, &partial, skip_objects)
        .and_then(|()| {
            mark_source(&partial, data_dir);
            name_backup(&partial, &backups, version, ts)
        });
    match copied {
        // Pruned only after a good copy: after a failed one (a full disk) the older backups may be all there are.
        Ok(()) => prune_old_backups(&state),
        // A partial folder is no backup, and on a full disk each retry would leave one more.
        Err(_) => {
            let _ = std::fs::remove_dir_all(&partial);
        }
    }
    copied
}

/// Writes [`SOURCE`], before the copy gets its name, so no backup is named without it. A backup without one is still
/// good; pruning keeps it until it is old.
fn mark_source(backup_dir: &Path, data_dir: &Path) {
    let Ok(resolved) = std::fs::canonicalize(data_dir) else { return };
    let file = backup_dir.join(SOURCE);
    if std::fs::write(&file, resolved.as_os_str().as_encoded_bytes()).is_err() {
        let _ = std::fs::remove_file(&file);
    }
}

/// Give a whole copy its name, or the next second's when another AgentMux has taken this one. A scanner may hold a new
/// file for a moment, so a refused rename is tried again.
fn name_backup(partial: &Path, backups: &Path, version: &str, ts: u64) -> std::io::Result<()> {
    let (mut at, mut tries) = (ts, 0);
    loop {
        let to = backups.join(format!("pre-migration-{version}-{at}"));
        if to.exists() {
            at += 1;
            continue;
        }
        match std::fs::rename(partial, &to) {
            Err(_) if tries < 20 => {
                tries += 1;
                std::thread::sleep(std::time::Duration::from_millis(100));
            }
            renamed => return renamed,
        }
    }
}

fn copy_stores(shared_store_path: &Path, identity_store: &Path, data_dir: &Path, backup_dir: &Path, skip_objects: bool) -> std::io::Result<()> {
    // VACUUM INTO, not a file copy: other processes hold the shared stores open
    // and a file copy misses their -wal. Global migrations write identity-store.db.
    let objects_db = data_dir.join("db").join("objects.db");
    for (src, name) in [(shared_store_path, "store.db"), (objects_db.as_path(), "objects.db"), (identity_store, "identity-store.db")] {
        if !src.exists() || (skip_objects && name == "objects.db") {
            continue;
        }
        match crate::backend::storage::db_copy::try_copy_database(src, &backup_dir.join(name)) {
            // srv starts without this one when it can't open it, and no later try could copy it.
            Err(e) if e.damaged && name == "identity-store.db" => {
                copy_bytes(src, &backup_dir.join(DAMAGED_IDENTITY_STORE))?;
                if let Some(backups) = backup_dir.parent() {
                    keep_last_whole_identity_copy(backups)?;
                }
                tracing::warn!(error = %e.why, "backup: identity-store.db is damaged; it was copied as it is and the update goes on");
            }
            copied => copied.map_err(|e| std::io::Error::other(e.why))?,
        }
    }
    Ok(())
}

/// Copies the newest whole `identity-store.db` in the backups out to `backups/identity-store-whole-<ts>.db`. This backup
/// counts as good although its own copy is damaged, so pruning goes on, and could remove the last whole one by its age.
/// Pruning removes folders only, so the file stays, also once another database has taken the damaged one's place.
fn keep_last_whole_identity_copy(backups: &Path) -> std::io::Result<()> {
    let newest = std::fs::read_dir(backups)?
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().into_string().ok()?;
            let ts: u64 = name.strip_prefix("pre-migration-")?.rsplit_once('-')?.1.parse().ok()?;
            let copy = entry.path().join("identity-store.db");
            copy.is_file().then_some((ts, copy))
        })
        .max();
    let Some((ts, copy)) = newest else { return Ok(()) };
    let kept = backups.join(format!("identity-store-whole-{ts}.db"));
    if kept.exists() {
        return Ok(());
    }
    let copying = kept.with_extension("db.copying");
    std::fs::copy(&copy, &copying)?;
    std::fs::rename(&copying, &kept)
}

/// The name in a backup of an `identity-store.db` that SQLite can't copy: its bytes, with its `-wal` and `-shm` beside it.
const DAMAGED_IDENTITY_STORE: &str = "identity-store-damaged.db";

/// The files of the database `src` as they are, as `dst`.
fn copy_bytes(src: &Path, dst: &Path) -> std::io::Result<()> {
    for ext in ["", "-wal", "-shm"] {
        let with = |path: &Path| {
            let mut name = path.as_os_str().to_os_string();
            name.push(ext);
            std::path::PathBuf::from(name)
        };
        if with(src).exists() {
            std::fs::copy(with(src), with(dst))?;
        }
    }
    Ok(())
}

/// Removes backups older than 30 days, and of each version and data folder all but the first (from before anything of
/// that version ran there) and the newest: a start that fails and is retried would otherwise add a full copy of the stores
/// each time. One of those made within the last hour stays, one that does not say its data folder stays, and so does an
/// unfinished copy that young: its start may still be running.
fn prune_old_backups(state: &Path) {
    let backups_dir = state.join("backups");
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    let cutoff = now.saturating_sub(30 * 24 * 60 * 60); // 30 days
    let recent = now.saturating_sub(RECENT_SECS);

    let Ok(entries) = std::fs::read_dir(&backups_dir) else { return };
    let mut alike: std::collections::HashMap<(String, Vec<u8>), Vec<(u64, std::path::PathBuf)>> = Default::default();
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().to_string();
        // "pre-migration-<version>-<ts>.<pid>.partial": never a backup, and removed once it was left behind.
        if let Some(unfinished) = name.strip_suffix(PARTIAL) {
            let began = unfinished.rsplit_once('.').and_then(|(copy, _pid)| copy.rsplit_once('-')?.1.parse::<u64>().ok());
            if began.is_some_and(|ts| ts < recent) {
                let _ = std::fs::remove_dir_all(&path);
            }
            continue;
        }
        // "pre-migration-<version>-<ts>"
        let Some((of, ts)) = name.rsplit_once('-').and_then(|(of, ts)| Some((of, ts.parse::<u64>().ok()?))) else { continue };
        if ts < cutoff {
            let _ = std::fs::remove_dir_all(&path);
        } else if let Some(version) = of.strip_prefix("pre-migration-") {
            let Some(from) = std::fs::read(path.join(SOURCE)).ok().filter(|from| !from.is_empty()) else { continue };
            alike.entry((version.to_string(), from)).or_default().push((ts, path));
        }
    }
    for mut backups in alike.into_values() {
        backups.sort();
        backups.pop();
        for (ts, between) in backups.into_iter().skip(1) {
            if ts < recent {
                let _ = std::fs::remove_dir_all(between);
            }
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

    fn damage(path: &Path) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, "not a database, and long enough to be read as one").unwrap();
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
        assert_eq!(backed_up(home.path()), vec!["identity-store.db", "objects.db", SOURCE, "store.db"]);
    }

    #[test]
    fn retries_keep_only_the_first_and_the_newest_backup_of_a_version() {
        let home = tempfile::tempdir().unwrap();
        let data = tempfile::tempdir().unwrap();
        db(&home.path().join("shared/store.db"));
        let backups = home.path().join("shared/backups");
        let version = env!("CARGO_PKG_VERSION");
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs();
        let earlier: Vec<String> = [30_000, 20_000, 10_000].iter().map(|ago| format!("pre-migration-{version}-{}", now - ago)).collect();
        let other = format!("pre-migration-0.1.0-{}", now - 400);
        for name in earlier.iter().chain([&other]) {
            std::fs::create_dir_all(backups.join(name)).unwrap();
            mark_source(&backups.join(name), data.path());
        }
        backup_stores_to(home.path(), &home.path().join("shared/store.db"), data.path(), false).unwrap();
        let left: Vec<String> = std::fs::read_dir(&backups).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
        assert_eq!(left.len(), 3, "{left:?}");
        assert!(left.contains(&earlier[0]) && left.contains(&other), "{left:?}");
        assert!(!left.contains(&earlier[1]) && !left.contains(&earlier[2]), "{left:?}");
    }

    /// A home with one store, and in its backups folder one folder for each name.
    fn home_with(folders: &[String]) -> (tempfile::TempDir, tempfile::TempDir) {
        let home = tempfile::tempdir().unwrap();
        db(&home.path().join("shared/store.db"));
        for name in folders {
            std::fs::create_dir_all(home.path().join("shared/backups").join(name)).unwrap();
        }
        (home, tempfile::tempdir().unwrap())
    }

    fn secs_ago(ago: u64) -> u64 {
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs() - ago
    }

    fn there(home: &Path, name: &str) -> bool {
        home.join("shared/backups").join(name).is_dir()
    }

    #[test]
    fn a_backup_made_a_moment_ago_is_left_alone() {
        let version = env!("CARGO_PKG_VERSION");
        let earlier: Vec<String> = [300, 200, 100].iter().map(|ago| format!("pre-migration-{version}-{}", secs_ago(*ago))).collect();
        let (home, data) = home_with(&earlier);
        made_from(home.path(), &earlier, data.path());
        backup_stores_to(home.path(), &home.path().join("shared/store.db"), data.path(), false).unwrap();
        assert!(earlier.iter().all(|name| there(home.path(), name)), "{earlier:?}");
    }

    /// Says that each of the backups `names` was made from `data`.
    fn made_from(home: &Path, names: &[String], data: &Path) {
        for name in names {
            mark_source(&home.join("shared/backups").join(name), data);
        }
    }

    /// Names of backups of this version made so many seconds ago.
    fn made_ago(ago: &[u64]) -> Vec<String> {
        ago.iter().map(|ago| format!("pre-migration-{}-{}", env!("CARGO_PKG_VERSION"), secs_ago(*ago))).collect()
    }

    /// The desktop app and Headless share the backups folder, and each has its own `objects.db`.
    #[test]
    fn another_data_folders_only_backup_is_not_taken_as_between() {
        let earlier = made_ago(&[30_000, 20_000, 10_000]);
        let (home, data) = home_with(&earlier);
        let other = tempfile::tempdir().unwrap();
        made_from(home.path(), &earlier, data.path());
        made_from(home.path(), &earlier[1..2], other.path());
        backup_stores_to(home.path(), &home.path().join("shared/store.db"), data.path(), false).unwrap();
        assert!(there(home.path(), &earlier[1]), "the only backup of the other data folder");
        assert!(there(home.path(), &earlier[0]), "the first of this one");
        assert!(!there(home.path(), &earlier[2]), "between, of this one");
    }

    #[test]
    fn a_backup_that_does_not_say_its_data_folder_is_kept() {
        let earlier = made_ago(&[30_000, 20_000, 10_000]);
        let (home, data) = home_with(&earlier);
        std::fs::write(home.path().join("shared/backups").join(&earlier[1]).join(SOURCE), "").unwrap();
        backup_stores_to(home.path(), &home.path().join("shared/store.db"), data.path(), false).unwrap();
        assert!(earlier.iter().all(|name| there(home.path(), name)), "{earlier:?}");
    }

    #[test]
    fn an_unfinished_copy_is_never_counted_as_a_backup() {
        let version = env!("CARGO_PKG_VERSION");
        let named = |ago: u64, end: &str| format!("pre-migration-{version}-{}{end}", secs_ago(ago));
        let folders = [named(30_000, ".99.partial"), named(20_000, ""), named(10_000, ""), named(10, ".98.partial")];
        let (home, data) = home_with(&folders);
        made_from(home.path(), &folders, data.path());
        backup_stores_to(home.path(), &home.path().join("shared/store.db"), data.path(), false).unwrap();
        let [left_behind, first, between, running] = &folders;
        assert!(!there(home.path(), left_behind), "an old unfinished copy goes");
        assert!(there(home.path(), first), "the first whole backup is the one kept");
        assert!(!there(home.path(), between));
        assert!(there(home.path(), running), "a copy that may still be running stays");
    }

    #[test]
    fn a_backup_that_fails_prunes_nothing() {
        let old = vec![format!("pre-migration-0.1.0-{}", secs_ago(40 * 24 * 60 * 60))];
        let (home, data) = home_with(&old);
        damage(&data.path().join("db/objects.db"));
        assert!(backup_stores_to(home.path(), &home.path().join("shared/store.db"), data.path(), false).is_err());
        assert!(there(home.path(), &old[0]), "it may be the only backup there is");
    }

    #[test]
    fn a_backup_that_fails_leaves_no_partial_folder() {
        let home = tempfile::tempdir().unwrap();
        let data = tempfile::tempdir().unwrap();
        // The second store: the first is copied before this one fails.
        db(&home.path().join("shared/store.db"));
        damage(&data.path().join("db/objects.db"));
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
        assert_eq!(backed_up(home.path()), vec![SOURCE, "store.db"]);
    }
    /// srv starts without an accounts database it can't open, so one that can't be copied either stops no update. Its bytes are
    /// kept, those of its log too.
    #[test]
    fn a_damaged_identity_store_is_backed_up_as_it_is() {
        let (home, data) = home_with(&[]);
        let identity = home.path().join("shared/identity-store.db");
        damage(&identity);
        std::fs::write(home.path().join("shared/identity-store.db-wal"), "its log").unwrap();
        std::fs::write(home.path().join("shared/identity-store.db-shm"), vec![0u8; 32768]).unwrap();
        backup_stores_to(home.path(), &home.path().join("shared/store.db"), data.path(), false).unwrap();
        let damaged = ["", "-wal", "-shm"].map(|ext| format!("{DAMAGED_IDENTITY_STORE}{ext}"));
        let names = backed_up(home.path());
        assert!(damaged.iter().chain([&"store.db".to_string()]).all(|name| names.contains(name)), "{names:?}");
        assert!(!names.contains(&"identity-store.db".to_string()), "it is not taken for a whole copy");
        let backup = std::fs::read_dir(home.path().join("shared/backups")).unwrap().next().unwrap().unwrap().path();
        assert_eq!(std::fs::read(backup.join(&damaged[0])).unwrap(), std::fs::read(&identity).unwrap());
        assert_eq!(std::fs::read_to_string(backup.join(&damaged[1])).unwrap(), "its log");
    }

    /// The damaged store lets the backup, and so the pruning, go through. The last whole copy may be older than the age
    /// limit, since updates stopped for as long as the store was damaged.
    #[test]
    fn the_last_whole_copy_of_a_damaged_identity_store_outlives_pruning() {
        let old = made_ago(&[50 * 24 * 60 * 60, 40 * 24 * 60 * 60]);
        let (home, data) = home_with(&old);
        let backups = home.path().join("shared/backups");
        std::fs::write(backups.join(&old[0]).join("identity-store.db"), "an earlier copy").unwrap();
        std::fs::write(backups.join(&old[1]).join("identity-store.db"), "the last whole copy").unwrap();
        damage(&home.path().join("shared/identity-store.db"));
        // Twice: a later update on the same damaged store finds no whole copy in a folder, and keeps what was saved.
        for _ in 0..2 {
            backup_stores_to(home.path(), &home.path().join("shared/store.db"), data.path(), false).unwrap();
        }
        assert!(old.iter().all(|name| !there(home.path(), name)), "old backups are still pruned");
        let ts = old[1].rsplit_once('-').unwrap().1;
        let kept = std::fs::read_to_string(backups.join(format!("identity-store-whole-{ts}.db"))).unwrap();
        assert_eq!(kept, "the last whole copy");
    }

    /// Only damage is passed over: a copy that fails for another reason may work at the next try.
    #[test]
    fn an_identity_store_that_cannot_be_copied_for_another_reason_still_stops_the_backup() {
        let (home, data) = home_with(&[]);
        // A folder: it can't be opened, which says nothing of damage.
        std::fs::create_dir(home.path().join("shared/identity-store.db")).unwrap();
        assert!(backup_stores_to(home.path(), &home.path().join("shared/store.db"), data.path(), false).is_err());
    }
}
