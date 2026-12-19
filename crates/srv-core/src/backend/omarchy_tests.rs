// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use super::*;
use std::fs;

/// A fake computer: `omarchy` is the install folder, `home` the person's home. `with_omarchy` makes the install folder.
fn computer(with_omarchy: bool, linux: bool) -> (tempfile::TempDir, Roots) {
    let dir = tempfile::tempdir().unwrap();
    let omarchy = dir.path().join("usr-share-omarchy");
    let home = dir.path().join("home");
    fs::create_dir_all(&home).unwrap();
    if with_omarchy {
        fs::create_dir_all(&omarchy).unwrap();
    }
    (dir, Roots { linux, omarchy, home })
}

fn write(path: &Path, text: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

fn usage(roots: &Roots, agent: &str, json: &str) {
    write(&roots.home.join(format!(".local/state/omarchy/agents/usage/{agent}.json")), json);
}

fn everything(_: &str) -> bool {
    true
}

#[test]
fn omarchy_is_the_install_folder_on_linux_only() {
    assert!(computer(true, true).1.is_omarchy());
    assert!(!computer(false, true).1.is_omarchy(), "Arch or Hyprland without Omarchy's folder is not Omarchy");
    assert!(!computer(true, false).1.is_omarchy(), "no other operating system is Omarchy, whatever folder exists");
}

#[test]
fn nothing_is_detected_or_read_off_omarchy() {
    for (with_omarchy, linux) in [(false, true), (true, false), (false, false)] {
        let (_dir, roots) = computer(with_omarchy, linux);
        write(&roots.home.join(".config/omarchy/defaults/agent"), "claude\n");
        write(&roots.home.join(".agents/AGENTS.md"), "Be kind.");
        write(&roots.home.join(".agents/skills/s/SKILL.md"), "---\nname: s\ndescription: d\n---\nbody");
        assert_eq!(detect(&roots, everything, everything), OmarchyDetectResult::default());
        assert_eq!(shared_instructions_block(&roots), None);
        assert!(shared_skills(&roots, "a").is_empty());
        let skills = with_shared_skills(&roots, Vec::new(), "a", true);
        assert!(skills.is_empty());
    }
}

#[test]
fn only_the_agents_agentmux_can_run_are_in_the_list() {
    let ids: Vec<&str> = OMARCHY_AGENTS.iter().map(|(id, _)| *id).collect();
    assert_eq!(ids, ["claude", "codex", "grok", "copilot", "pi", "opencode", "dsh", "muse", "hermes"]);
    for (id, provider) in OMARCHY_AGENTS {
        assert!(crate::backend::providers::get_provider(provider).is_some(), "{id} maps to a harness AgentMux has");
    }
    for not_runnable in ["agy", "openclaw", "cursor", "kilo", "devin", "amp", "local", "gemini"] {
        assert!(!ids.contains(&not_runnable), "{not_runnable} is not listed");
    }
}

#[test]
fn the_install_command_is_omarchys_own_and_only_where_omarchy_has_one() {
    let (_dir, roots) = computer(true, true);
    assert_eq!(install_command(&roots, "claude").as_deref(), Some("omarchy install ai cli claude"));
    for provider in ["pi", "hermes", "gemini"] {
        assert_eq!(install_command(&roots, provider), None, "{provider}");
    }
    let (_dir, elsewhere) = computer(false, true);
    assert_eq!(install_command(&elsewhere, "claude"), None);
}

#[test]
fn an_agent_is_listed_only_when_its_command_is_on_path() {
    let (_dir, roots) = computer(true, true);
    let found = detect(&roots, |id| id == "claude" || id == "dsh", everything);
    assert!(found.present);
    let ids: Vec<&str> = found.agents.iter().map(|a| a.id.as_str()).collect();
    assert_eq!(ids, ["claude", "dsh"]);
    assert_eq!(found.agents[1].provider_id, "dsh");
}

#[test]
fn omarchy_with_no_agent_installed_is_present_with_an_empty_list() {
    let (_dir, roots) = computer(true, true);
    let found = detect(&roots, |_| false, everything);
    assert!(found.present);
    assert!(found.agents.is_empty());
}

/// A pacman database with one empty folder per name.
fn pacman_with(names: &[&str]) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    for name in names {
        fs::create_dir_all(dir.path().join(name)).unwrap();
    }
    dir
}

#[test]
fn the_version_is_the_omarchy_package_folder_without_its_release() {
    assert_eq!(version_in(pacman_with(&["bash-5.3-1", "omarchy-4.6.0-1", "pacman-7.0-2"]).path()).as_deref(), Some("4.6.0"));
}

