// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! How much memory one agent's processes may use together.
//!
//! One agent's build can start dozens of processes at once; with nothing to
//! stop it, the machine runs out of memory and AgentMux's own processes fail
//! with it. Each agent's processes already share one tracker (a Job Object on
//! Windows), so the limit is set there: past it, a process's allocation fails
//! inside that process and the build fails inside its own job.
//!
//! The setting is `agent:jobmemorylimitgb`, a number of GB. `0` turns the
//! limit off. When it is not set the limit is a share of what the machine can
//! commit (RAM plus page file), so a normal build is not cut off but one agent
//! cannot take the whole machine.

/// Settings key. A number of GB; `0` turns the limit off.
pub const SETTING_AGENT_JOB_MEMORY_LIMIT_GB: &str = "agent:jobmemorylimitgb";

const GB: u64 = 1024 * 1024 * 1024;

/// The share of the machine's commit limit an agent may use when the setting is not set.
const DEFAULT_SHARE_PERCENT: u64 = 30;

/// The smallest default limit, so a small machine is not given one a normal build cannot live in.
const DEFAULT_FLOOR: u64 = 8 * GB;

/// The limit in bytes for one agent's processes, or `None` for no limit.
///
/// `setting` is the setting's value when it is a number. `commit_limit` is what the
/// machine can commit; without it (not known on this platform) there is no default to compute.
pub fn limit_bytes(setting: Option<f64>, commit_limit: Option<u64>) -> Option<u64> {
    match setting {
        Some(gb) if gb == 0.0 => None,
        Some(gb) if gb.is_finite() && gb > 0.0 => Some((gb * GB as f64) as u64),
        // Unset, negative, not a number: the default.
        _ => commit_limit.map(|c| (c / 100 * DEFAULT_SHARE_PERCENT).max(DEFAULT_FLOOR)),
    }
}

/// What the machine can commit (RAM plus page file), in bytes. `None` where it cannot be read here.
#[cfg(windows)]
pub fn commit_limit() -> Option<u64> {
    use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
    let mut mem: MEMORYSTATUSEX = unsafe { std::mem::zeroed() };
    mem.dwLength = std::mem::size_of::<MEMORYSTATUSEX>() as u32;
    (unsafe { GlobalMemoryStatusEx(&mut mem) } != 0).then_some(mem.ullTotalPageFile)
}

#[cfg(not(windows))]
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
    fn a_small_machine_is_given_the_floor() {
        assert_eq!(limit_bytes(None, Some(16 * GB)), Some(8 * GB));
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
    fn a_peak_near_the_limit_counts_as_reaching_it() {
        assert!(reached(10 * GB, 10 * GB));
        assert!(reached(10 * GB - 1, 10 * GB));
        assert!(!reached(9 * GB, 10 * GB));
        assert!(!reached(5 * GB, 10 * GB));
        assert!(!reached(10 * GB, 0));
    }
}
