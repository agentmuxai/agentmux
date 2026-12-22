// Copyright 2025-2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use super::*;

#[test]
fn only_a_provider_listed_in_cli_usepath_uses_the_copy_on_path() {
    let setting = |value: serde_json::Value| std::collections::HashMap::from([(SETTING_USE_PATH.to_string(), value)]);
    let listed = setting(serde_json::json!(["grok", "claude"]));
    assert!(path_listed(&listed, "grok") && path_listed(&listed, "claude"));
    assert!(!path_listed(&listed, "codex"));
    // Absent, empty or not a list of ids: AgentMux's copy for everyone.
    assert!(!path_listed(&std::collections::HashMap::new(), "grok"));
    assert!(!path_listed(&setting(serde_json::json!([])), "grok"));
    assert!(!path_listed(&setting(serde_json::json!("grok")), "grok"));
    assert!(!path_listed(&setting(serde_json::json!([1, null])), "grok"));
    // No settings attached (a unit test, early boot): nobody uses PATH.
    assert!(!uses_path_cli("grok"));
}

#[test]
fn canonical_ids_resolve() {
    assert!(get_provider("claude").is_some());
    assert!(get_provider("codex").is_some());
    assert!(get_provider("gemini").is_some());
}

/// Every built-in harness is a standard one, in one group: there is no preview tier. A harness added later is
/// standard too, and this list says which are built in.
#[test]
fn every_built_in_harness_is_standard_and_there_is_no_preview_tier() {
    let mut standard: Vec<&str> = all_providers().filter(|p| p.tier == Tier::FirstClass).map(|p| p.id).collect();
    standard.sort_unstable();
    assert_eq!(standard, ["agy", "claude", "codex", "copilot", "dsh", "gemini", "grok", "hermes", "muse", "opencode", "pi"]);
    assert_eq!((Tier::FirstClass.as_str(), Tier::Custom.as_str()), ("first_class", "custom"));
}

/// No built-in provider passes its prompt as an argument; every one reads it from stdin.
#[test]
fn every_provider_reads_its_prompt_from_stdin() {
    for p in all_providers() {
        assert_eq!(p.prompt_arg_flag(), None, "{}", p.id);
    }
}

/// A harness AgentMux no longer offers is not a provider under any name; an agent that used it is told why, and a pane
/// that was opened with it is recognised by its output format.
#[test]
fn the_earlier_antigravity_integration_is_not_a_provider_and_is_refused_with_why() {
    let old = ["antigravity", "antigravity_cli", "Antigravity"];
    for id in old {
        assert!(get_provider(id).is_none(), "{id}");
        let why = retired_reason(id).unwrap_or_else(|| panic!("{id} has no reason"));
        assert!(why.contains("Google's own") && why.contains("Antigravity CLI") && why.contains("another harness"), "{why}");
        assert!(known_install_paths(id).is_empty(), "{id}");
        assert!(crate::backend::cli_download::download_spec(id).is_none(), "{id}");
    }
    for p in all_providers() {
        assert!(retired_reason(p.id).is_none(), "{} is offered", p.id);
        assert_ne!(p.styled_output_format, "agy-stream-json");
    }
    // Antigravity CLI (`agy`) is offered, runs over ACP, and is not the retired integration.
    assert_eq!(get_provider("agy").map(|p| p.styled_output_format), Some("acp"));
    assert!(retired_reason("agy").is_none() && retired_reason("antigravity-cli").is_none());
    assert!(retired_reason_for_output_format("agy-stream-json").is_some());
    assert!(retired_reason_for_output_format("kimi-stream-json").is_some());
    assert!(retired_reason_for_output_format("qwen-stream-json").is_some());
    assert!(retired_reason_for_output_format("claude-stream-json").is_none());
    // Gemini keeps its own per-agent credential store; it never reads one that belonged to the retired harness.
    let g = get_provider("gemini").unwrap();
    assert_eq!((g.auth_config_dir_env_var, g.auth_dir_name), ("GEMINI_CLI_HOME", "gemini"));
    for p in all_providers() {
        let (a, b) = (p.auth_config_dir_env_var.to_ascii_lowercase(), p.auth_dir_name.to_ascii_lowercase());
        assert!(!a.contains("antigravity") && !b.contains("antigravity"), "{} reads its store", p.id);
    }
    // The seed lists no agent on a retired harness, so a new install never offers one; Antigravity CLI (`agy`) is seeded.
    let seed: serde_json::Value = serde_json::from_str(include_str!("../../../agent-seed.json")).unwrap();
    for agent in seed["agents"].as_array().unwrap() {
        let provider = agent["provider"].as_str().unwrap();
        assert!(retired_reason(provider).is_none(), "agent-seed.json seeds the retired {provider}");
    }
    assert!(seed["agents"].as_array().unwrap().iter().any(|a| a["provider"] == "agy"), "Antigravity CLI is seeded");
    // Gemini CLI is superseded by agy: a new install is not seeded with it, yet an agent on it still runs.
    assert!(seed["agents"].as_array().unwrap().iter().all(|a| a["provider"] != "gemini"), "Gemini CLI is not seeded");
    assert_eq!(superseded_by("gemini"), Some("agy"));
    assert_eq!(superseded_by("Gemini-CLI"), Some("agy"));
    assert_eq!(superseded_by("claude"), None);
    assert!(retired_reason("gemini").is_none() && get_provider("gemini").is_some(), "an agent on it is not refused");
}