#[test]
fn the_edge_channel_package_is_read_and_wins() {
    let dir = pacman_with(&["omarchy-4.6.0-1", "omarchy-dev-4.7.0-r12-3"]);
    assert_eq!(version_in(dir.path()).as_deref(), Some("4.7.0-r12"));
}

#[test]
fn other_omarchy_packages_are_not_the_version() {
    let dir = pacman_with(&["omarchy-local-ai-0.3-1", "omarchy-pkgs-keyring-2026-1", "omarchy-fonts"]);
    assert_eq!(version_in(dir.path()), None);
}

#[test]
fn a_missing_database_or_an_odd_name_gives_no_version() {
    assert_eq!(version_in(Path::new("/no/such/pacman/db")), None);
    assert_eq!(version_in(pacman_with(&["omarchy-4.6.0 beta-1"]).path()), None, "a space is not in a version");
    assert_eq!(version_in(pacman_with(&["omarchy-"]).path()), None);
}

#[test]
fn the_default_agent_is_reported_even_when_agentmux_cannot_run_it() {
    let (_dir, roots) = computer(true, true);
    assert_eq!(detect(&roots, everything, everything).default_agent, None, "Omarchy ships with none chosen");
    write(&roots.home.join(".config/omarchy/defaults/agent"), "amp\n");
    let found = detect(&roots, everything, everything);
    assert_eq!(found.default_agent.as_deref(), Some("amp"), "named as Omarchy names it");
    assert!(found.agents.iter().all(|a| !a.is_default), "no listed agent is the default, so none is starred");
    write(&roots.home.join(".config/omarchy/defaults/agent"), "claude\n");
    let found = detect(&roots, everything, everything);
    assert_eq!(found.default_agent.as_deref(), Some("claude"));
    assert!(found.agents.iter().any(|a| a.id == "claude" && a.is_default));
}

#[test]
fn the_default_agent_is_starred_and_a_bad_file_stars_none() {
    let (_dir, roots) = computer(true, true);
    let default = roots.home.join(".config/omarchy/defaults/agent");
    assert_eq!(default_agent(&roots), None, "missing");
    write(&default, "");
    assert_eq!(default_agent(&roots), None, "empty");
    write(&default, "  codex \n");
    assert_eq!(default_agent(&roots).as_deref(), Some("codex"));
    let found = detect(&roots, everything, everything);
    let starred: Vec<&str> = found.agents.iter().filter(|a| a.is_default).map(|a| a.id.as_str()).collect();
    assert_eq!(starred, ["codex"]);
    write(&default, "../../etc/passwd");
    assert_eq!(default_agent(&roots), None, "only a plain word");
    write(&default, "agy");
    let found = detect(&roots, everything, everything);
    assert!(found.agents.iter().all(|a| !a.is_default), "a default AgentMux cannot run stars nothing");
}

