// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use super::*;

#[test]
fn a_model_in_the_file_is_one_the_person_picked_and_is_never_replaced() {
    for set in [
        "model: openai/gpt-5\n",
        "model:\n  provider: nous\n  default: upstage/solar-mini-4-5:free\n",
        "model:\n  provider: custom\n  base_url: \"http://127.0.0.1:1/v1\"\n  default: \"meta/muse-ember-1.1:free\"\n",
        "toolsets:\n  - hermes-cli\nmodel:\n  model: x/y\n",
        "model: {default: a/b}\n",
    ] {
        assert!(model_is_set(set), "{set:?}");
    }
}

#[test]
fn a_file_with_no_model_in_it_gets_one() {
    for unset in [
        "",
        "# nothing\n",
        "model: \"\"\n",
        "model: ''\n",
        "model:\n  provider: nous\n",
        "model:\n  default: \"\"\n  provider: nous\n",
        "model:   # none yet\n  provider: auto\n",
        "toolsets:\n  - hermes-cli\n",
        // Another key that merely starts with the word, and a `default:` of a different block.
        "model_aliases:\n  default: fast\n",
        "display:\n  default: compact\n",
    ] {
        assert!(!model_is_set(unset), "{unset:?}");
    }
}

#[test]
fn only_a_portal_sign_in_counts() {
    assert!(signed_in_to_portal(r#"{"version":1,"active_provider":"nous","providers":{"nous":{"access_token":"a","refresh_token":"r"}}}"#));
    assert!(signed_in_to_portal(r#"{"providers":{"nous":{"refresh_token":"r"}}}"#));
    assert!(!signed_in_to_portal(r#"{"providers":{"nous":{"access_token":""}}}"#));
    assert!(!signed_in_to_portal(r#"{"providers":{"openai-codex":{"access_token":"a"}}}"#));
    assert!(!signed_in_to_portal(r#"{"providers":{}}"#));
    assert!(!signed_in_to_portal("not json"));
    assert!(!signed_in_to_portal(""));
}

#[test]
fn the_sign_in_is_read_from_the_account_folder_above_an_agents_profile() {
    let account = Path::new("/h/shared/providers/hermes");
    assert_eq!(account_root(&account.join("profiles").join("uid-1")), account);
    // A home that is not a profile holds its own sign-in.
    assert_eq!(account_root(account), account);
    assert_eq!(account_root(Path::new("/h/other/home")), Path::new("/h/other/home"));
}

#[test]
fn a_key_that_is_there_with_no_value_is_not_a_model() {
    assert!(is_a_model("openai/gpt-5
"));
    assert!(is_a_model("z-ai/glm-5.2"));
    for none in ["", "
", "None
", "null", "~", "\"\"", "''", "  "] {
        assert!(!is_a_model(none), "{none:?}");
    }
}

#[test]
fn only_a_plain_model_id_is_written() {
    assert_eq!(model_id("z-ai/glm-5.2\n").as_deref(), Some("z-ai/glm-5.2"));
    assert_eq!(model_id("  upstage/solar-mini-4-5:free  ").as_deref(), Some("upstage/solar-mini-4-5:free"));
    let long = "x".repeat(201);
    for bad in ["", "\n", "two words", "a\nb", "x;rm -rf", "$(id)", "a/b\"c", long.as_str()] {
        assert_eq!(model_id(bad), None, "{bad:?}");
    }
}

#[test]
fn python_is_the_one_beside_the_hermes_program_and_nothing_for_a_bare_name() {
    let dir = tempfile::tempdir().unwrap();
    let hermes = dir.path().join(if cfg!(windows) { "hermes.exe" } else { "hermes" });
    std::fs::write(&hermes, "").unwrap();
    assert_eq!(python_beside(&hermes), None);
    let python = dir.path().join(if cfg!(windows) { "python.exe" } else { "python" });
    std::fs::write(&python, "").unwrap();
    assert_eq!(python_beside(&hermes), Some(python));
    assert_eq!(python_beside(Path::new("hermes")), None);
}

#[cfg(unix)]
#[test]
fn a_link_to_hermes_is_followed_to_the_python_of_its_install() {
    let dir = tempfile::tempdir().unwrap();
    let venv = dir.path().join("venv").join("bin");
    std::fs::create_dir_all(&venv).unwrap();
    std::fs::write(venv.join("hermes"), "").unwrap();
    std::fs::write(venv.join("python"), "").unwrap();
    // The link Hermes's installer leaves in ~/.local/bin, beside an unrelated python3.
    let bin = dir.path().join("local-bin");
    std::fs::create_dir_all(&bin).unwrap();
    std::fs::write(bin.join("python3"), "").unwrap();
    std::os::unix::fs::symlink(venv.join("hermes"), bin.join("hermes")).unwrap();
    let program = install_program(&bin.join("hermes").to_string_lossy());
    assert_eq!(python_beside(&program), Some(std::fs::canonicalize(venv.join("python")).unwrap()));
    // A program that is not a link is the path as given.
    assert_eq!(install_program(&venv.join("hermes").to_string_lossy()), venv.join("hermes"));
}

fn env(pairs: &[(&str, &str)]) -> HashMap<String, String> {
    pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
}

#[test]
fn nothing_runs_for_an_agent_that_is_not_signed_in_has_a_model_or_names_an_endpoint() {
    // `cli` does not exist: a step that tried to run it would be an error, and each of these is an Ok(None) before that.
    let cli = "/no/such/hermes";
    let account = tempfile::tempdir().unwrap();
    let home = account.path().join("profiles").join("uid-1");
    std::fs::create_dir_all(&home).unwrap();
    let home_s = home.to_string_lossy().to_string();
    let launch = |extra: &[(&str, &str)]| {
        let mut pairs = vec![("HERMES_HOME", home_s.as_str())];
        pairs.extend_from_slice(extra);
        seed(cli, &env(&pairs))
    };
    // No HERMES_HOME at all.
    assert_eq!(seed(cli, &env(&[])), Ok(None));
    // Not signed in to the Portal.
    assert_eq!(launch(&[]), Ok(None));
    std::fs::write(account.path().join("auth.json"), r#"{"providers":{"nous":{"access_token":"a"}}}"#).unwrap();
    // An endpoint of its own.
    assert_eq!(launch(&[("OPENAI_BASE_URL", "http://127.0.0.1:1/v1")]), Ok(None));
    // A model the person picked.
    std::fs::write(home.join("config.yaml"), "model:\n  provider: nous\n  default: a/b\n").unwrap();
    assert_eq!(launch(&[]), Ok(None));
    // Signed in, no model: it goes on to Hermes, which here is not there.
    std::fs::write(home.join("config.yaml"), "toolsets:\n  - hermes-cli\n").unwrap();
    assert!(launch(&[]).unwrap_err().contains("no Python beside"));
}