/// A provider's own installer folder is found before AgentMux restarts and picks up the new PATH.
#[test]
fn installer_folders_are_found_before_a_restart() {
    let home = std::path::PathBuf::from("/h");
    let grok = super::grok_install_paths(Some(home.clone()));
    assert_eq!(grok, vec![home.join(".grok").join("bin").join(if cfg!(windows) { "grok.exe" } else { "grok" })]);
    assert!(super::grok_install_paths(None).is_empty());
    // A harness that was removed has no install folder to look in.
    assert!(known_install_paths("goose").is_empty() && known_install_paths("aider").is_empty());
    assert!(known_install_paths("claude").is_empty());
    // Hermes Agent's own installer: the venv of its checkout, and on Linux and macOS the link in ~/.local/bin.
    let hermes = super::hermes_install_paths(Some(std::path::PathBuf::from("/l")), Some(home.clone()));
    if cfg!(windows) {
        assert_eq!(hermes, vec![std::path::PathBuf::from("/l").join("hermes").join("hermes-agent").join("venv").join("Scripts").join("hermes.exe")]);
    } else {
        assert_eq!(hermes[0], home.join(".local").join("bin").join("hermes"));
        assert_eq!(hermes[1], home.join(".hermes").join("hermes-agent").join("venv").join("bin").join("hermes"));
    }
    assert!(super::hermes_install_paths(None, None).is_empty());
    // Google's installer puts the Antigravity CLI in %LOCALAPPDATA%\agy\bin on Windows and ~/.local/bin elsewhere.
    let agy = super::agy_install_paths(Some(std::path::PathBuf::from("/l")), Some(home.clone()));
    if cfg!(windows) {
        assert_eq!(agy, vec![std::path::PathBuf::from("/l").join("agy").join("bin").join("agy.exe")]);
    } else {
        assert_eq!(agy, vec![home.join(".local").join("bin").join("agy")]);
    }
    assert!(super::agy_install_paths(None, None).is_empty());
}

#[test]
fn pi_acp_is_pointed_at_the_pi_installed_beside_it() {
    let dir = tempfile::tempdir().unwrap();
    let pi = dir.path().join(if cfg!(windows) { "pi.cmd" } else { "pi" });
    let acp = dir.path().join(if cfg!(windows) { "pi-acp.cmd" } else { "pi-acp" });
    std::fs::write(&acp, "").unwrap();
    assert_eq!(pi_beside_pi_acp(&acp.to_string_lossy()), None, "no pi yet");
    std::fs::write(&pi, "").unwrap();
    assert_eq!(pi_beside_pi_acp(&acp.to_string_lossy()), Some(pi.to_string_lossy().into_owned()));
    // Other ACP CLIs get nothing.
    let copilot = dir.path().join("copilot.cmd");
    assert_eq!(pi_beside_pi_acp(&copilot.to_string_lossy()), None);
}

#[test]
fn every_provider_declares_at_least_one_supported_vendor() {
    for id in ["claude", "codex", "gemini", "pi", "copilot"] {
        let p = get_provider(id).unwrap_or_else(|| panic!("provider '{id}' not registered"));
        assert!(
            !p.supported_vendors.is_empty(),
            "provider '{id}' declares no supported_vendors"
        );
    }
}

#[test]
fn claude_default_vendor_is_anthropic() {
    assert_eq!(get_provider("claude").unwrap().supported_vendors, &["anthropic"]);
}

#[test]
fn aliases_resolve() {
    assert_eq!(get_provider("claude-code").unwrap().id, "claude");
    assert_eq!(get_provider("claude_code").unwrap().id, "claude");
    assert_eq!(get_provider("codex-cli").unwrap().id, "codex");
    assert_eq!(get_provider("gemini-cli").unwrap().id, "gemini");
    assert_eq!(get_provider("hermes-agent").unwrap().id, "hermes");
    assert_eq!(get_provider("hermes-cli").unwrap().id, "hermes");
    assert_eq!(get_provider("agy-cli").unwrap().id, "agy");
    assert_eq!(get_provider("antigravity-cli").unwrap().id, "agy");
    // The names of a removed harness resolve to nothing: its agents are told why instead.
    for gone in ["qwen-code", "qwen3-coder", "kimi-cli", "openclaw-cli", "mux-code", "kilocode", "cline-cli", "goose-cli", "aider-chat", "crush-cli"] {
        assert!(get_provider(gone).is_none(), "{gone}");
        assert!(retired_reason(gone).is_some(), "{gone}");
    }
}

#[test]
fn unknown_returns_none() {
    assert!(get_provider("unknown-provider").is_none());
}

#[test]
fn all_providers_covers_every_registered_id_exactly_once() {
    let ids: Vec<&str> = all_providers().map(|p| p.id).collect();
    for expected in [
        "claude",
        "codex",
        "gemini",
        "pi",
        "copilot",
        "opencode",
        "grok",
        "dsh",
        "muse",
        "hermes",
        "agy",
    ] {
        assert_eq!(
            ids.iter().filter(|id| **id == expected).count(),
            1,
            "expected exactly one entry for {expected}, got {ids:?}"
        );
    }
    assert_eq!(ids.len(), 11, "must not silently gain/lose a provider: {ids:?}");
}

#[test]
fn all_providers_includes_every_provider_with_a_linkable_history_dir() {
    let with_history: Vec<&str> = all_providers()
        .filter(|p| p.history_native_subdir.is_some())
        .map(|p| p.id)
        .collect();
    assert_eq!(
        with_history.len(),
        3,
        "expected exactly claude/codex/gemini to have a linkable history dir: {with_history:?}"
    );
    for expected in ["claude", "codex", "gemini"] {
        assert!(with_history.contains(&expected), "missing {expected}: {with_history:?}");
    }
}