#[test]
fn the_signed_in_badge_reads_only_ready_and_the_tier_label() {
    let (_dir, roots) = computer(true, true);
    usage(
        &roots,
        "claude",
        r#"{"ready":true,"tierLabel":"Max 5x","name":"Someone","token":"sk-secret","limits":{"five_hour":{"used":3}}}"#,
    );
    usage(&roots, "codex", r#"{"ready":false,"tierLabel":""}"#);
    let found = detect(&roots, everything, everything);
    let claude = found.agents.iter().find(|a| a.id == "claude").unwrap();
    assert!(claude.signed_in);
    assert_eq!(claude.tier_label.as_deref(), Some("Max 5x"));
    let codex = found.agents.iter().find(|a| a.id == "codex").unwrap();
    assert!(!codex.signed_in);
    assert_eq!(codex.tier_label, None);
    let grok = found.agents.iter().find(|a| a.id == "grok").unwrap();
    assert!(!grok.signed_in, "no record is not signed in");
    let wire = serde_json::to_string(&found).unwrap();
    assert!(!wire.contains("sk-secret") && !wire.contains("Someone"), "nothing else from the record leaves it: {wire}");
}

#[test]
fn a_broken_or_oversized_usage_record_is_not_signed_in() {
    let (_dir, roots) = computer(true, true);
    usage(&roots, "claude", "{not json");
    assert_eq!(sign_in(&roots, "claude"), SignIn::default());
    usage(&roots, "codex", &format!("{{\"ready\":true,\"pad\":\"{}\"}}", "x".repeat(300 * 1024)));
    assert_eq!(sign_in(&roots, "codex"), SignIn::default(), "cut at the cap, so it no longer parses");
    usage(&roots, "grok", "{\"ready\":\"yes\"}");
    assert!(!sign_in(&roots, "grok").ready, "ready must be a boolean");
}

#[test]
fn a_tier_label_is_cleaned_for_display() {
    let (_dir, roots) = computer(true, true);
    usage(&roots, "claude", &format!("{{\"ready\":true,\"tierLabel\":\"Pro\\u0007\\n{}\"}}", "y".repeat(100)));
    let label = sign_in(&roots, "claude").tier_label.unwrap();
    assert!(label.chars().count() <= MAX_LABEL_CHARS);
    assert!(label.starts_with("Pro") && !label.chars().any(char::is_control), "{label:?}");
}

#[test]
fn a_credential_file_is_never_opened() {
    let (_dir, roots) = computer(true, true);
    // Credential files that cannot be read as text would make any read of them fail loudly; the folder form proves none is opened.
    for path in [".claude/.credentials.json", ".codex/auth.json", ".grok/auth.json", ".pi/agent/auth.json"] {
        fs::create_dir_all(roots.home.join(path)).unwrap();
    }
    let found = detect(&roots, everything, everything);
    assert_eq!(found.agents.len(), OMARCHY_AGENTS.len());
    assert!(found.agents.iter().all(|a| !a.signed_in), "no sign-in comes from a credential file");
}

#[test]
fn shared_instructions_are_read_and_a_header_comment_alone_is_nothing() {
    let (_dir, roots) = computer(true, true);
    let file = roots.home.join(".agents/AGENTS.md");
    assert_eq!(shared_instructions_block(&roots), None, "missing");
    write(&file, "<!-- Written by omarchy-agent-instructions. Edit below. -->\n\n");
    assert_eq!(shared_instructions_block(&roots), None, "only Omarchy's header comment");
    write(&file, "<!-- header -->\nUse tabs.\n<!-- note -->\nAsk before deleting.");
    let block = shared_instructions_block(&roots).unwrap();
    assert!(block.starts_with("## Shared instructions on this computer (Omarchy)"));
    assert!(block.contains("Use tabs.") && block.contains("Ask before deleting."));
    assert!(!block.contains("header") && !block.contains("note -->"), "comments are dropped: {block}");
}

#[test]
fn long_shared_instructions_are_cut_not_skipped() {
    let (_dir, roots) = computer(true, true);
    write(&roots.home.join(".agents/AGENTS.md"), &"a".repeat(200 * 1024));
    let block = shared_instructions_block(&roots).unwrap();
    assert!(block.len() < 66 * 1024 + 500, "{}", block.len());
}

#[test]
fn an_unclosed_comment_hides_the_rest() {
    assert_eq!(strip_html_comments("keep <!-- gone"), "keep ");
    assert_eq!(strip_html_comments("a<!--x-->b<!--y-->c"), "abc");
}

#[test]
fn shared_skills_are_each_a_skill_md_and_nothing_else_is_read() {
    let (_dir, roots) = computer(true, true);
    let skills = roots.home.join(".agents/skills");
    write(&skills.join("omarchy/SKILL.md"), "---\nname: omarchy\ndescription: Work on the Omarchy desktop\n---\n\nUse the omarchy-* commands.\n");
    write(&skills.join("omarchy/references/big.md"), "reference file");
    write(&skills.join("no-frontmatter/SKILL.md"), "Just a body.");
    write(&skills.join("empty/SKILL.md"), "---\nname: empty\n---\n");
    write(&skills.join("no-skill-md/readme.txt"), "x");
    write(&skills.join(".hidden/SKILL.md"), "hidden");
    write(&skills.join("a-file-not-a-folder"), "x");
    let found = shared_skills(&roots, "agent-1");
    let names: Vec<&str> = found.iter().map(|s| s.name.as_str()).collect();
    assert_eq!(names, ["no-frontmatter", "omarchy"], "sorted by folder; the empty, hidden and non-skill entries are left out");
    let omarchy = &found[1];
    assert_eq!(omarchy.id, "omarchy:omarchy");
    assert_eq!(omarchy.agent_id, "agent-1");
    assert_eq!(omarchy.skill_type, SKILL_TYPE_AGENT_SKILL);
    assert_eq!(omarchy.description, "Work on the Omarchy desktop");
    assert!(omarchy.content.contains("omarchy-* commands") && !omarchy.content.contains("description:"));
}

#[test]
fn a_skill_that_is_a_link_to_another_folder_is_read_through_the_link() {
    #[cfg(unix)]
    {
        let (dir, roots) = computer(true, true);
        let real = dir.path().join("elsewhere/diagnose");
        write(&real.join("SKILL.md"), "---\nname: diagnose\ndescription: d\n---\nsteps");
        fs::create_dir_all(roots.home.join(".agents/skills")).unwrap();
        std::os::unix::fs::symlink(&real, roots.home.join(".agents/skills/diagnose")).unwrap();
        let found = shared_skills(&roots, "a");
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].content.trim(), "steps");
    }
}

