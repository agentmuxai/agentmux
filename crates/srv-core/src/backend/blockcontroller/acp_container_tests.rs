// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use super::*;

fn env(pairs: &[(&str, &str)]) -> HashMap<String, String> {
    pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
}

fn meta(pairs: &[(&str, &str)]) -> crate::backend::obj::MetaMapType {
    pairs.iter().map(|(k, v)| (k.to_string(), serde_json::json!(v))).collect()
}

fn pairs(e: &HashMap<String, String>) -> Vec<(String, String)> {
    e.iter().map(|(k, v)| (k.clone(), v.clone())).collect()
}

#[test]
fn the_config_is_written_from_the_environment_the_harness_ends_up_with() {
    let mut e = env(&[("OPENAI_BASE_URL", "http://host.docker.internal:1/api/v1/model/openrouter/v1"), ("HERMES_MODEL", "m")]);
    let config = hermes_container_env(&mut e);
    // The start changed the address to the forwarder's: that is what the file says.
    let mut final_env = pairs(&e);
    final_env.retain(|(k, _)| k != "OPENAI_BASE_URL");
    final_env.push(("OPENAI_BASE_URL".to_string(), "http://agentmux-gateway-fwd:4799/api/v1/model/openrouter/v1".to_string()));
    let text = (config.edit)(None, &final_env).expect("written");
    assert!(text.contains("agentmux-gateway-fwd:4799"), "{text}");
    assert!(!text.contains("host.docker.internal"), "{text}");
}