#[test]
fn claude_persistent_with_persistent_args_present() {
    let p = get_provider("claude").unwrap();
    // Claude runs on the persistent controller so AskUserQuestion can block
    // on a tool_use and consume a tool_result over live stdin (see the
    // controller_type comment on `static CLAUDE`).
    assert!(p.persistent_launch_args.is_some());
    assert_eq!(p.controller_type, ControllerType::Persistent);
    assert_eq!(p.controller_type_str(), "persistent");
}

#[test]
fn codex_uses_exec_resume_strategy() {
    let p = get_provider("codex").unwrap();
    assert!(p.resume_flag.is_none());
    assert_eq!(p.controller_type, ControllerType::Subprocess);
    assert_eq!(p.resume_strategy_str(), "codex-exec");
}

#[test]
fn codex_advertises_app_server_without_enabling_it() {
    let p = get_provider("codex").unwrap();
    let app_server = p.app_server.expect("Codex App Server capability");
    assert_eq!(p.controller_type, ControllerType::Subprocess);
    assert_eq!(app_server.kind, AppServerKind::Codex);
    assert_eq!(
        app_server.launch_args,
        &["app-server", "--listen", "stdio://"]
    );
    assert_eq!(
        app_server.fallback_controller,
        ControllerType::Subprocess
    );
    assert_eq!(app_server.fallback_output_format, "codex-json");
    assert_eq!(p.auth_config_dir_env_var, "CODEX_HOME");
}

#[test]
fn gemini_auth_extra_env() {
    let p = get_provider("gemini").unwrap();
    assert!(p
        .auth_extra_env
        .iter()
        .any(|(k, v)| *k == "GEMINI_FORCE_FILE_STORAGE" && *v == "true"));
}

#[test]
fn pi_is_acp_controller() {
    let p = get_provider("pi").unwrap();
    assert_eq!(p.controller_type, ControllerType::Acp);
    assert_eq!(p.controller_type_str(), "acp");
    assert_eq!(p.styled_output_format, "acp");
    // pi speaks no ACP itself (`pi --json` was never an option); the
    // pi-acp adapter does, and runs the pi package installed beside it.
    assert_eq!(p.cli_command, "pi-acp");
    assert!(p.launch_args.is_empty());
    assert_eq!(p.npm_package, "pi-acp");
    assert_eq!(
        p.npm_install_specs(p.pinned_version),
        vec!["pi-acp@0.0.36".to_string(), "@earendil-works/pi-coding-agent@1.10.0".to_string()]
    );
    // Everyone else installs just the one package.
    let claude = get_provider("claude").unwrap();
    assert_eq!(claude.npm_install_specs("2.1.321"), vec!["@anthropic-ai/claude-code@2.1.321".to_string()]);
    assert!(claude.companion_npm_packages().is_empty());
}

// Harness vs. model vendor decoupling: only claude has a verified,
// documented way to redirect its backend (ANTHROPIC_BASE_URL). Every
// other provider is explicit None rather than a guessed env var name.
#[test]
fn claude_declares_base_url_env_var() {
    let p = get_provider("claude").unwrap();
    assert_eq!(p.base_url_env_var, Some("ANTHROPIC_BASE_URL"));
}

#[test]
fn non_claude_providers_have_no_base_url_env_var() {
    for id in ["codex", "gemini", "pi", "copilot"] {
        let p = get_provider(id).unwrap();
        assert!(
            p.base_url_env_var.is_none(),
            "provider '{id}' should not declare base_url_env_var yet (unverified)"
        );
    }
}

// docs/specs/SPEC_PROVIDER_AWARE_STARTUP_INSTRUCTIONS_2026_08_24.md §2's
// per-provider table, pinned so a future edit can't silently drift from
// the researched/cited values.
#[test]
fn startup_instructions_filename_matches_researched_table() {
    let expected: &[(&str, Option<&str>)] = &[
        ("claude", Some("CLAUDE.md")),
        ("codex", Some("AGENTS.md")),
        ("gemini", Some("GEMINI.md")),
        ("copilot", Some("AGENTS.md")),
        ("pi", Some("AGENTS.md")),
    ];
    for (id, filename) in expected {
        let p = get_provider(id).unwrap_or_else(|| panic!("provider '{id}' not registered"));
        assert_eq!(
            p.startup_instructions_filename, *filename,
            "provider '{id}' startup_instructions_filename mismatch"
        );
    }
}

// docs/specs/SPEC_BLOCK_AMBIENT_HOME_DIR_IDENTITY_BINDING_2026_08_25.md.
// `paths_resolve_to_same_dir` takes the reference side pre-resolved
// (not `get_home_dir()` itself) specifically so these tests don't
// depend on the real $HOME/%USERPROFILE% — see its own doc comment.
mod ambient_home_dir_tests {
    use super::*;

    #[test]
    fn identical_existing_dirs_match_via_canonicalize() {
        let dir = tempfile::tempdir().unwrap();
        assert!(paths_resolve_to_same_dir(dir.path(), &dir.path().to_string_lossy()));
    }

    #[test]
    fn different_existing_dirs_do_not_match() {
        let a = tempfile::tempdir().unwrap();
        let b = tempfile::tempdir().unwrap();
        assert!(!paths_resolve_to_same_dir(a.path(), &b.path().to_string_lossy()));
    }

    #[test]
    fn nonexistent_paths_fall_back_to_lexical_comparison() {
        // Neither side exists on disk — canonicalize fails for both,
        // so this exercises the lexical fallback, not the
        // canonicalize branch. Confirms a not-yet-created ambient
        // path still gets caught (the whole point of the guard —
        // §7's "can't slip past by not existing at check time").
        let reference = std::path::Path::new("/tmp/agentmux-test-does-not-exist-ambient/.claude");
        assert!(paths_resolve_to_same_dir(reference, "/tmp/agentmux-test-does-not-exist-ambient/.claude"));
        assert!(!paths_resolve_to_same_dir(reference, "/tmp/agentmux-test-does-not-exist-ambient/.codex"));
    }

