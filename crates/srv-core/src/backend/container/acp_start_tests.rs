// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use super::*;

#[test]
fn a_harness_that_signs_in_with_an_account_is_not_put_in_a_container_unasked() {
    for harness in ["hermes", "opencode", "pi"] {
        assert!(container_by_default(harness), "{harness}");
    }
    assert!(runs_in_container("grok") && !container_by_default("grok"), "Grok's account sign-in is not carried into a container");
    assert!(!container_by_default("copilot") && !container_by_default(""));
}

#[test]
fn hermes_opencode_pi_and_grok_run_in_a_container_and_the_others_do_not_yet() {
    assert!(runs_in_container("hermes"));
    assert!(runs_in_container("hermes-agent"), "an alias is the same harness");
    assert!(runs_in_container("opencode"));
    assert!(runs_in_container("pi"));
    assert!(runs_in_container("grok"));
    assert!(runs_in_container("dsh"));
    assert!(!container_by_default("dsh") && !container_by_default("grok"), "a key or a sign-in of the person's is not there by itself");
    for other in ["claude", "codex", "gemini", "muse", "copilot", ""] {
        assert!(!runs_in_container(other), "{other}");
    }
}

#[test]
fn only_claude_code_and_the_acp_harnesses_have_a_container_build_and_the_refusal_says_so() {
    for harness in ["claude", "codex", "hermes", "opencode", "pi", "grok", "dsh"] {
        assert!(has_container_build(harness), "{harness}");
    }
    for other in ["gemini", "muse", "copilot", ""] {
        assert!(!has_container_build(other), "{other}");
    }
    assert_eq!(native_only_message("Gemini CLI"), "Gemini CLI can only run as a Native agent. Make it a Native agent (runtime: native).");
}

#[test]
fn a_harness_keeps_its_files_under_the_agents_own_volume() {
    assert_eq!(provider_home("hermes"), "/home/agent/.claude/hermes");
}

#[test]
fn the_harness_runs_through_sh_with_the_install_folders_after_the_images_path() {
    let argv = harness_argv("hermes", &["acp".to_string()]);
    assert_eq!(&argv[..2], ["sh", "-c"]);
    assert!(argv[2].starts_with(r#"PATH="$PATH:/home/agent/.agentmux/cli/node_modules/.bin:"#), "{}", argv[2]);
    assert!(argv[2].ends_with(r#"export PATH; exec "$@""#), "{}", argv[2]);
    assert_eq!(&argv[4..], ["hermes", "acp"], "the command and its arguments go through as they are");
}

fn entries(tar_bytes: &[u8]) -> Vec<(String, u64, u32, String)> {
    let mut archive = tar::Archive::new(tar_bytes);
    archive
        .entries()
        .unwrap()
        .map(|e| {
            let mut e = e.unwrap();
            let path = e.path().unwrap().to_string_lossy().into_owned();
            let (uid, mode) = (e.header().uid().unwrap(), e.header().mode().unwrap());
            let mut text = String::new();
            std::io::Read::read_to_string(&mut e, &mut text).unwrap();
            (path, uid, mode, text)
        })
        .collect()
}

#[test]
fn the_home_is_made_as_folders_owned_by_the_agent_user() {
    let tar = home_tar("/home/agent/.claude/hermes", &[]).unwrap();
    let got = entries(&tar);
    assert_eq!(got.len(), 1);
    assert_eq!((got[0].0.as_str(), got[0].1, got[0].2), ("hermes/", AGENT_UID, 0o700));
}

#[test]
fn a_config_file_goes_in_the_home_private_to_the_agent_user() {
    let tar = home_tar("/home/agent/.claude/hermes", &[("config.yaml", "model:\n")]).unwrap();
    let got = entries(&tar);
    assert_eq!(got.len(), 2);
    assert_eq!(got[1], ("hermes/config.yaml".to_string(), AGENT_UID, 0o600, "model:\n".to_string()));
}

#[test]
fn a_file_in_a_folder_of_the_home_has_the_folder_made_as_the_agents_own() {
    let tar = home_tar("/home/agent/.claude/pi", &[("route/models.json", "{}"), ("route/settings.json", "{}")]).unwrap();
    let got = entries(&tar);
    assert_eq!(got.iter().map(|e| e.0.as_str()).collect::<Vec<_>>(), ["pi/", "pi/route/", "pi/route/models.json", "pi/route/settings.json"]);
    assert_eq!((got[1].1, got[1].2), (AGENT_UID, 0o700), "the folder is the agent's, not the extraction's root");
}

#[test]
fn a_harness_with_two_config_files_gets_both_in_its_home() {
    let tar = home_tar("/home/agent/.claude/pi", &[("models.json", "{}"), ("settings.json", "{\"a\":1}")]).unwrap();
    let got = entries(&tar);
    assert_eq!(got.len(), 3);
    assert_eq!(got[1], ("pi/models.json".to_string(), AGENT_UID, 0o600, "{}".to_string()));
    assert_eq!(got[2].0, "pi/settings.json");
}

#[test]
fn a_file_that_could_not_be_read_is_not_a_file_that_is_not_there() {
    assert_eq!(existing_text(Ok((Some(0), b"A: 1\n".as_slice(), b"".as_slice()))), Existing::Text("A: 1\n".to_string()));
    assert_eq!(existing_text(Ok((Some(1), b"".as_slice(), b"cat: x: No such file or directory\n".as_slice()))), Existing::Absent);
    // A timeout, a container that is not running, a runtime that could not say, another error: the file is left as it is.
    assert_eq!(existing_text(Ok((Some(124), b"".as_slice(), b"".as_slice()))), Existing::Unreadable);
    assert_eq!(existing_text(Ok((None, b"".as_slice(), b"".as_slice()))), Existing::Unreadable);
    assert_eq!(existing_text(Ok((Some(1), b"".as_slice(), b"cat: x: Permission denied".as_slice()))), Existing::Unreadable);
    assert_eq!(existing_text(Err("The agent's container isn't running.")), Existing::Unreadable);
}
