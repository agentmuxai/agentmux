// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! How a WSL pane ends (remote terminals spec §5.5).
//!
//! A pane whose distribution was shut down, or never got going, is not a shell the user ended:
//! it stays, with a line under `wsl.exe`'s own words, instead of closing as an `exit` does, and
//! Enter starts it again. A failing exit code alone does not say which it was: `exit` after a
//! failed command returns one too.

use std::time::Duration;

/// A pane that failed sooner than this never got going.
const AT_ONCE: Duration = Duration::from_secs(10);

/// Pane's `wsl.exe` for `distro` ran for `lived` and ended with `raw_exit_code`: the line the pane
/// shows when it stays. `stopped_by_srv`: srv ended it itself.
pub(super) async fn ended(
    distro: &str,
    raw_exit_code: Option<u32>,
    stopped_by_srv: bool,
    lived: Duration,
) -> Option<String> {
    if stopped_by_srv || !raw_exit_code.is_some_and(|code| code != 0) {
        return None;
    }
    let running = crate::backend::remote::wsl::list_running().await;
    kept_note(distro, lived, &running)
}

/// [`ended`] for a `wsl.exe` that failed by itself, given the distributions running now.
fn kept_note(distro: &str, lived: Duration, running: &[String]) -> Option<String> {
    if !running.iter().any(|name| name.eq_ignore_ascii_case(distro)) {
        return Some(format!(
            "WSL shut down {distro}, or it could not start. Press Enter to start it again."
        ));
    }
    (lived < AT_ONCE)
        .then(|| format!("{distro} ended as soon as it started. Press Enter to try again."))
}

#[cfg(test)]
mod tests {
    use super::*;

    const LONG: Duration = Duration::from_secs(3600);

    #[test]
    fn a_pane_whose_distro_no_longer_runs_stays() {
        let note = kept_note("Ubuntu", LONG, &[]).expect("the pane stays");
        assert!(note.starts_with("WSL shut down Ubuntu"), "{note}");
        let others = ["Debian".to_string()];
        assert!(kept_note("Ubuntu", LONG, &others).is_some());
    }

    #[test]
    fn a_pane_that_never_got_going_stays() {
        let running = ["ubuntu".to_string()];
        assert!(kept_note("Ubuntu", Duration::from_secs(1), &running).is_some());
    }

    #[test]
    fn exit_after_a_failed_command_still_closes_the_pane() {
        let running = ["ubuntu".to_string()];
        assert_eq!(kept_note("Ubuntu", LONG, &running), None);
    }

    #[tokio::test]
    async fn a_clean_exit_or_srvs_own_stop_asks_nothing() {
        assert_eq!(ended("Ubuntu", Some(0), false, LONG).await, None);
        assert_eq!(ended("Ubuntu", Some(1), true, LONG).await, None);
    }
}