    #[test]
    fn lexical_fallback_ignores_trailing_slash() {
        let reference = std::path::Path::new("/tmp/agentmux-test-nonexistent/.claude");
        assert!(paths_resolve_to_same_dir(reference, "/tmp/agentmux-test-nonexistent/.claude/"));
    }

    // codex P2, PR #2802: case-folding must match the current platform's
    // default filesystem case-sensitivity, not be unconditional —
    // asserts whichever behavior is CORRECT for whatever OS actually
    // runs this test, so it's meaningful on both windows-latest and
    // ubuntu-latest CI legs.
    #[test]
    fn lexical_fallback_case_folding_matches_platform_default() {
        let reference = std::path::Path::new("/tmp/agentmux-test-nonexistent/.claude");
        let matches = paths_resolve_to_same_dir(reference, "/TMP/agentmux-test-nonexistent/.CLAUDE");
        if cfg!(target_os = "windows") || cfg!(target_os = "macos") {
            assert!(matches, "case-insensitive platforms must fold case in the lexical fallback");
        } else {
            assert!(!matches, "case-sensitive platforms must NOT fold case — a not-yet-created dir must not be conflated with a differently-cased one");
        }
    }

    // codex P1, PR #2802: without dot-segment collapsing, a binding
    // like `$HOME/.claude/.` compared unequal to `$HOME/.claude` under
    // plain string comparison whenever neither existed yet (the fresh-
    // machine case), bypassing the guard — Claude Code would then
    // create and use the literal ambient dir once launched.
    #[test]
    fn lexical_fallback_collapses_dot_and_dotdot_segments() {
        let reference = std::path::Path::new("/tmp/agentmux-test-nonexistent/.claude");
        assert!(paths_resolve_to_same_dir(reference, "/tmp/agentmux-test-nonexistent/.claude/."));
        assert!(paths_resolve_to_same_dir(
            reference,
            "/tmp/agentmux-test-nonexistent/sibling/../.claude",
        ));
        // A genuinely different directory reached via `..` must still
        // correctly NOT match — this isn't "ignore everything after a
        // dot-segment," it's real lexical normalization.
        assert!(!paths_resolve_to_same_dir(
            reference,
            "/tmp/agentmux-test-nonexistent/.claude/../.codex",
        ));
    }

    #[test]
    fn is_provider_ambient_home_dir_matches_the_real_configured_provider_home_suffix() {
        // Not asserting against the real $HOME (see module doc comment) —
        // just confirming the public wrapper joins get_home_dir() with
        // ".{auth_dir_name}" as documented, by checking the suffix
        // shape rather than an exact path.
        let claude = get_provider("claude").unwrap();
        assert_eq!(claude.auth_dir_name, "claude");
        // A dir that can't possibly be the real ambient home (this
        // process's actual $HOME/.claude) must never match.
        assert!(!is_provider_ambient_home_dir(claude, "/tmp/agentmux-test-definitely-not-ambient"));
    }
}

mod transcript_retention_tests {
    use super::*;

    fn seed(dir: &std::path::Path) -> bool {
        let claude = get_provider("claude").unwrap();
        seed_transcript_retention_if_missing(claude, &dir.to_string_lossy()).unwrap()
    }

    fn settings(dir: &std::path::Path) -> serde_json::Value {
        serde_json::from_str(&std::fs::read_to_string(dir.join("settings.json")).unwrap()).unwrap()
    }

    #[test]
    fn creates_settings_with_the_retention_when_missing() {
        let dir = tempfile::tempdir().unwrap();
        assert!(seed(dir.path()));
        assert_eq!(
            settings(dir.path())["cleanupPeriodDays"],
            serde_json::json!(CLAUDE_TRANSCRIPT_RETENTION_DAYS)
        );
    }

