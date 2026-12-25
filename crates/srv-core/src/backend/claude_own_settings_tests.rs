// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use std::path::Path;

use serde_json::{json, Value};

use super::*;
use crate::backend::mcp_config_file::with_data_home;

fn pane(mode: &str, cwd: &Path, settings: &str) -> MetaMapType {
    [("agentMode", json!(mode)), ("agentProvider", json!("claude")), ("cmd:cwd", json!(cwd.to_string_lossy())), ("cmd:args", json!(["-p", "--settings", settings]))]
        .into_iter()
        .map(|(k, v)| (k.to_string(), v))
        .collect()
}

fn flags(settings: &str) -> Vec<String> {
    ["-p", "--settings", settings].map(str::to_string).to_vec()
}

/// What a turn under enforce is given, after checking it is started, keeps everything else and is given the same again.
fn given(meta: &MetaMapType, settings: &str) -> String {
    assert_eq!(refusal_if(true, meta), None, "{settings}");
    let out = with_gate_if(true, meta, flags(settings));
    assert_eq!((out.len(), &out[..2]), (3, &["-p".to_string(), "--settings".to_string()][..]), "{out:?}");
    assert_eq!(with_gate_if(true, meta, out.clone()), out, "given the same again");
    out[2].clone()
}

/// The flags of a turn that is refused, were it built all the same.
fn gate_alone() -> Vec<String> {
    flags(&crate::backend::turn_gate_rows::gate_settings())
}

fn assert_gated(text: &str) {
    let settings: Value = serde_json::from_str(text).unwrap();
    assert_eq!(settings["disableAllHooks"], json!(false), "{text}");
    assert_eq!(settings["hooks"]["PreToolUse"], json!([crate::backend::turn_gate_rows::hook_entry_for(true)]), "{text}");
    assert_eq!(settings["env"]["A"], json!("1"), "the agent's own settings stay: {text}");
}

const OWN: &str = r#"{"disableAllHooks":true,"env":{"A":"1"},"hooks":null}"#;

/// With the gate off or in shadow the turn's flags and the agent's file are left byte for byte.
fn assert_untouched(meta: &MetaMapType, settings: &str, file: &Path) {
    let before = std::fs::read(file).ok();
    assert_eq!(with_gate_if(false, meta, flags(settings)), flags(settings), "{settings}");
    assert_eq!(refusal_if(false, meta), None, "{settings}");
    assert_eq!(std::fs::read(file).ok(), before);
}

#[test]
fn an_agents_own_settings_in_its_agentmux_folder_are_given_with_the_gates_hook() {
    let data = tempfile::tempdir().unwrap();
    let home = data.path().join("agents").join("aria");
    std::fs::create_dir_all(&home).unwrap();
    let mine = home.join("mine.json");
    std::fs::write(&mine, OWN).unwrap();
    with_data_home(data.path(), || {
        let meta = pane("host", &home, "mine.json");
        assert_untouched(&meta, "mine.json", &mine);
        let path = given(&meta, "mine.json");
        assert!(!Path::new(&path).starts_with(&home), "the copy is kept outside the folder: {path}");
        assert_gated(&std::fs::read_to_string(&path).unwrap());
        assert_eq!(std::fs::read_to_string(&mine).unwrap(), OWN, "the agent's own file is not written");

        // Inline stays inline.
        assert_gated(&given(&pane("host", &home, OWN), OWN));

        for broken in ["missing.json", r#"{"env":{"A":"secret-value""#] {
            let meta = pane("host", &home, broken);
            let why = refusal_if(true, &meta).expect(broken);
            assert!(why.contains("--settings") && !why.contains("secret-value"), "{why}");
            assert_eq!(with_gate_if(true, &meta, flags(broken)), gate_alone());
            assert_untouched(&meta, broken, &home.join(broken));
        }
    });
}

#[test]
fn a_container_agents_own_settings_go_by_the_path_the_container_sees() {
    let data = tempfile::tempdir().unwrap();
    let home = data.path().join("agents").join("aria");
    std::fs::create_dir_all(home.join(".claude")).unwrap();
    let mine = home.join(".claude").join("mine.json");
    std::fs::write(&mine, OWN).unwrap();
    std::fs::write(data.path().join("agents").join("outside.json"), OWN).unwrap();
    with_data_home(data.path(), || {
        for named in [".claude/mine.json", "/workspace/.claude/mine.json"] {
            let meta = pane("container", &home, named);
            assert_untouched(&meta, named, &mine);
            assert_eq!(given(&meta, named), "/workspace/.claude/agentmux-turn-settings.json");
            let copy = std::fs::read_to_string(home.join(IN_WORKSPACE)).unwrap();
            assert_gated(&copy);
            let host = data.path().to_string_lossy().replace('\\', "/");
            assert!(!copy.replace('\\', "/").contains(&host) && copy.contains("\"agentmux-bashwrap gate --enforcing\""), "{copy}");
        }
        let on_this_computer = mine.to_string_lossy().into_owned();
        // Too big to be read, and a folder.
        std::fs::write(home.join("big.json"), format!("{OWN}{}", " ".repeat(1024 * 1024))).unwrap();
        std::fs::create_dir(home.join("folder.json")).unwrap();
        // The name of a copy is not trusted: nothing is mounted there for an AgentMux folder.
        let named_as_a_copy = "/home/agent/.agentmux/mcp/claude-settings-merged-anything.json";
        let leading_out = "/home/agent/.agentmux/mcp/claude-settings-merged-/../../..";
        for named in ["/home/agent/other.json", "~/mine.json", "../outside.json", "/workspacemine.json", on_this_computer.as_str(), "big.json", "folder.json", named_as_a_copy, leading_out] {
            let meta = pane("container", &home, named);
            let why = refusal_if(true, &meta).expect(named);
            assert!(why.contains(named) && why.contains("/workspace"), "{why}");
            assert_eq!(with_gate_if(true, &meta, flags(named)), gate_alone());
            assert_untouched(&meta, named, &mine);
        }
    });
}

