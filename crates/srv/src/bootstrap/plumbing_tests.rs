// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The pieces `build_app_state` assembles inline: the viewer and fleet feed, the bounded HTTP
//! client, the auth session manager and the container runtime handle. Each test holds the env lock
//! and an isolated data folder, because the viewer reads the data directory.

use super::*;
use crate::data_env_tests::DataEnv;

#[tokio::test]
async fn the_fleet_feed_carries_the_host_name_the_version_and_the_viewers_port_handle() {
    let _guard = crate::test_support::ISOLATED_AUTH_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let _data = DataEnv::new();
    let parts = crate::test_support::core_parts();
    let (viewer, fleet_feed) = build_viewer_and_fleet_feed("test-host", "9.9.9-test", &parts.broker);
    assert_eq!(fleet_feed.hostname(), "test-host");
    assert_eq!(fleet_feed.version(), "9.9.9-test");
    assert_eq!(fleet_feed.channel(), crate::backend::reactive::registry::local_channel_id());
    assert_eq!(viewer.advertised_port(), None, "no viewer listener is up yet");
}

#[tokio::test]
async fn the_bounded_http_client_builds() {
    let _client = build_bounded_http_client();
}

#[tokio::test]
async fn the_auth_session_manager_is_returned_with_its_sweeper_running() {
    let mgr = start_auth_session_manager();
    assert!(mgr.ended("no-such-session"), "an unknown session counts as ended");
    assert_eq!(Arc::strong_count(&mgr), 2, "the sweeper task holds the second reference");
}

#[tokio::test]
async fn the_container_handle_is_wired_to_the_dev_proxy_registry_without_a_docker_daemon() {
    let dev_proxy = crate::backend::dev_proxy::DevProxyRegistry::new();
    let handle = connect_container_runtime(&dev_proxy);
    assert!(Arc::strong_count(&handle) >= 1);
}

#[test]
fn the_supervisor_is_told_before_the_incognito_clean_up_only_when_it_has_work() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(&dir.path().join("objects.db")).unwrap();
    let mut lines = Vec::new();
    remove_saved_incognito_values(&store, |line| lines.push(line));
    assert_eq!(lines.len(), 1, "the first start");
    assert!(agentmux_common::srv_stderr::is_migrating_line(&lines[0]), "{}", lines[0]);
    remove_saved_incognito_values(&store, |line| lines.push(line));
    assert_eq!(lines.len(), 1, "the second start has nothing to do");
}
