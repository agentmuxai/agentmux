// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::backend::obj::MetaMapType;

fn meta(pairs: &[(&str, &str)]) -> MetaMapType {
    pairs.iter().map(|(k, v)| (k.to_string(), serde_json::json!(v))).collect()
}

#[test]
fn hermes_in_a_container_pane_runs_its_own_portal_sign_in_in_the_agents_volume() {
    let pane = meta(&[("agentMode", "container"), ("agentId", "hanna-1")]);
    let sign_in = ContainerSignIn::of("hermes", &pane).unwrap();
    assert_eq!(sign_in.container, crate::backend::container::container_name_for_slug("hanna-1"));
    assert_eq!(sign_in.command, "hermes");
    assert_eq!(sign_in.sign_in_args(), ["auth", "add", "nous", "--type", "oauth", "--no-browser"]);
    // The agent's own volume, where its session reads the sign-in: never a folder of the host.
    assert_eq!(sign_in.env(), vec![("HERMES_HOME".to_string(), crate::backend::container::acp_start::provider_home("hermes"))]);
    // The program the pane names, as its session runs it.
    let named = meta(&[("agentMode", "container"), ("agentId", "hanna-1"), ("agent:container_command", "/opt/hermes/bin/hermes")]);
    assert_eq!(ContainerSignIn::of("hermes", &named).unwrap().command, "/opt/hermes/bin/hermes");
}

#[test]
fn only_a_container_pane_and_a_harness_with_a_container_sign_in_get_one() {
    let host = meta(&[("agentId", "hanna-1")]);
    assert!(ContainerSignIn::of("hermes", &host).unwrap_err().contains("not a container"));
    let pane = meta(&[("agentMode", "container"), ("agentId", "x-1")]);
    for other in ["claude", "grok", "pi", "opencode"] {
        assert!(ContainerSignIn::of(other, &pane).unwrap_err().contains("no sign-in to run in a container"), "{other}");
    }
}

#[test]
fn the_status_answer_says_signed_in_only_in_its_own_line() {
    assert!(status_says_signed_in("nous: logged in\n  auth_type: oauth\n"));
    assert!(!status_says_signed_in("nous: logged out\n"));
    assert!(!status_says_signed_in("nous: logged out (token expired)\n"));
    assert!(!status_says_signed_in("spotify: logged in\n"));
    assert!(!status_says_signed_in(""));
}

#[test]
fn the_sign_in_reads_nothing_from_its_input_and_runs_with_the_install_on_the_path() {
    let sign_in = ContainerSignIn { container: "c".to_string(), command: "hermes".to_string(), provider: "hermes" };
    let argv = sign_in.sign_in_argv();
    // Through the harness wrapper (the install's folders on the PATH), then a shell that takes its input from /dev/null.
    assert_eq!(&argv[..2], ["sh", "-c"]);
    let at = argv.iter().position(|a| a == "agentmux-sign-in").expect("the inner shell");
    assert_eq!(argv[at - 1], r#"exec "$@" </dev/null"#);
    assert_eq!(&argv[at + 1..], ["hermes", "auth", "add", "nous", "--type", "oauth", "--no-browser"]);
}

#[cfg(unix)]
#[test]
fn a_sign_in_that_asks_a_question_does_not_wait_for_an_answer() {
    // A stand-in that reads a line from its input, as the shared-credential question does: with /dev/null it gets the end of input.
    let out = std::process::Command::new("sh")
        .args(["-c", r#"exec "$@" </dev/null"#, "agentmux-sign-in", "sh", "-c", r#"if read -r line; then echo asked; else echo end-of-input; fi"#])
        .stdin(std::process::Stdio::piped())
        .output()
        .unwrap();
    assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "end-of-input");
}

#[test]
fn the_seed_runs_through_sh_with_the_install_on_the_path() {
    let sign_in = ContainerSignIn { container: "c".to_string(), command: "hermes".to_string(), provider: "hermes" };
    let argv = sign_in.seed_argv();
    assert_eq!(&argv[..2], ["sh", "-c"]);
    assert!(argv.iter().any(|a| a == "agentmux-seed"));
    assert_eq!(argv.last().map(String::as_str), Some("hermes"));
}

/// The seed script against a stand-in `hermes` and `python` (a real `sh` on Linux and macOS).
#[cfg(unix)]
mod seed_script {
    use super::*;
    use std::os::unix::fs::PermissionsExt;
    use std::process::Command;

    fn write_exec(path: &std::path::Path, text: &str) {
        std::fs::write(path, text).unwrap();
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
    }

    /// A folder with a fake `hermes` (config in `$STORE`) and a fake `python` that prints `model`; the folder.
    fn install(model: Option<&str>) -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        write_exec(
            &dir.path().join("hermes"),
            r#"#!/bin/sh
store="$STORE"
case "$1 $2" in
  "config get") grep "^$3=" "$store" 2>/dev/null | cut -d= -f2- | { read -r v && printf '%s\n' "$v" && exit 0; exit 1; } ;;
  "config set") echo "$3=$4" >> "$store" ;;
esac
"#,
        );
        if let Some(model) = model {
            write_exec(&dir.path().join("python"), &format!("#!/bin/sh\necho '{model}'\n"));
        }
        dir
    }

    fn run(dir: &tempfile::TempDir, store: &std::path::Path) -> bool {
        Command::new("sh")
            .args(["-c", HERMES_SEED_SCRIPT, "agentmux-seed"])
            .arg(dir.path().join("hermes"))
            .env("STORE", store)
            .status()
            .unwrap()
            .success()
    }

    #[test]
    fn a_signed_in_agent_with_no_model_gets_the_default_and_the_provider() {
        let dir = install(Some("z-ai/glm-5.2"));
        let store = dir.path().join("config");
        assert!(run(&dir, &store));
        assert_eq!(std::fs::read_to_string(&store).unwrap(), "model.default=z-ai/glm-5.2\nmodel.provider=nous\n");
    }

    #[test]
    fn a_model_that_is_set_is_never_replaced_and_an_empty_one_is_not_a_model() {
        let dir = install(Some("z-ai/glm-5.2"));
        let store = dir.path().join("config");
        std::fs::write(&store, "model.default=meta/picked\n").unwrap();
        assert!(run(&dir, &store));
        assert_eq!(std::fs::read_to_string(&store).unwrap(), "model.default=meta/picked\n");
        std::fs::write(&store, "model.default=None\n").unwrap();
        assert!(run(&dir, &store));
        assert!(std::fs::read_to_string(&store).unwrap().ends_with("model.default=z-ai/glm-5.2\nmodel.provider=nous\n"));
    }

    #[test]
    fn nothing_is_written_without_a_python_or_for_a_name_that_is_not_a_plain_id() {
        let store_of = |dir: &tempfile::TempDir| dir.path().join("config");
        let no_python = install(None);
        assert!(!run(&no_python, &store_of(&no_python)));
        assert!(!store_of(&no_python).exists());
        let odd = install(Some("a b; rm -rf"));
        assert!(!run(&odd, &store_of(&odd)));
        assert!(!store_of(&odd).exists());
    }
}