#[test]
fn an_oversized_skill_is_left_out() {
    let (_dir, roots) = computer(true, true);
    write(&roots.home.join(".agents/skills/huge/SKILL.md"), &format!("---\nname: huge\n---\n{}", "z".repeat(300 * 1024)));
    assert!(shared_skills(&roots, "a").is_empty());
}

#[test]
fn shared_skills_join_a_host_agents_own_without_replacing_one_of_the_same_name() {
    let (_dir, roots) = computer(true, true);
    write(&roots.home.join(".agents/skills/review/SKILL.md"), "---\nname: Review\ndescription: shared\n---\nshared body");
    write(&roots.home.join(".agents/skills/extra/SKILL.md"), "---\nname: extra\ndescription: shared\n---\nextra body");
    let own = AgentSkill {
        id: "own".into(),
        agent_id: "a".into(),
        name: "review".into(),
        trigger: String::new(),
        skill_type: SKILL_TYPE_AGENT_SKILL.into(),
        description: "mine".into(),
        content: "my body".into(),
        created_at: 1,
    };
    let merged = with_shared_skills(&roots, vec![own.clone()], "a", true);
    let names: Vec<&str> = merged.iter().map(|s| s.name.as_str()).collect();
    assert_eq!(names, ["review", "extra"]);
    assert_eq!(merged[0].content, "my body", "the agent's own skill wins");
    let container = with_shared_skills(&roots, vec![own], "a", false);
    assert_eq!(container.len(), 1, "a container agent is given nothing from the host's home");
}

#[cfg(unix)]
fn account_command(roots: &Roots, name: &str, mode: u32) {
    use std::os::unix::fs::PermissionsExt;
    let path = roots.home.join(".local/state/omarchy/agent-accounts/bin").join(name);
    write(&path, "#!/bin/sh\nexec claude \"$@\"\n");
    fs::set_permissions(&path, fs::Permissions::from_mode(mode)).unwrap();
}

#[cfg(unix)]
#[test]
fn the_account_command_is_the_program_for_claude_codex_and_grok_when_omarchy_has_one() {
    let (_dir, roots) = computer(true, true);
    assert_eq!(account_dispatcher(&roots, "claude"), None, "no command yet: the CLI on PATH runs, the primary account");
    account_command(&roots, "claude", 0o755);
    account_command(&roots, "codex", 0o644);
    account_command(&roots, "pi", 0o755);
    assert_eq!(account_dispatcher(&roots, "claude"), Some(roots.home.join(".local/state/omarchy/agent-accounts/bin/claude")));
    assert_eq!(account_dispatcher(&roots, "codex"), None, "a file that cannot be run is not a program to start");
    assert_eq!(account_dispatcher(&roots, "pi"), None, "only the three harnesses Omarchy switches accounts for");
    assert_eq!(account_dispatcher(&roots, "../claude"), None);
}

#[cfg(unix)]
#[test]
fn the_account_command_is_never_used_off_omarchy() {
    let (_dir, roots) = computer(false, true);
    account_command(&roots, "claude", 0o755);
    assert_eq!(account_dispatcher(&roots, "claude"), None, "a leftover folder without Omarchy is not Omarchy's switcher");
    let (_dir, roots) = computer(true, false);
    account_command(&roots, "claude", 0o755);
    assert_eq!(account_dispatcher(&roots, "claude"), None);
}

#[test]
fn the_sign_in_stays_where_omarchy_keeps_it_for_exactly_the_three_harnesses_with_account_switching() {
    for harness in ["claude", "codex", "grok"] {
        assert!(signs_in_where_omarchy_does(harness), "{harness}");
    }
    for harness in ["pi", "opencode", "copilot", "dsh", "muse", "gemini", ""] {
        assert!(!signs_in_where_omarchy_does(harness), "{harness}");
    }
}

#[test]
fn an_agent_signs_in_at_home_only_on_omarchy_and_only_as_the_systems_copy() {
    use crate::backend::storage::agent_cli_source::AgentCliSource;
    let store = crate::backend::storage::store::Store::open_in_memory().unwrap();
    let (_dir, omarchy) = computer(true, true);
    assert!(!signs_in_at_home_on(&omarchy, &store, "a", "claude"), "AgentMux's own copy");
    store.agent_cli_source_set("a", AgentCliSource::System).unwrap();
    assert!(signs_in_at_home_on(&omarchy, &store, "a", "claude"));
    assert!(!signs_in_at_home_on(&omarchy, &store, "a", "pi"), "no account switching for Pi");
    for (with_omarchy, linux) in [(false, true), (true, false), (false, false)] {
        let (_dir, other) = computer(with_omarchy, linux);
        assert!(!signs_in_at_home_on(&other, &store, "a", "claude"), "omarchy={with_omarchy} linux={linux}");
    }
}
