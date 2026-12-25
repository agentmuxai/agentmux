// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! How much memory one agent's processes may use together.
//!
//! One agent's build can start dozens of processes at once; with nothing to
//! stop it, the machine runs out of memory and AgentMux's own processes fail
//! with it. Each agent's processes already share one tracker (a Job Object on
//! Windows, one cgroup on Linux), so the limit is set there: on Windows a
//! process's allocation past it fails inside that process, and on Linux the
//! kernel reclaims and then ends the process. Either way the build fails
//! inside its own tree, not the machine.
//!
//! The setting is `agent:jobmemorylimitgb`, a number of GB. `0` turns the
//! limit off. When it is not set the limit is a share of what the machine can
//! commit (RAM plus page file on Windows, RAM plus swap on Linux), at least 24 GB
//! and at most three quarters of it, so a normal build is not cut off but one agent
//! cannot take the whole machine.
//!
//! macOS has no enforcement.

/// Settings key. A number of GB; `0` turns the limit off.
pub const SETTING_AGENT_JOB_MEMORY_LIMIT_GB: &str = "agent:jobmemorylimitgb";

/// Environment variable that tells an agent's processes their limit, in MB, so a build can size itself
/// to it (the build slot sets cargo's job count from it). Empty where no limit is enforced.
pub const ENV_AGENT_MEMORY_LIMIT_MB: &str = "AGENTMUX_AGENT_MEMORY_LIMIT_MB";

const GB: u64 = 1024 * 1024 * 1024;

/// The share of the machine's commit limit an agent may use when the setting is not set.
const DEFAULT_SHARE_PERCENT: u64 = 30;

/// The smallest default limit, so a normal Rust build of our own repo fits. Measured on a 36.7 GB
/// commit limit: a warm test build of `agentmux-srv-core` passed under 18 GB and was ended under 11 GB;
/// a cold one (the srv-core incremental cache empty) ran out of memory under 18 GB too, with the
/// rustc and cargo tree at 16.6 GB of commit just before it failed, and the job's other processes
/// about 1.5 GB more. 24 GB is the floor.
const DEFAULT_FLOOR: u64 = 24 * GB;

/// The most the default may be of what the machine can commit, as a fraction (three quarters), so the
/// floor on a small machine is never a limit the machine itself would hit first (and take AgentMux's own
/// processes down). A fraction, not a percent, so the division is exact for a whole number of GB.
const DEFAULT_CEILING: (u64, u64) = (3, 4);

/// The limit in bytes for one agent's processes, or `None` for no limit.
///
/// `setting` is the setting's value when it is a number. `commit_limit` is what the
/// machine can commit; without it (not known on this platform) there is no default to compute.
pub fn limit_bytes(setting: Option<f64>, commit_limit: Option<u64>) -> Option<u64> {
    match setting {
        Some(gb) if gb == 0.0 => None,
        Some(gb) if gb.is_finite() && gb > 0.0 => Some((gb * GB as f64) as u64),
        // Unset, negative, not a number: the default.
        _ => commit_limit.map(|c| (c / 100 * DEFAULT_SHARE_PERCENT).max(DEFAULT_FLOOR).min(c / DEFAULT_CEILING.1 * DEFAULT_CEILING.0)),
    }
}

/// The value of [`ENV_AGENT_MEMORY_LIMIT_MB`] for a limit of `limit` bytes.
pub fn env_value(limit: Option<u64>) -> String {
    limit.map(|bytes| (bytes / (1024 * 1024)).to_string()).unwrap_or_default()
}

/// What the machine can commit, in bytes: RAM plus page file on Windows, RAM
/// plus swap on Linux. `None` where it cannot be read here.
#[cfg(windows)]
pub fn commit_limit() -> Option<u64> {
    use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
    let mut mem: MEMORYSTATUSEX = unsafe { std::mem::zeroed() };
    mem.dwLength = std::mem::size_of::<MEMORYSTATUSEX>() as u32;
    (unsafe { GlobalMemoryStatusEx(&mut mem) } != 0).then_some(mem.ullTotalPageFile)
}

#[cfg(target_os = "linux")]
pub fn commit_limit() -> Option<u64> {
    commit_from_meminfo(&std::fs::read_to_string("/proc/meminfo").ok()?)
}

