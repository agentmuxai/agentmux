// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The background update: check for a newer release on a timer, and download,
//! verify and stage it, with no click
//! (`docs/specs/SPEC_BACKGROUND_UPDATES_ONE_CLICK_RESTART_2026_11_03.md` §4.1, §4.2).
//!
//! It only calls what a click calls: [`check::check_now`] and
//! [`download::start`], so what is checked, downloaded, signed and staged is
//! the same either way. Nothing is installed here for desktop installs: a
//! staged release waits for the user's restart. Headless installs may apply a
//! staged release after the configured delay.
//!
//! The first check is a minute after start (never during startup), then every
//! six hours give or take a fifth, so a fleet doesn't ask GitHub together. A
//! failed check backs off: 15 minutes, doubling, at most a day, and the next
//! good one is back to six hours. `update:auto` off asks GitHub nothing;
//! `update:autodownload` off checks but leaves the download to the click. A
//! `task dev` build (it runs from source), a test harness
//! (`AGENTMUX_DISABLE_CLOUD_SUBSCRIBER`) and `AGENTMUX_NO_AUTO_UPDATE` never
//! check by themselves. A headless srv checks like the desktop.

use std::sync::Arc;
use std::time::Duration;

use crate::backend::update::check::{self, AppUpdateStatus};
use crate::backend::update::download;
use crate::backend::wconfig::ConfigState;

/// The first check, after start.
const FIRST_CHECK_AFTER: Duration = Duration::from_secs(60);
/// Up to this much more, so installs started together don't check together.
const FIRST_CHECK_JITTER: Duration = Duration::from_secs(30);
/// Between two good checks.
const CHECK_EVERY: Duration = Duration::from_secs(6 * 60 * 60);
/// The first wait after a failed check; it doubles up to [`BACKOFF_MAX`].
const BACKOFF_START: Duration = Duration::from_secs(15 * 60);
const BACKOFF_MAX: Duration = Duration::from_secs(24 * 60 * 60);
/// How often local update state is looked at while an unattended apply is enabled.
/// This does not call GitHub; release checks stay on [`CHECK_EVERY`].
const OFF_RECHECK: Duration = Duration::from_secs(5 * 60);
/// A release whose download failed is tried again at the next checks, this
/// many times, then left to the user's click.
const MAX_DOWNLOAD_TRIES: u32 = 3;

/// The two switches, read from settings each round (absent = on).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Switches {
    pub check: bool,
    pub download: bool,
    pub apply: bool,
}

pub(crate) fn switches(config: &ConfigState) -> Switches {
    let s = config.get_settings();
    let headless = check::current_status().install == "headless-user";
    Switches {
        check: s.update_auto.unwrap_or(true),
        download: s.update_auto_download.unwrap_or(true),
        // `update:auto` is the master switch: disabling background update
        // checks also disables an unattended apply of a manually staged file.
        apply: s.update_auto.unwrap_or(true) && s.update_auto_apply.unwrap_or(headless),
    }
}

/// Start the timer. Call once, after [`check::init`].
pub fn spawn(config: Arc<ConfigState>) {
    if std::env::var_os("AGENTMUX_NO_AUTO_UPDATE").is_some_and(|v| !v.is_empty()) {
        tracing::info!("update: background check off (AGENTMUX_NO_AUTO_UPDATE)");
        return;
    }
    // A test harness never checks. A headless srv does, like the desktop: its page shows the notice
    // (`docs/specs/SPEC_HEADLESS_UPGRADES_ITSELF_2026_12_03.md` §4.1).
    if std::env::var_os("AGENTMUX_DISABLE_CLOUD_SUBSCRIBER").is_some() {
        return;
    }
    let channel = crate::backend::reactive::registry::local_channel_id();
    if check::is_dev_build(&channel) {
        return;
    }
    tokio::spawn(async move { run(config).await });
}

async fn run(config: Arc<ConfigState>) {
    tokio::time::sleep(FIRST_CHECK_AFTER + FIRST_CHECK_JITTER.mul_f64(fraction())).await;
    let mut failures = 0u32;
    let mut tries = DownloadTries::default();
    let mut check_at = tokio::time::Instant::now();
    loop {
        let on = switches(&config);
        let now = tokio::time::Instant::now();
        if on.check && now >= check_at {
            let wait = match check::check_now().await {
                Ok(status) => {
                    failures = 0;
                    if on.download {
                        maybe_download(&status, &mut tries);
                    }
                    if on.apply {
                        maybe_apply(&status);
                    }
                    wait_after_good_check(after_good_check(fraction()), check::limited_for())
                }
                Err(e) => {
                    failures = failures.saturating_add(1);
                    tracing::info!(error = %e, failures, "update: background check failed");
                    after_failure(failures)
                }
            };
            check_at = tokio::time::Instant::now() + wait;
        }

        // A staged download can finish between GitHub checks. Read only the local
        // status on this short timer, so Headless apply remains timely without
        // turning the release check into a five-minute poll.
        if on.apply {
            maybe_apply(&check::current_status());
        }
        let local_at = tokio::time::Instant::now() + OFF_RECHECK;
        let sleep_until = if on.check { check_at.min(local_at) } else { local_at };
        tokio::time::sleep_until(sleep_until).await;
    }
}

