// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use super::*;

fn env(pairs: &[(&str, &str)]) -> HashMap<String, String> {
    pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
}

fn meta(pairs: &[(&str, &str)]) -> crate::backend::obj::MetaMapType {
    pairs.iter().map(|(k, v)| (k.to_string(), serde_json::json!(v))).collect()
}

#[test]
fn hermes_has_its_home_in_the_agents_volume_and_an_endpoint_the_container_reaches() {
    let mut e = env(&[("OPENAI_BASE_URL", "http://127.0.0.1:11434/v1"), ("HERMES_MODEL", "qwen3"), ("HERMES_HOME", "C:/Users/u/.hermes")]);
    let config = hermes_container_env(&mut e);
    assert_eq!(e["HERMES_HOME"], "/home/agent/.claude/hermes", "the host's folder means nothing in the container");
    assert!(e["OPENAI_BASE_URL"].contains("host.docker.internal:11434"), "{}", e["OPENAI_BASE_URL"]);
    assert_eq!(config.file, "config.yaml");
    let text = (config.edit)(None).expect("a file is made");
    assert!(text.contains("base_url: \"http://host.docker.internal:11434/v1\""), "{text}");
    assert!(text.contains("default: \"qwen3\""), "{text}");
}

#[test]
fn an_endpoint_that_is_not_loopback_is_left_as_it_was() {
    let mut e = env(&[("OPENAI_BASE_URL", "http://lan-model.example:11434/v1")]);
    let _ = hermes_container_env(&mut e);
    assert_eq!(e["OPENAI_BASE_URL"], "http://lan-model.example:11434/v1");
}

#[test]
fn with_no_endpoint_nothing_is_written_and_a_file_of_the_persons_is_kept() {
    let mut e = env(&[]);
    let config = hermes_container_env(&mut e);
    assert_eq!(e["HERMES_HOME"], "/home/agent/.claude/hermes");
    assert!(!e.contains_key("OPENAI_BASE_URL"));
    assert!((config.edit)(None).is_none());
    assert!((config.edit)(Some("model:\n  default: mine\n")).is_none());
}

#[test]
fn an_endpoint_is_added_to_a_file_that_has_no_model_and_the_rest_is_kept() {
    let mut e = env(&[("OPENAI_BASE_URL", "http://127.0.0.1:1/v1")]);
    let config = hermes_container_env(&mut e);
    let text = (config.edit)(Some("display:\n  compact: true\n")).expect("written");
    assert!(text.starts_with("display:\n  compact: true\n"), "{text}");
    assert!(text.contains("base_url:"), "{text}");
}

#[tokio::test]
async fn a_harness_with_no_container_route_is_refused_before_anything_starts() {
    let c = AcpController::new("tab".into(), "container-refuse".into(), None, None, None, None);
    let m = meta(&[("agentMode", "container"), ("agentId", "a1")]);
    let err = c.start_in_container(&m, "claude", "", Vec::new(), None).unwrap_err();
    assert!(err.contains("does not run in a container yet"), "{err}");
    assert!(!c.is_running(), "nothing was registered");
}

#[tokio::test]
async fn a_pane_with_no_agent_id_has_no_container_to_start() {
    let c = AcpController::new("tab".into(), "container-no-id".into(), None, None, None, None);
    let err = c.start_in_container(&meta(&[]), "hermes", "", Vec::new(), None).unwrap_err();
    assert!(err.contains("no id"), "{err}");
    assert!(!c.is_running());
}

#[test]
fn the_view_the_start_task_holds_is_the_same_controller_state() {
    let c = AcpController::new("tab".into(), "container-view".into(), None, None, None, None);
    let view = c.task_view();
    assert!(Arc::ptr_eq(&c.inner, &view.inner));
    assert!(Arc::ptr_eq(&c.next_rpc_id, &view.next_rpc_id));
    assert!(Arc::ptr_eq(&c.health_monitor, &view.health_monitor));
    assert_eq!(view.block_id, c.block_id);
}

#[test]
fn a_harness_that_ends_says_why_and_a_clean_exit_says_nothing() {
    let end = |code, reason, turn_was_active| HarnessEnd { code, reason, turn_was_active };
    assert_eq!(end(0, None, false).text(), None);
    assert_eq!(end(1, None, false).text().as_deref(), Some("The harness stopped with exit code 1."));
    assert_eq!(end(-1, None, true).text().as_deref(), Some("The harness stopped with exit code -1."));
    // The reason is what the channel could tell, and wins over the code.
    assert_eq!(end(137, Some("the agent ran out of memory"), true).text().as_deref(), Some("The harness stopped: the agent ran out of memory."));
    assert_eq!(end(0, Some("the container stopped"), false).text().as_deref(), Some("The harness stopped: the container stopped."));
}
