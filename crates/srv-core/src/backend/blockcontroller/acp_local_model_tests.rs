// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use super::*;

fn args(words: &[&str]) -> Vec<String> {
    words.iter().map(|w| w.to_string()).collect()
}

fn env(pairs: &[(&str, &str)]) -> HashMap<String, String> {
    pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
}

fn read(path: &Path) -> Value {
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

#[test]
fn an_agent_with_no_server_and_every_other_harness_is_left_as_it_is() {
    let mut none = env(&[("PI_CODING_AGENT_DIR", "/shared/pi")]);
    assert_eq!(prepare("pi", args(&["--model", "x"]), &mut none), Ok(args(&["--model", "x"])));
    assert_eq!(none, env(&[("PI_CODING_AGENT_DIR", "/shared/pi")]));
    let mut other = env(&[(LOCAL_MODEL_URL_ENV, "http://127.0.0.1:11434")]);
    assert_eq!(prepare("grok", args(&["--model", "x"]), &mut other), Ok(args(&["--model", "x"])));
}

#[test]
fn pi_gets_a_folder_of_the_agents_own_with_the_server_and_the_model() {
    let shared = tempfile::tempdir().unwrap();
    let mut vars = env(&[
        (LOCAL_MODEL_URL_ENV, "http://127.0.0.1:11434/"),
        ("PI_CODING_AGENT_DIR", shared.path().to_str().unwrap()),
        ("AGENTMUX_AGENT_UID", "agent-1"),
    ]);
    assert_eq!(prepare("pi", args(&["--verbose", "--model", "llama3.2:1b"]), &mut vars), Ok(args(&["--verbose"])));
    let home = shared.path().join("agents").join("agent-1");
    assert_eq!(vars["PI_CODING_AGENT_DIR"], home.to_string_lossy());
    let provider = &read(&home.join("models.json"))["providers"][PROVIDER_NAME];
    assert_eq!(provider["baseUrl"], "http://127.0.0.1:11434/v1");
    assert_eq!(provider["models"][0]["id"], "llama3.2:1b");
    assert!(!shared.path().join("models.json").exists(), "the folder every Pi agent shares is not written");
}

#[test]
fn what_pi_wrote_in_its_settings_is_kept() {
    let shared = tempfile::tempdir().unwrap();
    let home = shared.path().join("agents").join("agent-2");
    std::fs::create_dir_all(&home).unwrap();
    std::fs::write(home.join("settings.json"), r#"{"theme":"dark","defaultModel":"old"}"#).unwrap();
    let mut vars = env(&[
        (LOCAL_MODEL_URL_ENV, "http://127.0.0.1:1234/v1"),
        ("PI_CODING_AGENT_DIR", shared.path().to_str().unwrap()),
        ("AGENTMUX_AGENT_UID", "agent-2"),
    ]);
    prepare("pi", args(&["--model=qwen"]), &mut vars).unwrap();
    let settings = read(&home.join("settings.json"));
    assert_eq!((&settings["theme"], &settings["defaultModel"], &settings["defaultProvider"]), (&json!("dark"), &json!("qwen"), &json!(PROVIDER_NAME)));
    assert_eq!(read(&home.join("models.json"))["providers"][PROVIDER_NAME]["baseUrl"], "http://127.0.0.1:1234/v1");
}

#[test]
fn opencode_gets_the_server_in_its_env_for_the_model_and_the_titles() {
    let mut vars = env(&[(LOCAL_MODEL_URL_ENV, "http://127.0.0.1:11434"), ("OPENCODE_CONFIG_CONTENT", r#"{"autoupdate":false}"#)]);
    assert_eq!(prepare("opencode", args(&["acp", "--model", "llama3.2:1b"]), &mut vars), Ok(args(&["acp"])));
    let config: Value = serde_json::from_str(&vars["OPENCODE_CONFIG_CONTENT"]).unwrap();
    assert_eq!(config["model"], "agentmux-local/llama3.2:1b");
    assert_eq!(config["small_model"], "agentmux-local/llama3.2:1b");
    assert_eq!(config["provider"][PROVIDER_NAME]["options"]["baseURL"], "http://127.0.0.1:11434/v1");
    assert_eq!(config["autoupdate"], false, "the agent's own config is kept");
}

#[test]
fn a_server_that_cannot_be_set_up_stops_the_launch() {
    let mut no_model = env(&[(LOCAL_MODEL_URL_ENV, "http://127.0.0.1:11434")]);
    assert!(prepare("opencode", args(&["acp"]), &mut no_model).is_err());
    let mut bad_url = env(&[(LOCAL_MODEL_URL_ENV, "ollama")]);
    assert!(prepare("opencode", args(&["--model", "m"]), &mut bad_url).is_err());
    let mut no_folder = env(&[(LOCAL_MODEL_URL_ENV, "http://127.0.0.1:11434")]);
    assert!(prepare("pi", args(&["--model", "m"]), &mut no_folder).is_err());
}

#[test]
fn the_servers_own_model_name_is_the_harnesss_agentmux_local_one() {
    let options = harness_options::Options {
        model: Some(harness_options::Select {
            config_id: "model".to_string(),
            current: "agentmux-local/llama3.2:1b".to_string(),
            choices: vec![harness_options::Choice { value: "anthropic/x".to_string(), name: "x".to_string() }],
        }),
        effort: None,
    };
    let renamed = |asked: &str| {
        let mut choice = json!({ "model": asked });
        name_as_listed(&mut choice, &options);
        choice["model"].as_str().unwrap().to_string()
    };
    assert_eq!(renamed("llama3.2:1b"), "agentmux-local/llama3.2:1b");
    assert_eq!(renamed("anthropic/x"), "anthropic/x", "a listed model is what was asked");
    assert_eq!(renamed("other"), "other", "one the harness neither runs nor lists keeps its warning");
}
