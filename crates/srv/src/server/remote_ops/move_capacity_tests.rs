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