#[test]
fn a_container_agent_in_a_persons_project_is_given_a_copy_from_the_folder_it_can_only_read() {
    let (data, project) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let mine = project.path().join("mine.json");
    std::fs::write(&mine, OWN).unwrap();
    let work_dir = project.path().to_string_lossy().into_owned();
    with_data_home(data.path(), || {
        let meta = pane("container", project.path(), "mine.json");
        assert!(refusal_if(true, &meta).is_some(), "no config folder to mount yet");
        let config = crate::backend::mcp_config_file::relocated_path(&work_dir, "").expect("a person's project keeps it outside");
        crate::backend::mcp_config_file::write_relocated(&config, "{}").unwrap();
        let shown = given(&meta, "mine.json");
        for named in ["/home/agent/.agentmux/mcp/claude-settings-merged-anything.json", "/home/agent/.agentmux/mcp/claude-settings-merged-/../../.."] {
            let meta = pane("container", project.path(), named);
            assert!(refusal_if(true, &meta).is_some(), "{named}");
            assert_eq!(with_gate_if(true, &meta, flags(named)), gate_alone());
        }
        let name = shown.strip_prefix("/home/agent/.agentmux/mcp/").expect("the mounted folder");
        assert_gated(&std::fs::read_to_string(config.parent().unwrap().join(name)).unwrap());
        assert!(!project.path().join(".claude").exists(), "nothing is written into the person's project");
        assert_untouched(&meta, "mine.json", &mine);
    });
}

#[cfg(unix)]
#[test]
fn a_pipe_in_a_containers_folder_does_not_hold_the_turn() {
    let data = tempfile::tempdir().unwrap();
    let home = data.path().join("agents").join("aria");
    std::fs::create_dir_all(&home).unwrap();
    let pipe = std::ffi::CString::new(home.join("mine.json").to_str().unwrap()).unwrap();
    // SAFETY: a valid NUL-terminated path.
    assert_eq!(unsafe { libc::mkfifo(pipe.as_ptr(), 0o600) }, 0);
    with_data_home(data.path(), || {
        assert!(refusal_if(true, &pane("container", &home, "mine.json")).is_some());
    });
}

#[cfg(unix)]
#[test]
fn a_link_out_of_a_containers_folder_is_not_read() {
    let data = tempfile::tempdir().unwrap();
    let home = data.path().join("agents").join("aria");
    std::fs::create_dir_all(&home).unwrap();
    let secret = data.path().join("secret.json");
    std::fs::write(&secret, OWN).unwrap();
    std::os::unix::fs::symlink(&secret, home.join("mine.json")).unwrap();
    with_data_home(data.path(), || {
        let meta = pane("container", &home, "mine.json");
        assert!(refusal_if(true, &meta).is_some());
        assert!(!home.join(IN_WORKSPACE).exists(), "nothing of it reaches the folder");
    });
}

#[test]
fn an_agents_own_settings_that_hold_what_the_gate_does_not_take_are_named() {
    let data = tempfile::tempdir().unwrap();
    let home = data.path().join("agents").join("aria");
    std::fs::create_dir_all(&home).unwrap();
    with_data_home(data.path(), || {
        for (own, key) in [(r#"{"permissions":{"defaultMode":"banana"}}"#, "permissions.defaultMode"), (r#"{"env":{"A":"secret-value"},"theme":"dark"}"#, "theme")] {
            let mine = home.join("mine.json");
            std::fs::write(&mine, own).unwrap();
            for named in ["mine.json", own] {
                for mode in ["host", "container"] {
                    let meta = pane(mode, &home, named);
                    let why = refusal_if(true, &meta).expect(named);
                    assert!(why.contains(&format!("`{key}`")) && !why.contains("secret-value"), "{why}");
                    assert_eq!(with_gate_if(true, &meta, flags(named)), gate_alone());
                    assert_untouched(&meta, named, &mine);
                }
            }
        }
    });
}