/// Headless releases are given time to be noticed before an unattended restart.
/// The restart path waits for active agent turns (an ACP harness turn that is
/// still running after its grace period is cancelled, `update::restart_acp`) and
/// checks shared-folder conflicts before handing over.
const AUTO_APPLY_AFTER: Duration = Duration::from_secs(30 * 60);

/// The release whose skipped apply was last logged, so the five-minute timer says it once.
static SKIP_LOGGED: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);

fn maybe_apply(status: &AppUpdateStatus) {
    let Some(download) = status.download.as_ref() else { return };
    let now = agentmux_common::time::now_secs_u64();
    // An upgrade to this release that did not finish (the helper rolled back, or failed) is remembered by the
    // handover record, which is read again at every start: this release is not applied by itself again. Nor is one the
    // person went back from (`agentmux update --rollback`). A newer
    // staged release is another version and is applied as usual; a person's click still works.
    let failed_before = super::handover::held_from_the_timer(&download.version);
    if !auto_apply_due(status, download, now, failed_before) {
        if failed_before && auto_apply_due(status, download, now, false) {
            let mut logged = SKIP_LOGGED.lock().unwrap_or_else(|e| e.into_inner());
            if logged.as_deref() != Some(download.version.as_str()) {
                tracing::info!(version = %download.version, "update: Headless auto-apply skipped; an upgrade to this release did not finish earlier or the person went back from it, a newer release or a click is needed");
                *logged = Some(download.version.clone());
            }
        }
        return;
    }
    // Left staged as it is: a later pass applies it once the keyring is unlocked.
    if crate::identity::linux_keyring::is_locked() {
        tracing::debug!(version = %download.version, "update: Headless auto-apply waits: the keyring is locked");
        return;
    }
    if let Err(error) = super::restart::start(false, Vec::new()) {
        check::clear_ready_at(&download.version);
        tracing::info!(%error, version = %download.version, "update: Headless auto-apply not started");
    } else {
        tracing::info!(version = %download.version, "update: applying staged Headless update");
    }
}

fn auto_apply_due(status: &AppUpdateStatus, download: &crate::backend::update::check::DownloadStatus, now: u64, failed_before: bool) -> bool {
    !failed_before
        && status.install == "headless-user"
        && status.state == "available"
        && download.state == "ready"
        && status.latest.as_deref() == Some(download.version.as_str())
        && download.ready_at.is_some_and(|ready_at| now.saturating_sub(ready_at) >= AUTO_APPLY_AFTER.as_secs())
}

/// Start the download of the release on offer when it is wanted and not tried
/// out.
fn maybe_download(status: &AppUpdateStatus, tries: &mut DownloadTries) {
    if !wants_download(status, tries) {
        return;
    }
    match download::start() {
        Ok(_) => tracing::info!(latest = ?status.latest, "update: downloading in the background"),
        Err(e) => tracing::info!(error = %e, "update: background download not started"),
    }
}

/// How often a release's download was started here, so a download that keeps
/// failing is left alone.
#[derive(Debug, Default)]
pub(crate) struct DownloadTries {
    version: Option<String>,
    started: u32,
}

/// Whether the background should start the download for `status` now, and
/// count the start in `tries`: a newer release is on offer, this install can
/// download it, nothing of it is under way or staged, and a failed download
/// has not failed [`MAX_DOWNLOAD_TRIES`] times.
pub(crate) fn wants_download(status: &AppUpdateStatus, tries: &mut DownloadTries) -> bool {
    let Some(version) = status.latest.as_deref() else { return false };
    if status.state != "available" || !status.can_download {
        return false;
    }
    // A release at or below this build is not an upgrade, whatever a status says: this background
    // path downloads by itself, so it holds the rule too (task #49105).
    if !crate::backend::update::check::is_newer(version, &status.current) {
        tracing::info!(
            offered = %version,
            running = %status.current,
            "update: not downloading {version}; it isn't newer than {}",
            status.current
        );
        return false;
    }
    if let Some(d) = &status.download {
        // Under way, staged, or asked to restart: not ours to start again.
        if d.version == version && d.state != "failed" {
            return false;
        }
    }
    if tries.version.as_deref() != Some(version) {
        *tries = DownloadTries { version: Some(version.to_string()), started: 0 };
    }
    if tries.started >= MAX_DOWNLOAD_TRIES {
        return false;
    }
    tries.started += 1;
    true
}

