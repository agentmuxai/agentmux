use std::path::PathBuf;

use super::*;

const GIB: u64 = 1024 * 1024 * 1024;

fn caps(disk: Option<u64>, memory: Option<u64>) -> Capacity {
    Capacity { free_disk_bytes: disk, free_memory_bytes: memory, agents_running: 3 }
}

#[test]
fn the_volume_that_holds_the_staging_folder_is_the_one_with_the_longest_mount_point() {
    let volumes = vec![(PathBuf::from("/"), 5), (PathBuf::from("/home"), 9), (PathBuf::from("/var"), 7)];
    assert_eq!(free_on(Path::new("/home/me/.agentmux/move-staging"), &volumes), Some(9));
    assert_eq!(free_on(Path::new("/tmp/x"), &volumes), Some(5));
    assert_eq!(free_on(Path::new("/tmp/x"), &[]), None, "no volume to read: unknown, not zero");
}

#[test]
fn the_verbatim_prefix_windows_gives_a_resolved_path_is_dropped() {
    assert_eq!(without_verbatim_prefix(PathBuf::from(r"\\?\C:\Users\me")), PathBuf::from(r"C:\Users\me"));
    assert_eq!(without_verbatim_prefix(PathBuf::from(r"\\?\UNC\host\share\x")), PathBuf::from(r"\\host\share\x"));
    assert_eq!(without_verbatim_prefix(PathBuf::from("/home/me")), PathBuf::from("/home/me"));
}

#[test]
fn a_staging_folder_that_does_not_exist_yet_is_measured_where_it_will_be_made() {
    let dir = tempfile::tempdir().unwrap();
    let real = without_verbatim_prefix(dir.path().canonicalize().unwrap());
    let later = dir.path().join("a").join("move-staging");
    assert_eq!(resolved(&later), real.join("a").join("move-staging"), "the nearest folder that exists is resolved, the rest put back");
    assert_eq!(resolved(dir.path()), real);
}

#[cfg(unix)]
#[test]
fn a_data_directory_that_is_a_link_to_another_volume_is_measured_on_that_volume() {
    let elsewhere = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    let link = home.path().join("data");
    std::os::unix::fs::symlink(elsewhere.path(), &link).unwrap();
    let real = elsewhere.path().canonicalize().unwrap();
    let staging = resolved(&link.join("move-staging"));
    assert_eq!(staging, real.join("move-staging"));
    // With the volumes as they would be listed: the link's own volume is small, the target's is the one that counts.
    let volumes = vec![(PathBuf::from("/"), 1), (real.clone(), 50)];
    assert_eq!(free_on(&staging, &volumes), Some(50));
    assert_eq!(free_on(&link.join("move-staging"), &volumes), Some(1), "the lexical path would have read the wrong disk");
}

#[test]
fn an_archive_needs_twice_its_size_and_two_gib_of_disk() {
    // 1 GiB archive: needs 2 + 2 = 4 GiB.
    assert!(shortfall(&caps(Some(4 * GIB), Some(8 * GIB)), GIB).is_none());
    let why = shortfall(&caps(Some(4 * GIB - 1), Some(8 * GIB)), GIB).expect("one byte short is refused");
    assert!(why.contains("free disk space"), "{why}");
    assert!(why.contains("4.0 GiB"), "the number needed is named: {why}");
}

#[test]
fn memory_below_two_gib_refuses_and_says_how_many_agents_run() {
    let why = shortfall(&caps(Some(100 * GIB), Some(GIB)), GIB / 2).expect("1 GiB of memory is below the floor");
    assert!(why.contains("memory"), "{why}");
    assert!(why.contains("3 agent(s)"), "{why}");
    assert!(shortfall(&caps(Some(100 * GIB), Some(2 * GIB)), GIB / 2).is_none());
}

#[test]
fn a_figure_that_cannot_be_read_is_not_a_refusal() {
    assert!(shortfall(&caps(None, None), 10 * GIB).is_none());
}

#[test]
fn the_preflight_facts_carry_the_three_figures() {
    let facts = caps(Some(7), None).facts();
    assert_eq!(facts["free_disk_bytes"], 7);
    assert!(facts["free_memory_bytes"].is_null());
    assert_eq!(facts["agents_running"], 3);
}