    #[test]
    fn adds_the_retention_and_keeps_existing_settings() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("settings.json"), r#"{"model":"opus","env":{"A":"1"}}"#).unwrap();
        assert!(seed(dir.path()));
        let s = settings(dir.path());
        assert_eq!(s["cleanupPeriodDays"], serde_json::json!(CLAUDE_TRANSCRIPT_RETENTION_DAYS));
        assert_eq!(s["model"], "opus");
        assert_eq!(s["env"]["A"], "1");
    }

    /// History is kept forever: the most Claude Code accepts, and not 0, which
    /// deletes a transcript when its session ends.
    #[test]
    fn the_retention_is_the_most_claude_code_accepts() {
        assert_eq!(CLAUDE_TRANSCRIPT_RETENTION_DAYS, 36_500);
    }

    /// Config dirs seeded when AgentMux used 180 days are raised, and nothing
    /// else in their settings changes.
    #[test]
    fn the_old_180_day_seed_is_raised() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("settings.json"), r#"{"model":"opus","cleanupPeriodDays":180}"#).unwrap();
        assert!(seed(dir.path()));
        let s = settings(dir.path());
        assert_eq!(s["cleanupPeriodDays"], serde_json::json!(CLAUDE_TRANSCRIPT_RETENTION_DAYS));
        assert_eq!(s["model"], "opus");
        assert!(!seed(dir.path()), "and once raised it is left alone");
    }

    /// An operator who set their own retention keeps it, shorter or longer.
    #[test]
    fn an_explicit_retention_is_left_alone() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("settings.json"), r#"{"cleanupPeriodDays":7}"#).unwrap();
        assert!(!seed(dir.path()));
        assert_eq!(settings(dir.path())["cleanupPeriodDays"], 7);
    }

    /// Rewriting a file we can't parse could destroy the operator's settings.
    #[test]
    fn an_unparseable_or_non_object_settings_file_is_never_rewritten() {
        for original in ["{ not json", "[1, 2]", ""] {
            let dir = tempfile::tempdir().unwrap();
            std::fs::write(dir.path().join("settings.json"), original).unwrap();
            assert!(!seed(dir.path()), "{original:?}");
            assert_eq!(std::fs::read_to_string(dir.path().join("settings.json")).unwrap(), original);
        }
    }

    #[test]
    fn is_idempotent() {
        let dir = tempfile::tempdir().unwrap();
        assert!(seed(dir.path()));
        let first = std::fs::read_to_string(dir.path().join("settings.json")).unwrap();
        assert!(!seed(dir.path()));
        assert_eq!(std::fs::read_to_string(dir.path().join("settings.json")).unwrap(), first);
    }

    #[test]
    fn other_providers_are_untouched() {
        let dir = tempfile::tempdir().unwrap();
        let codex = get_provider("codex").unwrap();
        assert!(!seed_transcript_retention_if_missing(codex, &dir.path().to_string_lossy()).unwrap());
        assert!(!dir.path().join("settings.json").exists());
    }

    #[test]
    fn a_blank_config_dir_is_rejected() {
        let claude = get_provider("claude").unwrap();
        assert!(seed_transcript_retention_if_missing(claude, "  ").is_err());
    }

    // The retention after the history migration: the idle limit + 30 days, behind `history:sessionfilesweep`.

    fn seed_days(dir: &std::path::Path, days: u32) -> bool {
        seed_transcript_retention(get_provider("claude").unwrap(), &dir.to_string_lossy(), days).unwrap()
    }

    fn days_in(dir: &std::path::Path) -> u64 {
        settings(dir)["cleanupPeriodDays"].as_u64().unwrap()
    }

    fn extra(pairs: &[(&str, serde_json::Value)]) -> std::collections::HashMap<String, serde_json::Value> {
        pairs.iter().map(|(k, v)| (k.to_string(), v.clone())).collect()
    }

    #[test]
    fn the_retention_stays_forever_until_the_history_is_proved() {
        assert_eq!(transcript_retention_days(&extra(&[]), false), 36_500, "the sweep is on by default, but nothing is proved yet");
        assert_eq!(transcript_retention_days(&extra(&[("agent:rawsessionidledays", serde_json::json!(3))]), false), 36_500);
        let off = extra(&[("history:sessionfilesweep", serde_json::json!(false))]);
        assert_eq!(transcript_retention_days(&off, true), 36_500, "a sweep turned off keeps the retention forever");
    }

    #[test]
    fn with_the_history_proved_the_retention_is_the_idle_limit_plus_30() {
        let on = |idle: Option<serde_json::Value>| {
            let mut e = extra(&[("history:sessionfilesweep", serde_json::json!(true))]);
            if let Some(v) = idle {
                e.insert("agent:rawsessionidledays".to_string(), v);
            }
            transcript_retention_days(&e, true)
        };
        assert_eq!(on(None), 37, "the default idle limit is 7");
        assert_eq!(on(Some(serde_json::json!(3))), 33);
        assert_eq!(on(Some(serde_json::json!(0))), 31, "the idle limit is at least 1");
        assert_eq!(on(Some(serde_json::json!(99))), 60, "and at most 30");
    }

    #[test]
    fn the_old_values_are_raised_to_the_new_one_and_a_persons_value_is_not() {
        for old in [180, 36_500] {
            let dir = tempfile::tempdir().unwrap();
            std::fs::write(dir.path().join("settings.json"), format!(r#"{{"cleanupPeriodDays":{old},"theme":"dark"}}"#)).unwrap();
            assert!(seed_days(dir.path(), 37), "{old} is AgentMux's own");
            assert_eq!(days_in(dir.path()), 37);
            assert_eq!(settings(dir.path())["theme"], "dark");
        }
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("settings.json"), r#"{"cleanupPeriodDays":90}"#).unwrap();
        assert!(!seed_days(dir.path(), 37));
        assert_eq!(days_in(dir.path()), 90);
    }

    #[test]
    fn a_value_agentmux_wrote_follows_the_idle_limit_and_goes_back_when_the_flag_is_off() {
        let dir = tempfile::tempdir().unwrap();
        assert!(seed_days(dir.path(), 37));
        assert!(!seed_days(dir.path(), 37), "nothing to do the second time");
        assert!(seed_days(dir.path(), 44), "the idle limit moved to 14");
        assert_eq!(days_in(dir.path()), 44);
        assert!(seed_days(dir.path(), 36_500), "the flag went off");
        assert_eq!(days_in(dir.path()), 36_500);
        assert!(!dir.path().join(".agentmux-seeded.json").exists(), "the record goes with the last value");
    }

    /// A file under `dir/projects`, last written `days` ago.
    fn session_file(dir: &std::path::Path, rel: &str, days: u64) -> std::path::PathBuf {
        let path = dir.join("projects").join(rel);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, "{}\n").unwrap();
        let written = std::time::SystemTime::now() - std::time::Duration::from_secs(days * 24 * 60 * 60);
        std::fs::OpenOptions::new().write(true).open(&path).unwrap().set_modified(written).unwrap();
        path
    }

    #[test]
    fn a_session_file_the_sweep_left_behind_keeps_the_retention_forever() {
        // Idle longer than the limit (37 - 30 = 7 days) and still there: nothing proved it, so it may be the only copy.
        for rel in ["p/old.jsonl", "p/old/subagents/agent-1.jsonl", "p/old/tool-results/r.txt"] {
            let dir = tempfile::tempdir().unwrap();
            session_file(dir.path(), "p/new.jsonl", 1);
            session_file(dir.path(), rel, 8);
            assert!(seed_days(dir.path(), 37), "{rel}");
            assert_eq!(days_in(dir.path()), 36_500, "{rel}");
        }
    }

    #[test]
    fn with_only_young_files_and_memory_the_retention_is_lowered_and_goes_back_up_when_one_is_left_behind() {
        let dir = tempfile::tempdir().unwrap();
        session_file(dir.path(), "p/new.jsonl", 6);
        session_file(dir.path(), "p/memory/MEMORY.md", 400);
        assert!(seed_days(dir.path(), 37));
        assert_eq!(days_in(dir.path()), 37);
        let left = session_file(dir.path(), "q/unattributed.jsonl", 90);
        assert!(seed_days(dir.path(), 37), "it goes back up at the next launch");
        assert_eq!(days_in(dir.path()), 36_500);
        std::fs::remove_file(left).unwrap();
        assert!(seed_days(dir.path(), 37));
        assert_eq!(days_in(dir.path()), 37);
    }

    #[test]
    fn a_persons_value_is_left_alone_whatever_the_folder_holds() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("settings.json"), r#"{"cleanupPeriodDays":90}"#).unwrap();
        session_file(dir.path(), "p/old.jsonl", 200);
        assert!(!seed_days(dir.path(), 37));
        assert_eq!(days_in(dir.path()), 90);
    }

    #[test]
    fn a_person_who_sets_the_value_agentmux_wrote_before_is_not_overwritten_once_the_record_is_gone() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("settings.json"), r#"{"cleanupPeriodDays":37}"#).unwrap();
        assert!(!seed_days(dir.path(), 44), "37 with no record is a choice");
        assert_eq!(days_in(dir.path()), 37);
    }

    #[test]
    fn the_retention_and_the_compact_window_keep_each_others_record() {
        let dir = tempfile::tempdir().unwrap();
        let claude = get_provider("claude").unwrap();
        assert!(seed_days(dir.path(), 37));
        assert!(seed_auto_compact_window(claude, &dir.path().to_string_lossy(), 600_000).unwrap());
        assert!(seed_days(dir.path(), 44), "the compact seed did not erase the retention record");
        assert!(seed_auto_compact_window(claude, &dir.path().to_string_lossy(), 400_000).unwrap(), "nor the other way round");
        assert_eq!(days_in(dir.path()), 44);
        assert_eq!(settings(dir.path())["autoCompactWindow"], 433_000);
        assert!(seed_auto_compact_window(claude, &dir.path().to_string_lossy(), 0).unwrap());
        assert!(seed_days(dir.path(), 51), "turning the window off kept the retention record");
    }
}