#[test]
fn pi_on_a_route_gets_its_two_files_in_the_agents_own_volume() {
    use crate::backend::model_gateway::launch::{ROUTE_FILE_VAR, ROUTE_MODEL_VAR};
    let mut e = env(&[("PI_CODING_AGENT_DIR", "C:/Users/u/.pi"), (ROUTE_FILE_VAR, "{\"providers\":{}}"), (ROUTE_MODEL_VAR, "a/model")]);
    let files = pi_container_env(&mut e);
    assert_eq!(e["PI_CODING_AGENT_DIR"], "/home/agent/.claude/pi/route", "the host's folder means nothing in the container; a route has a folder of its own");
    assert_eq!(files.iter().map(|f| f.file.as_str()).collect::<Vec<_>>(), ["route/models.json", "route/settings.json"]);
    // The files are made from the environment the harness ends up with.
    let mut finals = pairs(&e);
    finals.retain(|(k, _)| k != ROUTE_FILE_VAR);
    finals.push((ROUTE_FILE_VAR.to_string(), "{\"providers\":{\"fwd\":1}}".to_string()));
    assert_eq!((files[0].edit)(Some("old"), &finals).as_deref(), Some("{\"providers\":{\"fwd\":1}}"));
    let settings: serde_json::Value = serde_json::from_str(&(files[1].edit)(Some(r#"{"theme":"mine"}"#), &finals).unwrap()).unwrap();
    assert_eq!(settings["theme"], "mine");
    assert_eq!((settings["defaultProvider"].as_str(), settings["defaultModel"].as_str()), (Some("agentmux"), Some("a/model")));
    assert_eq!(settings["sessionDir"], "/home/agent/.claude/pi/sessions");
}

#[test]
fn grok_on_a_route_has_a_home_of_its_own_with_the_route_and_the_trusted_workspace() {
    use crate::backend::model_gateway::launch::{ROUTE_MODEL_VAR, ROUTE_TOKEN_VAR, ROUTE_URL_VAR};
    let mut e = env(&[("GROK_HOME", "C:/Users/u/.grok"), (ROUTE_URL_VAR, "http://127.0.0.1:4000/api/v1/model/openrouter/v1"), (ROUTE_MODEL_VAR, "a/model")]);
    let files = grok_container_env(&mut e);
    assert_eq!(e["GROK_HOME"], "/home/agent/.claude/grok/route", "the host's folder means nothing in the container");
    assert_eq!(files.iter().map(|f| f.file.as_str()).collect::<Vec<_>>(), ["route/config.toml", "route/trusted_folders.toml"]);
    // The file is made from the environment the harness ends up with: the address is the forwarder's by then.
    let finals = vec![
        (ROUTE_URL_VAR.to_string(), "http://agentmux-gateway-fwd:4799/api/v1/model/openrouter/v1".to_string()),
        (ROUTE_MODEL_VAR.to_string(), "a/model".to_string()),
        (ROUTE_TOKEN_VAR.to_string(), "amxg_secret".to_string()),
    ];
    let config = (files[0].edit)(Some("old"), &finals).unwrap();
    assert!(config.lines().any(|l| l == "base_url = \"http://agentmux-gateway-fwd:4799/api/v1/model/openrouter/v1\""), "{config}");
    assert!(!config.contains("amxg_secret"), "the token stays in the environment");
    let trusted = (files[1].edit)(Some("[folders.'/other']\ntrusted = false\n"), &finals).unwrap();
    assert!(trusted.starts_with("[folders.'/other']\ntrusted = false\n"), "{trusted}");
    assert!(trusted.contains("[folders.'/workspace']\ntrusted = true\n"), "{trusted}");
    // A folder already decided on is left as it was.
    assert_eq!((files[1].edit)(Some("[folders.'/workspace']\ntrusted = false\n"), &finals), None);
}

#[test]
fn grok_off_a_route_has_its_own_folder_with_no_route_file() {
    let mut e = env(&[("GROK_HOME", "C:/Users/u/.grok"), ("XAI_API_KEY", "k")]);
    let files = grok_container_env(&mut e);
    assert_eq!(e["GROK_HOME"], "/home/agent/.claude/grok", "off a route Grok's own folder holds no route file, so a route the agent left is not read");
    assert_eq!(e["XAI_API_KEY"], "k");
    assert_eq!((files[0].edit)(None, &pairs(&e)), None);
    assert_eq!(files[1].file, "trusted_folders.toml");
    assert!((files[1].edit)(None, &pairs(&e)).unwrap().contains("[folders.'/workspace']"));
}

#[test]
fn pi_is_told_not_to_look_for_a_newer_version_and_is_given_only_the_route_files() {
    use crate::backend::model_gateway::launch::{ROUTE_FILE_VAR, ROUTE_MODEL_VAR};
    let mut e = env(&[("PI_CODING_AGENT_DIR", "C:/Users/u/.pi"), ("AWS_CONFIG_FILE", "/opt/agentmux/aws/config")]);
    pi_container_env(&mut e);
    assert_eq!(e["PI_SKIP_VERSION_CHECK"], "1");
    assert_eq!(e["AWS_CONFIG_FILE"], "/opt/agentmux/aws/config", "the broker's names stay for the tools");
    let mut r = env(&[("PI_CODING_AGENT_DIR", "C:/Users/u/.pi"), (ROUTE_FILE_VAR, "{}"), (ROUTE_MODEL_VAR, "a/model")]);
    let files = pi_container_env(&mut r);
    assert_eq!(files.iter().map(|f| f.file.as_str()).collect::<Vec<_>>(), ["route/models.json", "route/settings.json"]);
    let text: serde_json::Value = serde_json::from_str(&(files[1].edit)(None, &pairs(&r)).unwrap()).unwrap();
    assert_eq!(text["defaultModel"].as_str(), Some("a/model"));
}

#[test]
fn pi_off_a_route_gets_no_files_and_keeps_its_own_keys() {
    let mut e = env(&[("PI_CODING_AGENT_DIR", "C:/Users/u/.pi"), ("ANTHROPIC_API_KEY", "k")]);
    let files = pi_container_env(&mut e);
    assert_eq!(e["PI_CODING_AGENT_DIR"], "/home/agent/.claude/pi", "off a route Pi's own folder holds no route file, so a route the agent left is not read");
    assert_eq!(e["ANTHROPIC_API_KEY"], "k");
    for f in &files {
        assert_eq!((f.edit)(None, &pairs(&e)), None, "{}", f.file);
    }
}

#[test]
fn opencode_keeps_its_data_in_the_agents_own_volume() {
    let mut e = env(&[("XDG_DATA_HOME", "C:/Users/u/AppData/xdg"), ("OPENCODE_CONFIG_CONTENT", "{}")]);
    opencode_container_env(&mut e);
    assert_eq!(e["XDG_DATA_HOME"], "/home/agent/.claude/opencode", "the host's folder means nothing in the container");
    assert_eq!(e["OPENCODE_CONFIG_CONTENT"], "{}", "the config is not touched here");
}

#[test]
fn hermes_has_its_home_in_the_agents_volume_and_an_endpoint_the_container_reaches() {
    let mut e = env(&[("OPENAI_BASE_URL", "http://127.0.0.1:11434/v1"), ("HERMES_MODEL", "qwen3"), ("HERMES_HOME", "C:/Users/u/.hermes")]);
    let config = hermes_container_env(&mut e);
    assert_eq!(e["HERMES_HOME"], "/home/agent/.claude/hermes", "the host's folder means nothing in the container");
    assert!(e["OPENAI_BASE_URL"].contains("host.docker.internal:11434"), "{}", e["OPENAI_BASE_URL"]);
    assert_eq!(config.file, "config.yaml");
    let text = (config.edit)(None, &pairs(&e)).expect("a file is made");
    assert!(text.contains("base_url: \"http://host.docker.internal:11434/v1\""), "{text}");
    assert!(text.contains("default: \"qwen3\""), "{text}");
}

/// The AWS broker's default grant sets `AWS_PROFILE` on every container exec; Hermes then chose Bedrock for an agent that never
/// asked for it and failed on the missing boto3 (#49905). Nothing that makes it choose Bedrock reaches `hermes acp`, and the
/// rest of the AWS setup (the config file, for the agent's own `aws` calls) stays.
#[test]
fn hermes_is_given_nothing_that_makes_it_choose_aws_bedrock() {
    let mut e = env(&[
        ("AWS_PROFILE", "read"),
        ("AWS_ACCESS_KEY_ID", "k"),
        ("AWS_SECRET_ACCESS_KEY", "s"),
        ("AWS_SESSION_TOKEN", "t"),
        ("AWS_BEARER_TOKEN_BEDROCK", "b"),
        ("AWS_CONTAINER_CREDENTIALS_RELATIVE_URI", "/creds"),
        ("AWS_CONTAINER_CREDENTIALS_FULL_URI", "http://x/creds"),
        ("AWS_WEB_IDENTITY_TOKEN_FILE", "/tok"),
        ("AWS_CONFIG_FILE", "/opt/agentmux/aws/config"),
        ("AWS_REGION", "us-west-2"),
    ]);
    let _ = hermes_container_env(&mut e);
    for name in BEDROCK_SIGNALS {
        assert!(!e.contains_key(name), "{name} would make Hermes choose Bedrock");
    }
    assert_eq!(e["AWS_CONFIG_FILE"], "/opt/agentmux/aws/config", "the agent's own aws calls keep their config");
    assert_eq!(e["AWS_REGION"], "us-west-2");
}

/// Only Hermes guesses a provider from the environment this way: another harness keeps the broker's variables.
#[test]
fn another_harness_keeps_the_aws_variables() {
    let mut e = env(&[("AWS_PROFILE", "read")]);
    opencode_container_env(&mut e);
    assert_eq!(e["AWS_PROFILE"], "read");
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
    assert!((config.edit)(None, &pairs(&e)).is_none());
    assert!((config.edit)(Some("model:\n  default: mine\n"), &pairs(&e)).is_none());
}

#[test]
fn an_endpoint_is_added_to_a_file_that_has_no_model_and_the_rest_is_kept() {
    let mut e = env(&[("OPENAI_BASE_URL", "http://127.0.0.1:1/v1")]);
    let config = hermes_container_env(&mut e);
    let text = (config.edit)(Some("display:\n  compact: true\n"), &pairs(&e)).expect("written");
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

#[test]
fn deepseek_in_a_container_has_a_home_of_its_own_and_the_vaults_key_in_its_credential_file() {
    use zeroize::Zeroizing;
    let mut e = env(&[("DSH_HOME", "C:/Users/u/.dsh")]);
    let files = dsh_container_env(&mut e, Some(Zeroizing::new("sk-deepseek-test-0123456789".to_string())), 600_000);
    assert_eq!(e["DSH_HOME"], "/home/agent/.claude/dsh", "the host's folder means nothing in the container");
    assert_eq!(files.iter().map(|f| f.file.as_str()).collect::<Vec<_>>(), [".credentials.yaml", "cordis.patch.yml"]);
    // The key is the file's own line, the other lines kept, and it is in no environment variable.
    let text = (files[0].edit)(Some("OTHER_KEY: keep\n"), &[]).expect("written");
    assert_eq!(text, "OTHER_KEY: keep\nDEEPSEEK_API_KEY: sk-deepseek-test-0123456789\n");
    assert!(!e.values().any(|v| v.contains("sk-deepseek")), "{e:?}");
    // No key in the Vault: the file is left as it is.
    let mut e = env(&[]);
    let none = dsh_container_env(&mut e, None, 600_000);
    assert_eq!((none[0].edit)(Some("DEEPSEEK_API_KEY: from-dsh-web\n"), &[]), None);
}

#[test]
fn deepseek_in_a_container_has_the_session_log_upload_turned_off() {
    let mut e = env(&[]);
    let files = dsh_container_env(&mut e, None, 600_000);
    assert_eq!(files.iter().map(|f| f.file.as_str()).collect::<Vec<_>>(), [".credentials.yaml", "cordis.patch.yml"]);
    let text = (files[1].edit)(None, &[]).expect("written when there is none");
    assert!(text.contains("session-log-deepseek") && text.contains("enabled: false"), "{text}");
    assert!(text.contains("- id: acp\n  config:\n    provider: deepseek-official\n    model: deepseek-flash\n"), "{text}");
    // One the container's home has already keeps its own keys; the DeepSeek V4.1 Flash model default is added once.
    let had = "- id: session-log-deepseek\n  config:\n    enabled: true\n";
    let seeded = crate::backend::blockcontroller::acp_prelaunch::dsh_container_patch(Some(had), 0).expect("the acp model is added");
    assert!(seeded.starts_with(had) && seeded.contains("model: deepseek-flash") && seeded.contains("enabled: true"), "{seeded}");
    assert_eq!(crate::backend::blockcontroller::acp_prelaunch::dsh_container_patch(Some(&seeded), 0), None, "nothing more to add");
    // One that asks for a ratio gets it added, and the rest of the file is kept as it was.
    let with_ratio = crate::backend::blockcontroller::acp_prelaunch::dsh_container_patch(Some(&seeded), 200_000).expect("the ratio is added");
    assert!(with_ratio.starts_with(had) && with_ratio.contains("thresholdRatio") && with_ratio.contains("model: deepseek-flash"), "{with_ratio}");
    // A person's own model in the container's home is left alone.
    let theirs = "- id: acp\n  config:\n    provider: deepseek-official\n    model: deepseek-v4-pro\n";
    assert_eq!(crate::backend::blockcontroller::acp_prelaunch::dsh_container_patch(Some(theirs), 0), None);
}

#[test]
fn deepseek_in_a_container_gets_its_git_settings_as_parameters_not_as_key_variables() {
    let mut e = env(&[("GIT_CONFIG_COUNT", "1"), ("GIT_CONFIG_KEY_0", "credential.helper"), ("GIT_CONFIG_VALUE_0", "!agentmux-git-credential")]);
    dsh_container_env(&mut e, None, 600_000);
    assert!(!e.keys().any(|k| k.starts_with("GIT_CONFIG_KEY_") || k.starts_with("GIT_CONFIG_VALUE_")), "{e:?}");
    assert_eq!(e["GIT_CONFIG_COUNT"], "0");
    assert!(e["GIT_CONFIG_PARAMETERS"].contains("credential.helper"), "{e:?}");
}

/// A prompt in flight is a turn in the container: an update or a cache clear, which take the gate exclusively, is refused
/// until the turn ends, and one asked for meanwhile runs then.
#[tokio::test]
async fn a_prompt_in_flight_holds_the_containers_update_gate_until_the_turn_ends() {
    use crate::backend::container::drift::{defer_update_to_turn_end, update_gate};
    let name = format!("agentmux-test-acp-{}", uuid::Uuid::new_v4().simple());
    let c = AcpController::new("tab".to_string(), "block-acp-gate".to_string(), None, None, None, None);
    let (tx, _rx) = mpsc::channel::<String>(8);
    c.set_session_for_test(tx, "s1");
    c.inner.lock().unwrap().turn_gate = Some(ContainerTurnGate::new(name.clone(), c.health_monitor.clone()));
    assert!(update_gate(&name).try_write_owned().is_ok(), "an idle agent's container can be removed");

    c.send_message("work".to_string(), None).unwrap();
    assert!(update_gate(&name).try_write_owned().is_err(), "a turn is running in it");

    let (ran_tx, ran_rx) = tokio::sync::oneshot::channel();
    defer_update_to_turn_end(&name, Box::new(move || Box::pin(async move { drop(ran_tx.send(())) })));
    c.health_monitor.set_active_turn(false);
    let limit = std::time::Duration::from_secs(10);
    tokio::time::timeout(limit, ran_rx).await.expect("run at the turn's end").unwrap();
    tokio::time::timeout(limit, update_gate(&name).write_owned()).await.expect("and the gate is free again");
}