/// RAM plus swap from `/proc/meminfo`, in bytes. `None` when it says no
/// `MemTotal`; a machine without swap is RAM alone.
pub fn commit_from_meminfo(text: &str) -> Option<u64> {
    let mut kib = 0;
    let mut seen_ram = false;
    for line in text.lines() {
        let Some((key, rest)) = line.split_once(':') else { continue };
        let value = rest.split_whitespace().next().and_then(|v| v.parse::<u64>().ok());
        match key {
            "MemTotal" => {
                kib += value?;
                seen_ram = true;
            }
            "SwapTotal" => kib += value.unwrap_or(0),
            _ => {}
        }
    }
    seen_ram.then(|| kib * 1024)
}

#[cfg(not(any(windows, target_os = "linux")))]
pub fn commit_limit() -> Option<u64> {
    None
}

/// Is a job's peak use close enough to its limit that something inside it was probably refused?
pub fn reached(peak: u64, limit: u64) -> bool {
    limit > 0 && peak >= limit / 100 * 95
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_number_in_the_setting_is_the_limit_in_gb() {
        assert_eq!(limit_bytes(Some(12.0), Some(100 * GB)), Some(12 * GB));
        assert_eq!(limit_bytes(Some(0.5), None), Some(GB / 2));
    }

    #[test]
    fn zero_turns_the_limit_off() {
        assert_eq!(limit_bytes(Some(0.0), Some(100 * GB)), None);
    }

    #[test]
    fn unset_is_a_share_of_what_the_machine_can_commit() {
        assert_eq!(limit_bytes(None, Some(150 * GB)), Some(45 * GB));
    }

    #[test]
    fn a_machine_whose_share_is_small_is_given_the_floor() {
        // 30% of 36.7 GB is 11 GB: the limit that ended a srv-core test build.
        assert_eq!(limit_bytes(None, Some(37 * GB)), Some(24 * GB));
        assert_eq!(limit_bytes(None, Some(64 * GB)), Some(24 * GB));
    }

    #[test]
    fn the_floor_never_passes_three_quarters_of_a_small_machine() {
        assert_eq!(limit_bytes(None, Some(16 * GB)), Some(12 * GB));
        assert_eq!(limit_bytes(None, Some(8 * GB)), Some(6 * GB));
    }

    #[test]
    fn a_big_machine_is_given_its_share() {
        assert_eq!(limit_bytes(None, Some(100 * GB)), Some(30 * GB));
    }

    #[test]
    fn a_value_that_is_not_a_usable_number_means_the_default() {
        assert_eq!(limit_bytes(Some(-3.0), Some(100 * GB)), Some(30 * GB));
        assert_eq!(limit_bytes(Some(f64::NAN), Some(100 * GB)), Some(30 * GB));
        assert_eq!(limit_bytes(Some(f64::INFINITY), Some(100 * GB)), Some(30 * GB));
    }

    #[test]
    fn no_limit_when_the_machine_size_is_not_known_and_nothing_is_set() {
        assert_eq!(limit_bytes(None, None), None);
    }

    #[test]
    fn an_agent_is_told_its_limit_in_mb_and_nothing_without_one() {
        assert_eq!(env_value(Some(24 * GB)), "24576");
        assert_eq!(env_value(None), "");
    }

    #[test]
    fn what_the_machine_can_commit_is_ram_plus_swap() {
        let meminfo = "MemTotal:       16384000 kB\nMemFree:         1024 kB\nSwapTotal:       4096000 kB\nSwapFree: 4096000 kB\n";
        assert_eq!(commit_from_meminfo(meminfo), Some((16384000 + 4096000) * 1024));
    }

    #[test]
    fn a_machine_without_swap_commits_its_ram() {
        let meminfo = "MemTotal: 8000000 kB\nSwapTotal: 0 kB\n";
        assert_eq!(commit_from_meminfo(meminfo), Some(8000000 * 1024));
    }

    #[test]
    fn meminfo_without_ram_has_no_commit_to_share() {
        assert_eq!(commit_from_meminfo("SwapTotal: 4096000 kB\n"), None);
        assert_eq!(commit_from_meminfo("not meminfo at all"), None);
        assert_eq!(commit_from_meminfo(""), None);
    }

    #[test]
    fn a_peak_near_the_limit_counts_as_reaching_it() {
        assert!(reached(10 * GB, 10 * GB));
        assert!(reached(10 * GB - 1, 10 * GB));
        assert!(!reached(9 * GB, 10 * GB));
        assert!(!reached(5 * GB, 10 * GB));
        assert!(!reached(10 * GB, 0));
    }
}