mod claude_md_placeholder_tests {
    use super::*;

    #[test]
    fn writes_the_placeholder_when_claude_md_is_missing() {
        let dir = tempfile::tempdir().unwrap();
        let claude = get_provider("claude").unwrap();
        let wrote = seed_claude_md_placeholder_if_missing(claude, &dir.path().to_string_lossy()).unwrap();
        assert!(wrote);
        let content = std::fs::read_to_string(dir.path().join("CLAUDE.md")).unwrap();
        assert!(content.contains("AgentMux: intentionally empty"));
    }

    #[test]
    fn creates_the_config_dir_first_if_it_does_not_exist_yet() {
        let base = tempfile::tempdir().unwrap();
        let not_yet_created = base.path().join("nested").join("claude");
        let claude = get_provider("claude").unwrap();
        let wrote =
            seed_claude_md_placeholder_if_missing(claude, &not_yet_created.to_string_lossy()).unwrap();
        assert!(wrote);
        assert!(not_yet_created.join("CLAUDE.md").exists());
    }

    #[test]
    fn never_overwrites_an_existing_claude_md() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("CLAUDE.md"), "real user content, do not touch").unwrap();
        let claude = get_provider("claude").unwrap();
        let wrote = seed_claude_md_placeholder_if_missing(claude, &dir.path().to_string_lossy()).unwrap();
        assert!(!wrote);
        let content = std::fs::read_to_string(dir.path().join("CLAUDE.md")).unwrap();
        assert_eq!(content, "real user content, do not touch");
    }

    #[test]
    fn no_ops_for_a_non_claude_provider_even_with_no_claude_md() {
        let dir = tempfile::tempdir().unwrap();
        let codex = get_provider("codex").unwrap();
        assert_eq!(codex.auth_dir_name, "codex");
        let wrote = seed_claude_md_placeholder_if_missing(codex, &dir.path().to_string_lossy()).unwrap();
        assert!(!wrote);
        assert!(!dir.path().join("CLAUDE.md").exists());
    }

    // Codex P2 on PR #2854: an empty config_dir would otherwise resolve
    // relative to the server process's own CWD instead of erroring.
    #[test]
    fn rejects_an_empty_config_dir() {
        let claude = get_provider("claude").unwrap();
        let err = seed_claude_md_placeholder_if_missing(claude, "").unwrap_err();
        assert_eq!(err.kind(), std::io::ErrorKind::InvalidInput);
        assert!(!std::path::Path::new("CLAUDE.md").exists(), "must not write into CWD");
    }

    #[test]
    fn rejects_a_whitespace_only_config_dir() {
        let claude = get_provider("claude").unwrap();
        let err = seed_claude_md_placeholder_if_missing(claude, "   ").unwrap_err();
        assert_eq!(err.kind(), std::io::ErrorKind::InvalidInput);
    }
}

mod prepare_provider_auth_dir_tests {
    use super::*;

