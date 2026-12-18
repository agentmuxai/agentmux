// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Tests of `ui_handlers.rs`, kept beside it so the handlers file stays
//! within its size baseline (scripts/check-file-sizes.mjs).

use super::{prune_old_screenshots, tab_retry_warranted, SCREENSHOT_RETENTION};
use crate::server::app_api::pane::resolve_placement;
use crate::server::service::layout_intents::Placement;
use agentmux_common::SplitPosition::After;

/// A split asked for as `down:half` gives the new pane half of the space the pane had; a plain "down" keeps the layout's
/// default size. (A browser an agent opens without saying where is a tab, not a split: `agent_tab_default`.)
#[test]
fn a_split_asked_for_as_half_takes_half_the_space() {
    assert_eq!(
        resolve_placement(Some("down:half"), Some("agent-block"), false),
        Placement::Split { target_block_id: "agent-block".into(), horizontal: false, position: After, size_fraction: Some(0.5), focused: false }
    );
    assert!(matches!(
        resolve_placement(Some("down"), Some("agent-block"), false),
        Placement::Split { horizontal: false, size_fraction: None, .. }
    ));
}

#[test]
fn prune_old_screenshots_deletes_only_stale_pngs() {
    let dir = tempfile::tempdir().unwrap();

    let fresh = dir.path().join("fresh.png");
    std::fs::write(&fresh, b"png").unwrap();

    let stale = dir.path().join("stale.png");
    std::fs::write(&stale, b"png").unwrap();
    let old_time = std::time::SystemTime::now() - (SCREENSHOT_RETENTION * 2);
    let file = std::fs::File::options().write(true).open(&stale).unwrap();
    file.set_times(std::fs::FileTimes::new().set_modified(old_time))
        .unwrap();

    // Non-PNG files must never be touched, however old.
    let other = dir.path().join("notes.txt");
    std::fs::write(&other, b"keep me").unwrap();
    let file = std::fs::File::options().write(true).open(&other).unwrap();
    file.set_times(std::fs::FileTimes::new().set_modified(old_time))
        .unwrap();

    prune_old_screenshots(dir.path());

    assert!(fresh.exists(), "fresh screenshot must survive pruning");
    assert!(!stale.exists(), "stale screenshot must be pruned");
    assert!(other.exists(), "non-png files must never be pruned");
}

#[test]
fn only_a_not_shown_answer_on_an_agents_known_pane_earns_the_tab_forward_retry() {
    use agentmux_common::browser_control_types::PAGE_NOT_SHOWN;
    let not_shown = format!("{PAGE_NOT_SHOWN} (its tab is in the background)");
    assert!(tab_retry_warranted(&not_shown, Some("p1"), Some("korp")), "an agent's pane in a background tab is brought forward");
    assert!(!tab_retry_warranted(&not_shown, Some("p1"), None), "a pane nobody drives is the person's to switch");
    assert!(!tab_retry_warranted(&not_shown, None, Some("korp")), "an unknown pane can't be switched");
    assert!(!tab_retry_warranted("the click was sent but the page never received it", Some("p1"), Some("korp")), "any other refusal is sent back as it was");
}