/// The wait after a good check: [`CHECK_EVERY`], 80%..120% of it for `r` in 0..1.
pub(crate) fn after_good_check(r: f64) -> Duration {
    CHECK_EVERY.mul_f64(0.8 + 0.4 * r.clamp(0.0, 1.0))
}

/// A moment after GitHub's limit lifts, so the check that follows is not itself refused.
const AFTER_LIMIT: Duration = Duration::from_secs(30);

/// The wait after a good check, shortened to end just after GitHub's limit does: a release known only by its tag
/// (no file list while the limit holds) is then checked again as soon as the download can be offered, not hours later.
pub(crate) fn wait_after_good_check(base: Duration, limited_for: Option<Duration>) -> Duration {
    limited_for.map_or(base, |left| base.min(left + AFTER_LIMIT))
}

/// The wait after the `failures`th failed check in a row: 15 minutes, doubling,
/// at most a day.
pub(crate) fn after_failure(failures: u32) -> Duration {
    let doublings = failures.saturating_sub(1).min(16);
    BACKOFF_START.saturating_mul(1u32 << doublings).min(BACKOFF_MAX)
}

/// A number in 0..1 from the clock and the process id: installs started together
/// still spread out, and nothing here needs better.
fn fraction() -> f64 {
    let ms = agentmux_common::time::now_ms_u64();
    let mixed = ms.wrapping_mul(2_654_435_761).wrapping_add(u64::from(std::process::id()));
    (mixed % 1_000_000) as f64 / 1_000_000.0
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::update::check::DownloadStatus;

    fn offered(latest: &str) -> AppUpdateStatus {
        AppUpdateStatus {
            state: "available".into(),
            current: "0.60.1".into(),
            latest: Some(latest.into()),
            url: None,
            notes: None,
            published_at: None,
            checked_ms: 1,
            install: "windows-portable".into(),
            asset: None,
            can_download: true,
            download_blocked: None,
            download: None,
            install_first: None,
            behind: Vec::new(),
            upgrade_notice: None,
            rev: 0,
        }
    }

    fn download_in(version: &str, state: &str) -> DownloadStatus {
        DownloadStatus {
            version: version.into(),
            state: state.into(),
            received: 0,
            total: 0,
            error: None,
            folder: None,
            installer: None,
            waiting_for: 0,
            waiting_on: Vec::new(),
            stopping: Vec::new(),
            not_confirmed_at: None,
            not_confirmed: None,
            ready_at: None,
        }

    }

    #[test]
    fn a_limit_shortens_the_wait_to_just_after_it_lifts_and_never_lengthens_it() {
        let base = CHECK_EVERY;
        assert_eq!(wait_after_good_check(base, None), base);
        assert_eq!(wait_after_good_check(base, Some(Duration::from_secs(300))), Duration::from_secs(330));
        // A limit longer than the usual wait changes nothing.
        assert_eq!(wait_after_good_check(base, Some(base * 2)), base);
    }

    #[test]
    fn a_good_check_waits_about_six_hours() {
        assert_eq!(after_good_check(0.5), CHECK_EVERY);
        assert_eq!(after_good_check(0.0), CHECK_EVERY.mul_f64(0.8));
        assert_eq!(after_good_check(1.0), CHECK_EVERY.mul_f64(1.2));
        // Out of range is held to the range.
        assert_eq!(after_good_check(7.0), CHECK_EVERY.mul_f64(1.2));
    }

    #[test]
    fn a_failed_check_backs_off_to_a_day() {
        assert_eq!(after_failure(1), Duration::from_secs(15 * 60));
        assert_eq!(after_failure(2), Duration::from_secs(30 * 60));
        assert_eq!(after_failure(3), Duration::from_secs(60 * 60));
        assert_eq!(after_failure(8), BACKOFF_MAX);
        assert_eq!(after_failure(u32::MAX), BACKOFF_MAX);
    }

    #[test]
    fn a_newer_release_is_downloaded_once_it_can_be() {
        let mut tries = DownloadTries::default();
        assert!(wants_download(&offered("0.60.2"), &mut tries));
    }

    #[test]
    fn nothing_is_downloaded_that_the_install_cannot_download() {
        let mut tries = DownloadTries::default();
        let mut store = offered("0.60.2");
        store.can_download = false;
        assert!(!wants_download(&store, &mut tries), "a Store install updates through the Store");
        let mut current = offered("0.60.1");
        current.state = "up-to-date".into();
        assert!(!wants_download(&current, &mut tries));
        let mut unchecked = offered("0.60.2");
        unchecked.latest = None;
        assert!(!wants_download(&unchecked, &mut tries));
    }

    #[test]
    fn an_older_or_equal_release_is_never_downloaded_by_itself() {
        for latest in ["0.60.0", "0.60.1"] {
            let mut tries = DownloadTries::default();
            let s = offered(latest);
            assert!(!wants_download(&s, &mut tries), "{latest} vs {}", s.current);
        }
    }

    #[test]
    fn auto_apply_waits_for_a_headless_release_to_be_ready_long_enough() {
        let mut d = download_in("0.60.2", "ready");
        d.ready_at = Some(1_000);
        let mut s = offered("0.60.2");
        s.install = "headless-user".into();
        s.download = Some(d.clone());
        assert!(!auto_apply_due(&s, &d, 1_000 + AUTO_APPLY_AFTER.as_secs() - 1, false));
        assert!(auto_apply_due(&s, &d, 1_000 + AUTO_APPLY_AFTER.as_secs(), false));
        d.state = "waiting".into();
        assert!(!auto_apply_due(&s, &d, 1_000 + AUTO_APPLY_AFTER.as_secs(), false));
    }

    #[test]
    fn a_release_whose_upgrade_did_not_finish_is_not_applied_again_by_itself() {
        let mut d = download_in("0.60.2", "ready");
        d.ready_at = Some(1_000);
        let mut s = offered("0.60.2");
        s.install = "headless-user".into();
        s.download = Some(d.clone());
        let due = 1_000 + AUTO_APPLY_AFTER.as_secs();
        assert!(auto_apply_due(&s, &d, due, false), "due without a failed upgrade");
        // The helper rolled back: the same release, long past its delay, stays unapplied however late it is.
        assert!(!auto_apply_due(&s, &d, due, true));
        assert!(!auto_apply_due(&s, &d, due + 30 * 24 * 60 * 60, true));
    }

    #[test]
    fn a_newer_release_is_applied_after_a_rollback_of_an_older_one() {
        // `maybe_apply` asks the handover record about the staged version only, so the record of 9.9.1 does not hold 9.9.2.
        crate::backend::update::handover::set_note_for_test("9.9.1", "9.9.1 did not answer within 300 seconds");
        assert!(crate::backend::update::handover::note_for("9.9.1").is_some());
        assert!(crate::backend::update::handover::note_for("9.9.2").is_none());
        let mut d = download_in("9.9.2", "ready");
        d.ready_at = Some(1_000);
        let mut s = offered("9.9.2");
        s.install = "headless-user".into();
        s.download = Some(d.clone());
        let failed_before = crate::backend::update::handover::note_for(&d.version).is_some();
        assert!(auto_apply_due(&s, &d, 1_000 + AUTO_APPLY_AFTER.as_secs(), failed_before));
        crate::backend::update::handover::clear_note_for_test();
    }

    #[test]
    fn disabling_background_updates_disables_apply_of_a_staged_headless_release() {
        let config = ConfigState::new();
        config.update_settings(
            serde_json::from_value(serde_json::json!({
                "update:auto": false,
                "update:autoapply": true
            }))
            .unwrap(),
        );

        assert!(!switches(&config).apply);
    }

    #[test]
    fn a_download_under_way_or_staged_is_left_alone() {
        for state in ["downloading", "unpacking", "ready", "waiting", "restarting"] {
            let mut tries = DownloadTries::default();
            let mut s = offered("0.60.2");
            s.download = Some(download_in("0.60.2", state));
            assert!(!wants_download(&s, &mut tries), "{state}");
        }
    }

    #[test]
    fn a_download_of_an_older_release_does_not_block_the_newer_one() {
        let mut tries = DownloadTries::default();
        let mut s = offered("0.60.3");
        s.download = Some(download_in("0.60.2", "ready"));
        assert!(wants_download(&s, &mut tries));
    }

    #[test]
    fn a_failing_download_is_tried_three_times_then_left_to_the_click() {
        let mut tries = DownloadTries::default();
        let mut s = offered("0.60.2");
        s.download = Some(download_in("0.60.2", "failed"));
        for _ in 0..MAX_DOWNLOAD_TRIES {
            assert!(wants_download(&s, &mut tries));
        }
        assert!(!wants_download(&s, &mut tries));
        // A newer release starts over.
        let mut newer = offered("0.60.3");
        newer.download = Some(download_in("0.60.2", "failed"));
        assert!(wants_download(&newer, &mut tries));
    }
}