    // The default spawn path (agent_open.rs) previously did
    // `create_dir_all` and the isolation seed as two separate,
    // independently-deletable statements, with no test covering the
    // seed call at all — removing that one line reopened the leak
    // silently. Fusing them means a caller cannot get a usable auth
    // dir without its isolation guarantees.
    #[test]
    fn creates_the_dir_and_seeds_the_claude_placeholder_together() {
        let base = tempfile::tempdir().unwrap();
        let dir = base.path().join("not").join("yet").join("there");
        let claude = get_provider("claude").unwrap();
        prepare_provider_auth_dir(claude, &dir.to_string_lossy()).unwrap();
        assert!(dir.is_dir(), "auth dir must be created");
        let content = std::fs::read_to_string(dir.join("CLAUDE.md")).unwrap();
        assert!(content.contains("AgentMux: intentionally empty"));
    }

    #[test]
    fn a_new_claude_dir_gets_the_transcript_retention() {
        let base = tempfile::tempdir().unwrap();
        let dir = base.path().join("fresh");
        let claude = get_provider("claude").unwrap();
        prepare_provider_auth_dir(claude, &dir.to_string_lossy()).unwrap();
        let settings: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(dir.join("settings.json")).unwrap()).unwrap();
        assert_eq!(settings["cleanupPeriodDays"], serde_json::json!(CLAUDE_TRANSCRIPT_RETENTION_DAYS));
    }

    #[test]
    fn creates_the_dir_without_a_claude_md_for_a_non_claude_provider() {
        let base = tempfile::tempdir().unwrap();
        let dir = base.path().join("codexhome");
        let codex = get_provider("codex").unwrap();
        prepare_provider_auth_dir(codex, &dir.to_string_lossy()).unwrap();
        assert!(dir.is_dir(), "auth dir must still be created");
        assert!(!dir.join("CLAUDE.md").exists(), "must not seed a foreign provider's dir");
        assert!(!dir.join("agents").exists(), "nor give it a Claude sub-agent definition");
    }

    #[test]
    fn a_claude_auth_dir_gets_the_managed_explore_agent() {
        let base = tempfile::tempdir().unwrap();
        let dir = base.path().join("claudehome");
        prepare_provider_auth_dir(get_provider("claude").unwrap(), &dir.to_string_lossy()).unwrap();
        let text = std::fs::read_to_string(dir.join("agents").join("Explore.md")).expect("Explore.md written");
        assert!(text.contains("name: Explore") && text.contains("model: haiku"), "{text}");
    }

    #[test]
    fn is_idempotent_and_never_clobbers_existing_content() {
        let base = tempfile::tempdir().unwrap();
        let dir = base.path().join("iso");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("CLAUDE.md"), "real user content").unwrap();
        let claude = get_provider("claude").unwrap();
        prepare_provider_auth_dir(claude, &dir.to_string_lossy()).unwrap();
        prepare_provider_auth_dir(claude, &dir.to_string_lossy()).unwrap();
        assert_eq!(
            std::fs::read_to_string(dir.join("CLAUDE.md")).unwrap(),
            "real user content",
        );
    }

    #[test]
    fn rejects_an_empty_auth_dir_instead_of_touching_the_cwd() {
        let claude = get_provider("claude").unwrap();
        let err = prepare_provider_auth_dir(claude, "   ").unwrap_err();
        assert_eq!(err.kind(), std::io::ErrorKind::InvalidInput);
    }
}

#[test]
fn muse_runs_its_msp_host_on_the_msp_controller() {
    let p = get_provider("muse").unwrap();
    assert_eq!(p.controller_type, ControllerType::Msp);
    assert_eq!(p.controller_type_str(), "msp");
    assert_eq!(p.styled_output_format, "msp");
    assert_eq!(p.launch_args, &["serve", "--trust-workspace"]);
}

#[test]
fn muse_resolves_to_the_binary_its_launcher_installed() {
    let dir = tempfile::tempdir().unwrap();
    let home = std::path::PathBuf::from("/h");
    if cfg!(windows) {
        // No .muse-version yet: nothing to run.
        assert!(super::muse_install_paths(Some(dir.path().to_path_buf()), None).is_empty());
        std::fs::write(dir.path().join(".muse-version"), "1.4.7-R6101.1\n").unwrap();
        assert_eq!(
            super::muse_install_paths(Some(dir.path().to_path_buf()), None),
            vec![dir.path().join("muse-bin-1.4.7-R6101.1.exe")]
        );
        // A version that would leave the directory is refused.
        std::fs::write(dir.path().join(".muse-version"), "../x").unwrap();
        assert!(super::muse_install_paths(Some(dir.path().to_path_buf()), None).is_empty());
    } else {
        assert_eq!(super::muse_install_paths(None, Some(home.clone())), vec![home.join(".local").join("bin").join("muse")]);
    }
}

#[test]
fn no_harness_is_a_terminal_tier_pane_now() {
    // Aider and Crush, the last two terminal-tier harnesses, were removed: every pane keeps its own view.
    for p in all_providers() {
        let mut meta = crate::backend::obj::MetaMapType::new();
        apply_terminal_pane_meta(p, &mut meta);
        assert!(meta.is_empty(), "{}", p.id);
    }
}

mod auto_compact_window_tests {
    use super::*;

    fn seed(dir: &std::path::Path, compact_at: u64) -> bool {
        seed_auto_compact_window(get_provider("claude").unwrap(), &dir.to_string_lossy(), compact_at).unwrap()
    }

    fn settings(dir: &std::path::Path) -> serde_json::Value {
        serde_json::from_str(&std::fs::read_to_string(dir.join("settings.json")).unwrap()).unwrap()
    }

    fn window(dir: &std::path::Path) -> Option<u64> {
        settings(dir).get("autoCompactWindow").and_then(|v| v.as_u64())
    }

    #[test]
    fn the_window_is_the_setting_plus_claude_codes_margin_within_its_range() {
        assert_eq!(auto_compact_window(600_000), Some(633_000));
        assert_eq!(auto_compact_window(DEFAULT_COMPACT_AT), Some(633_000));
        assert_eq!(auto_compact_window(10_000), Some(100_000), "the least Claude Code accepts");
        assert_eq!(auto_compact_window(2_000_000), Some(1_000_000), "the most");
        assert_eq!(auto_compact_window(0), None, "0 leaves Claude Code's own");
    }

    #[test]
    fn absent_is_written_with_the_other_settings_kept() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("settings.json"), r#"{"cleanupPeriodDays":36500}"#).unwrap();
        assert!(seed(dir.path(), 600_000));
        assert_eq!(window(dir.path()), Some(633_000));
        assert_eq!(settings(dir.path())["cleanupPeriodDays"], 36500);
        assert!(!seed(dir.path(), 600_000), "nothing to do the second time");
    }

    #[test]
    fn a_new_config_dir_gets_a_settings_file() {
        let dir = tempfile::tempdir().unwrap();
        assert!(seed(dir.path(), 400_000));
        assert_eq!(window(dir.path()), Some(433_000));
    }

    #[test]
    fn agentmuxs_own_value_follows_the_setting() {
        let dir = tempfile::tempdir().unwrap();
        assert!(seed(dir.path(), 600_000));
        assert!(seed(dir.path(), 400_000), "the sidecar says it's ours");
        assert_eq!(window(dir.path()), Some(433_000));
    }

    #[test]
    fn the_hand_applied_value_counts_as_agentmuxs_own() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("settings.json"), r#"{"autoCompactWindow":633000}"#).unwrap();
        assert!(seed(dir.path(), 500_000));
        assert_eq!(window(dir.path()), Some(533_000));
    }

    #[test]
    fn a_persons_own_value_is_left_alone() {
        for original in [r#"{"autoCompactWindow":800000}"#, r#"{"autoCompactWindow":"500k"}"#] {
            let dir = tempfile::tempdir().unwrap();
            std::fs::write(dir.path().join("settings.json"), original).unwrap();
            assert!(!seed(dir.path(), 400_000), "{original}");
            assert!(!seed(dir.path(), 0), "{original}");
            assert_eq!(std::fs::read_to_string(dir.path().join("settings.json")).unwrap(), original);
        }
        // AgentMux wrote 633,000 once; a person then changed it: theirs now.
        let dir = tempfile::tempdir().unwrap();
        assert!(seed(dir.path(), 600_000));
        std::fs::write(dir.path().join("settings.json"), r#"{"autoCompactWindow":900000}"#).unwrap();
        assert!(!seed(dir.path(), 400_000));
        assert_eq!(window(dir.path()), Some(900_000));
    }

    #[test]
    fn zero_removes_only_agentmuxs_own_value() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("settings.json"), r#"{"model":"opus"}"#).unwrap();
        assert!(seed(dir.path(), 600_000));
        assert!(seed(dir.path(), 0));
        assert_eq!(window(dir.path()), None);
        assert_eq!(settings(dir.path())["model"], "opus");
        assert!(!dir.path().join(".agentmux-seeded.json").exists());
        let empty = tempfile::tempdir().unwrap();
        assert!(!seed(empty.path(), 0));
        assert!(!empty.path().join("settings.json").exists(), "0 creates no file");
    }

    #[test]
    fn an_unparseable_file_or_another_provider_is_never_touched() {
        for original in ["{ not json", "[1, 2]"] {
            let dir = tempfile::tempdir().unwrap();
            std::fs::write(dir.path().join("settings.json"), original).unwrap();
            assert!(!seed(dir.path(), 600_000));
            assert_eq!(std::fs::read_to_string(dir.path().join("settings.json")).unwrap(), original);
        }
        let dir = tempfile::tempdir().unwrap();
        assert!(!seed_auto_compact_window(get_provider("codex").unwrap(), &dir.path().to_string_lossy(), 600_000).unwrap());
        assert!(!dir.path().join("settings.json").exists());
    }
}

/// The nine harnesses removed for the beta (Aider, Cline, Crush, Goose, Kilo, Kimi, MuxCode, OpenClaw, Qwen Code) are
/// not providers under any name, their agents are told one sentence, and nothing of them installs or is seeded.
#[test]
fn the_nine_removed_harnesses_are_not_providers_and_say_why() {
    let gone = ["aider", "cline", "crush", "goose", "kilo", "kimi", "muxcode", "openclaw", "qwen"];
    for id in gone {
        assert!(get_provider(id).is_none(), "{id}");
        let why = retired_reason(id).unwrap_or_else(|| panic!("{id} has no reason"));
        assert!(why.contains("no longer available") && why.contains("another harness") && why.contains("delete"), "{why}");
        assert!(known_install_paths(id).is_empty(), "{id}");
        assert!(crate::backend::cli_download::download_spec(id).is_none(), "{id}");
        assert!(!crate::backend::cli_download::is_managed_install(id), "{id}");
    }
    let seed = include_str!("../../../agent-seed.json");
    let ids: Vec<String> = serde_json::from_str::<serde_json::Value>(seed).unwrap()["agents"]
        .as_array()
        .unwrap()
        .iter()
        .map(|a| a["provider"].as_str().unwrap_or_default().to_string())
        .collect();
    for id in gone {
        assert!(!ids.iter().any(|p| p == id), "agent-seed.json still seeds {id}");
    }
    // Every harness that stays is offered, and none of them has a reason.
    for id in ["claude", "codex", "gemini", "grok", "muse", "copilot", "opencode", "dsh", "pi"] {
        assert!(get_provider(id).is_some() && retired_reason(id).is_none(), "{id}");
    }
}
