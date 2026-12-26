// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use super::super::*;
use crate::backend::bundle_import as bi;
use crate::server::tests::test_state;

fn manifest(components: serde_json::Value) -> String {
    serde_json::to_string(&serde_json::json!({
        "$schema": "https://docs.agentmux.ai/schemas/armory-bundle/v0.1/bundle.schema.json",
        "name": "test-bundle",
        "version": "0.1.0",
        "description": "A test bundle",
        "components": components,
        "metadata": {},
    }))
    .unwrap()
}

fn entry(path: &str, content: &str) -> FileEntry {
    FileEntry { path: path.to_string(), content: content.to_string() }
}

fn skill_md(name: &str, description: &str, body: &str) -> String {
    crate::backend::agent_config::render_skill_md(name, description, body)
}

#[tokio::test]
async fn preview_returns_parsed_bundle_with_digest() {
    let state = test_state();
    let files = vec![
        entry("armory.json", &manifest(serde_json::json!({
            "instructions": ["instructions/AGENTS.md", "instructions/context/notes.md"],
            "skills": ["skills/deploy"],
        }))),
        entry("instructions/AGENTS.md", "Be concise."),
        entry("instructions/context/notes.md", "Extra context."),
        entry("skills/deploy/SKILL.md", &skill_md("deploy", "Runs the checklist", "1. Test\n2. Deploy")),
    ];
    let req = PreviewReq { file_path: None, zip_base64: None, files: Some(files) };
    let resp = bundle_import_preview_impl(&state.id_store, &state.identity_store, &state.mstore, req).await.unwrap();

    assert_eq!(resp.name, "test-bundle");
    assert_eq!(resp.instructions_preview, "Be concise.");
    assert_eq!(resp.context_files[0].id, 0);
    assert_eq!(resp.context_files[0].display_path, "notes.md");
    assert_eq!(resp.skills[0].source_dir, "skills/deploy");
    assert_eq!(resp.skills[0].slug, "deploy");
    assert_eq!(resp.skills[0].collision, "none");
    assert!(resp.content_digest.len() > 0);
    assert_eq!(resp.name_collision, false);
}

async fn preview_of(files: Vec<FileEntry>) -> crate::backend::rpc_types::BundleImportPreviewResponse {
    let state = test_state();
    let req = PreviewReq { file_path: None, zip_base64: None, files: Some(files) };
    bundle_import_preview_impl(&state.id_store, &state.identity_store, &state.mstore, req).await.unwrap()
}

/// A skill is text an agent is told to follow, so the preview carries it whole.
#[tokio::test]
async fn preview_shows_each_skills_full_text() {
    let resp = preview_of(vec![
        entry("armory.json", &manifest(serde_json::json!({ "skills": ["skills/deploy", "skills/lint"] }))),
        entry("skills/deploy/SKILL.md", &skill_md("deploy", "Runs the checklist", "1. Test\n2. Deploy")),
        entry("skills/lint/SKILL.md", &skill_md("lint", "Lints", "Run the linter.\nThen stop.")),
    ])
    .await;

    let by_dir = |dir: &str| resp.skills.iter().find(|s| s.source_dir == dir).unwrap();
    assert_eq!(by_dir("skills/deploy").content, "1. Test\n2. Deploy");
    assert_eq!(by_dir("skills/lint").content, "Run the linter.\nThen stop.");
    assert!(resp.skills.iter().all(|s| !s.content_truncated));
    assert_eq!(by_dir("skills/deploy").content_total_chars, "1. Test\n2. Deploy".chars().count());
}

/// A skill too long to show whole is cut and says so, with its real length, so
/// the person is never told the text they saw is all there is.
#[tokio::test]
async fn preview_flags_a_skill_it_could_not_show_whole() {
    use crate::backend::bundle_import_skill_text::MAX_SKILL_PREVIEW_CHARS;
    let long = "a".repeat(MAX_SKILL_PREVIEW_CHARS + 123);
    let resp = preview_of(vec![
        entry("armory.json", &manifest(serde_json::json!({ "skills": ["skills/long"] }))),
        entry("skills/long/SKILL.md", &skill_md("long", "d", &long)),
    ])
    .await;

    let s = &resp.skills[0];
    assert!(s.content_truncated);
    assert_eq!(s.content.chars().count(), MAX_SKILL_PREVIEW_CHARS);
    assert_eq!(s.content_total_chars, MAX_SKILL_PREVIEW_CHARS + 123);
}

/// The text the preview showed is the text the commit writes, and an imported
/// skill reaches only agents on the bundle it was imported into: another
/// agent's skills do not include it.
#[tokio::test]
async fn an_imported_skill_is_what_was_previewed_and_reaches_only_its_bundles_agents() {
    use crate::backend::storage::agents::test_agent_def;
    let state = test_state();
    let files = vec![
        entry("armory.json", &manifest(serde_json::json!({ "skills": ["skills/deploy"] }))),
        entry("skills/deploy/SKILL.md", &skill_md("deploy", "Runs the checklist", "1. Test\n2. Deploy")),
    ];
    let preview = bundle_import_preview_impl(
        &state.id_store,
        &state.identity_store,
        &state.mstore,
        PreviewReq { file_path: None, zip_base64: None, files: Some(files.clone()) },
    )
    .await
    .unwrap();
    let digest = preview.content_digest.clone();

    let req = CommitReq {
        include_widgets: vec![],
        file_path: None,
        zip_base64: None,
        files: Some(files),
        expected_content_digest: digest,
        bundle_name: None,
        include_instructions: false,
        include_context_files: vec![],
        include_skills: vec![SkillSelection { source_dir: "skills/deploy".to_string(), import_as: None }],
    };
    let done = bundle_import_commit_impl(&state.id_store, &state.identity_store, &state.mstore, &state.broker, req).await.unwrap();
    let skill = state.identity_store.skill_get(&done.imported_skill_ids[0]).unwrap().unwrap();
    assert_eq!(skill.content, preview.skills[0].content, "what was shown is what was written");

    let agent_on = |id: &str, bundle: &str| {
        let mut def = test_agent_def(id, id, "claude", "host", 1, "");
        state.mstore.agent_def_insert(&mut def).unwrap();
        state.mstore.agent_bundles_set(id, &[bundle.to_string()]).unwrap();
    };
    let other: crate::backend::storage::bundles::Bundle = serde_json::from_value(serde_json::json!({
        "id": "other-bundle", "name": "Other", "mcp_servers": "[]", "skills": "[]",
    }))
    .unwrap();
    state.id_store.bundle_upsert(&other).unwrap();
    agent_on("agent-in-bundle", &done.bundle_id);
    agent_on("agent-elsewhere", "other-bundle");
    let names = |agent: &str| -> Vec<String> {
        state.mstore.effective_skills(&state.identity_store, &state.id_store, agent).into_iter().map(|s| s.name).collect()
    };
    assert!(names("agent-in-bundle").contains(&"deploy".to_string()), "{:?}", names("agent-in-bundle"));
    assert!(!names("agent-elsewhere").contains(&"deploy".to_string()), "{:?}", names("agent-elsewhere"));
}

#[tokio::test]
async fn preview_flags_name_conflict_against_existing_global_skill() {
    let state = test_state();
    // Seed an existing global skill named "deploy".
    state
        .identity_store
        .skill_upsert_unique_global(&crate::backend::storage::Skill {
            id: "existing-1".to_string(),
            name: "deploy".to_string(),
            trigger: "deploy".to_string(),
            skill_type: crate::backend::agent_config::SKILL_TYPE_AGENT_SKILL.to_string(),
            description: "pre-existing".to_string(),
            content: "pre-existing body".to_string(),
            is_global: true,
            created_at: 0,
            updated_at: 0,
        })
        .unwrap();

    let files = vec![
        entry("armory.json", &manifest(serde_json::json!({ "skills": ["skills/deploy"] }))),
        entry("skills/deploy/SKILL.md", &skill_md("deploy", "d", "body")),
    ];
    let req = PreviewReq { file_path: None, zip_base64: None, files: Some(files) };
    let resp = bundle_import_preview_impl(&state.id_store, &state.identity_store, &state.mstore, req).await.unwrap();
    assert_eq!(resp.skills[0].collision, "name_conflict");
}

#[tokio::test]
async fn preview_flags_duplicate_in_bundle_when_two_parsed_skills_share_a_slug() {
    // Phase 3 spec §3.1, codex P1 round 2: two skills within the same
    // bundle sharing a slug that ISN'T yet global must both be flagged,
    // not silently passed as "none".
    let state = test_state();
    let files = vec![
        entry("armory.json", &manifest(serde_json::json!({
            "skills": ["skills/code-review-v2", "skills/code-review-old"],
        }))),
        entry("skills/code-review-v2/SKILL.md", &skill_md("code-review", "new", "body-new")),
        entry("skills/code-review-old/SKILL.md", &skill_md("code-review", "old", "body-old")),
    ];
    let req = PreviewReq { file_path: None, zip_base64: None, files: Some(files) };
    let resp = bundle_import_preview_impl(&state.id_store, &state.identity_store, &state.mstore, req).await.unwrap();
    let skills = resp.skills;
    assert_eq!(skills.len(), 2);
    assert!(skills.iter().all(|s| s.collision == "duplicate_in_bundle"));
}

#[tokio::test]
async fn commit_rejects_on_digest_mismatch_and_writes_nothing() {
    let state = test_state();
    let files = vec![entry("armory.json", &manifest(serde_json::json!({})))];
    let req = CommitReq {
        include_widgets: vec![],
        file_path: None,
        zip_base64: None,
        files: Some(files),
        expected_content_digest: "not-the-real-digest".to_string(),
        bundle_name: None,
        include_instructions: false,
        include_context_files: vec![],
        include_skills: vec![],
    };
    let err = bundle_import_commit_impl(&state.id_store, &state.identity_store, &state.mstore, &state.broker, req)
        .await
        .unwrap_err();
    assert!(err.contains("digest mismatch"));
    assert!(state.id_store.bundle_list().unwrap().iter().all(|b| b.name != "test-bundle"));
}

#[tokio::test]
async fn commit_applies_bundle_name_override_not_parsed_name() {
    // codex P2, PR #2381 round 11: bundle_name must actually be
    // substituted for Bundle.name, never silently ignored.
    let state = test_state();
    let files = vec![entry("armory.json", &manifest(serde_json::json!({})))];
    let digest = bi::content_digest_files(&files.iter().map(|f| bi::BundleImportFile { path: f.path.clone(), content: f.content.clone() }).collect::<Vec<_>>());
    let req = CommitReq {
        include_widgets: vec![],
        file_path: None,
        zip_base64: None,
        files: Some(files),
        expected_content_digest: digest,
        bundle_name: Some("Renamed Bundle".to_string()),
        include_instructions: false,
        include_context_files: vec![],
        include_skills: vec![],
    };
    let resp = bundle_import_commit_impl(&state.id_store, &state.identity_store, &state.mstore, &state.broker, req).await.unwrap();
    let bundle_id = resp.bundle_id;
    let saved = state.id_store.bundle_get(&bundle_id).unwrap().unwrap();
    assert_eq!(saved.name, "Renamed Bundle");
}

#[tokio::test]
async fn commit_bounds_an_oversized_bundle_name_override() {
    // reagentx P2, PR #2382 round 3: unlike parsed.name (bounded at
    // parse time), req.bundle_name had no length cap of its own before
    // being used verbatim as Bundle.name.
    let state = test_state();
    let files = vec![entry("armory.json", &manifest(serde_json::json!({})))];
    let digest = bi::content_digest_files(&files.iter().map(|f| bi::BundleImportFile { path: f.path.clone(), content: f.content.clone() }).collect::<Vec<_>>());
    let oversized_name = "n".repeat(bi::MAX_BUNDLE_NAME_CHARS + 500);
    let req = CommitReq {
        include_widgets: vec![],
        file_path: None,
        zip_base64: None,
        files: Some(files),
        expected_content_digest: digest,
        bundle_name: Some(oversized_name),
        include_instructions: false,
        include_context_files: vec![],
        include_skills: vec![],
    };
    let resp = bundle_import_commit_impl(&state.id_store, &state.identity_store, &state.mstore, &state.broker, req).await.unwrap();
    let bundle_id = resp.bundle_id;
    let saved = state.id_store.bundle_get(&bundle_id).unwrap().unwrap();
    assert_eq!(saved.name.chars().count(), bi::MAX_BUNDLE_NAME_CHARS);
}

#[tokio::test]
async fn commit_dedupes_repeated_source_dirs_in_include_skills_first_occurrence_wins() {
    // reagentx P1, PR #2382 round 3: a client repeating the same
    // source_dir with a different import_as each time must not drive
    // one Store write per repetition.
    let state = test_state();
    let files = vec![
        entry("armory.json", &manifest(serde_json::json!({ "skills": ["skills/deploy"] }))),
        entry("skills/deploy/SKILL.md", &skill_md("deploy", "d", "body")),
    ];
    let bi_files: Vec<bi::BundleImportFile> =
        files.iter().map(|f| bi::BundleImportFile { path: f.path.clone(), content: f.content.clone() }).collect();
    let digest = bi::content_digest_files(&bi_files);
    let include_skills: Vec<SkillSelection> = (0..50)
        .map(|i| SkillSelection { source_dir: "skills/deploy".to_string(), import_as: Some(format!("deploy-{i}")) })
        .collect();
    let req = CommitReq {
        include_widgets: vec![],
        file_path: None,
        zip_base64: None,
        files: Some(files),
        expected_content_digest: digest,
        bundle_name: None,
        include_instructions: false,
        include_context_files: vec![],
        include_skills,
    };
    let resp = bundle_import_commit_impl(&state.id_store, &state.identity_store, &state.mstore, &state.broker, req).await.unwrap();
    let imported = resp.imported_skill_ids;
    assert_eq!(imported.len(), 1, "expected only the first occurrence of the repeated source_dir to be written");
    let saved_skill = state.identity_store.skill_get(&imported[0]).unwrap().unwrap();
    assert_eq!(saved_skill.name, "deploy-0");
}

#[tokio::test]
async fn commit_caps_include_skills_at_max_imported_skills() {
    // reagentx P1, PR #2382 round 3: an include_skills array longer
    // than MAX_IMPORTED_SKILLS must not drive more than that many
    // skill_upsert_unique_global write attempts. Distinct-but-bogus
    // source_dirs (each a cheap no-op "continue") occupy the first
    // MAX_IMPORTED_SKILLS positions; three genuinely resolvable
    // selections are placed AFTER that boundary. If the cap truncates
    // the selection list itself (not just deduping), those three are
    // silently dropped -- proving the cap applies before resolution,
    // not just as an incidental side effect of the dedup fix.
    let state = test_state();
    let files = vec![
        entry("armory.json", &manifest(serde_json::json!({
            "skills": ["skills/a", "skills/b", "skills/c"],
        }))),
        entry("skills/a/SKILL.md", &skill_md("a", "d", "body")),
        entry("skills/b/SKILL.md", &skill_md("b", "d", "body")),
        entry("skills/c/SKILL.md", &skill_md("c", "d", "body")),
    ];
    let bi_files: Vec<bi::BundleImportFile> =
        files.iter().map(|f| bi::BundleImportFile { path: f.path.clone(), content: f.content.clone() }).collect();
    let digest = bi::content_digest_files(&bi_files);

    let mut include_skills: Vec<SkillSelection> = (0..bi::MAX_IMPORTED_SKILLS)
        .map(|i| SkillSelection { source_dir: format!("skills/nonexistent-{i}"), import_as: None })
        .collect();
    include_skills.push(SkillSelection { source_dir: "skills/a".to_string(), import_as: None });
    include_skills.push(SkillSelection { source_dir: "skills/b".to_string(), import_as: None });
    include_skills.push(SkillSelection { source_dir: "skills/c".to_string(), import_as: None });

    let req = CommitReq {
        include_widgets: vec![],
        file_path: None,
        zip_base64: None,
        files: Some(files),
        expected_content_digest: digest,
        bundle_name: None,
        include_instructions: false,
        include_context_files: vec![],
        include_skills,
    };
    let resp = bundle_import_commit_impl(&state.id_store, &state.identity_store, &state.mstore, &state.broker, req).await.unwrap();
    assert!(
        resp.imported_skill_ids.is_empty(),
        "the three real selections beyond the MAX_IMPORTED_SKILLS boundary must be dropped by the cap, not imported"
    );
}

#[tokio::test]
async fn commit_selects_context_files_by_id_not_display_path() {
    let state = test_state();
    let files = vec![
        entry("armory.json", &manifest(serde_json::json!({
            "instructions": ["instructions/context/a.md", "instructions/context/b.md"],
        }))),
        entry("instructions/context/a.md", "content A"),
        entry("instructions/context/b.md", "content B"),
    ];
    let bi_files: Vec<bi::BundleImportFile> =
        files.iter().map(|f| bi::BundleImportFile { path: f.path.clone(), content: f.content.clone() }).collect();
    let digest = bi::content_digest_files(&bi_files);
    // Only select id 1 (b.md) -- verify a.md (id 0) is excluded. (comment-hygiene: allow)
    let req = CommitReq {
        include_widgets: vec![],
        file_path: None,
        zip_base64: None,
        files: Some(files),
        expected_content_digest: digest,
        bundle_name: None,
        include_instructions: false,
        include_context_files: vec![1],
        include_skills: vec![],
    };
    let resp = bundle_import_commit_impl(&state.id_store, &state.identity_store, &state.mstore, &state.broker, req).await.unwrap();
    let bundle_id = resp.bundle_id;
    let saved = state.id_store.bundle_get(&bundle_id).unwrap().unwrap();
    assert!(saved.context_files.contains("content B"));
    assert!(!saved.context_files.contains("content A"));
}

#[tokio::test]
async fn commit_skips_colliding_skill_left_with_an_empty_rename() {
    // §4.1 point 4: never silently sent through under its original,
    // known-conflicting slug.
    let state = test_state();
    state
        .identity_store
        .skill_upsert_unique_global(&crate::backend::storage::Skill {
            id: "existing-1".to_string(),
            name: "deploy".to_string(),
            trigger: "deploy".to_string(),
            skill_type: crate::backend::agent_config::SKILL_TYPE_AGENT_SKILL.to_string(),
            description: "pre-existing".to_string(),
            content: "pre-existing body".to_string(),
            is_global: true,
            created_at: 0,
            updated_at: 0,
        })
        .unwrap();

    let files = vec![
        entry("armory.json", &manifest(serde_json::json!({ "skills": ["skills/deploy"] }))),
        entry("skills/deploy/SKILL.md", &skill_md("deploy", "d", "body")),
    ];
    let bi_files: Vec<bi::BundleImportFile> =
        files.iter().map(|f| bi::BundleImportFile { path: f.path.clone(), content: f.content.clone() }).collect();
    let digest = bi::content_digest_files(&bi_files);
    let req = CommitReq {
        include_widgets: vec![],
        file_path: None,
        zip_base64: None,
        files: Some(files),
        expected_content_digest: digest,
        bundle_name: None,
        include_instructions: false,
        include_context_files: vec![],
        include_skills: vec![SkillSelection { source_dir: "skills/deploy".to_string(), import_as: None }],
    };
    let resp = bundle_import_commit_impl(&state.id_store, &state.identity_store, &state.mstore, &state.broker, req).await.unwrap();
    assert!(resp.imported_skill_ids.is_empty());
    assert_eq!(resp.skipped_skills[0], "deploy");
}

#[tokio::test]
async fn commit_imports_colliding_skill_under_a_non_empty_rename() {
    let state = test_state();
    state
        .identity_store
        .skill_upsert_unique_global(&crate::backend::storage::Skill {
            id: "existing-1".to_string(),
            name: "deploy".to_string(),
            trigger: "deploy".to_string(),
            skill_type: crate::backend::agent_config::SKILL_TYPE_AGENT_SKILL.to_string(),
            description: "pre-existing".to_string(),
            content: "pre-existing body".to_string(),
            is_global: true,
            created_at: 0,
            updated_at: 0,
        })
        .unwrap();

    let files = vec![
        entry("armory.json", &manifest(serde_json::json!({ "skills": ["skills/deploy"] }))),
        entry("skills/deploy/SKILL.md", &skill_md("deploy", "d", "body")),
    ];
    let bi_files: Vec<bi::BundleImportFile> =
        files.iter().map(|f| bi::BundleImportFile { path: f.path.clone(), content: f.content.clone() }).collect();
    let digest = bi::content_digest_files(&bi_files);
    let req = CommitReq {
        include_widgets: vec![],
        file_path: None,
        zip_base64: None,
        files: Some(files),
        expected_content_digest: digest,
        bundle_name: None,
        include_instructions: false,
        include_context_files: vec![],
        include_skills: vec![SkillSelection {
            source_dir: "skills/deploy".to_string(),
            import_as: Some("deploy-team-x".to_string()),
        }],
    };
    let resp = bundle_import_commit_impl(&state.id_store, &state.identity_store, &state.mstore, &state.broker, req).await.unwrap();
    assert_eq!(resp.imported_skill_ids.len(), 1);
    let imported_id = &resp.imported_skill_ids[0];
    let saved_skill = state.identity_store.skill_get(&imported_id).unwrap().unwrap();
    assert_eq!(saved_skill.name, "deploy-team-x");
}

#[tokio::test]
async fn commit_bounds_an_oversized_import_as_in_the_already_exists_warning() {
    // codex P2, PR #2382 round 2: effective_slug (from caller-supplied
    // import_as) has no length bound before reaching the "already
    // exists" warning push -- unlike a parsed skill.slug, which is at
    // least implicitly bounded by the per-entry decompression cap.
    // StoreError::Other's own message text ALSO embeds the identical
    // unbounded value a second time.
    let state = test_state();
    let oversized_name = "n".repeat(bi::MAX_DISPLAY_FIELD_CHARS + 500);
    state
        .identity_store
        .skill_upsert_unique_global(&crate::backend::storage::Skill {
            id: "existing-1".to_string(),
            name: "deploy".to_string(),
            trigger: "deploy".to_string(),
            skill_type: crate::backend::agent_config::SKILL_TYPE_AGENT_SKILL.to_string(),
            description: "pre-existing".to_string(),
            content: "pre-existing body".to_string(),
            is_global: true,
            created_at: 0,
            updated_at: 0,
        })
        .unwrap();
    state
        .identity_store
        .skill_upsert_unique_global(&crate::backend::storage::Skill {
            id: "existing-2".to_string(),
            name: oversized_name.clone(),
            trigger: oversized_name.clone(),
            skill_type: crate::backend::agent_config::SKILL_TYPE_AGENT_SKILL.to_string(),
            description: "pre-existing".to_string(),
            content: "pre-existing body".to_string(),
            is_global: true,
            created_at: 0,
            updated_at: 0,
        })
        .unwrap();

    let files = vec![
        entry("armory.json", &manifest(serde_json::json!({ "skills": ["skills/deploy"] }))),
        entry("skills/deploy/SKILL.md", &skill_md("deploy", "d", "body")),
    ];
    let bi_files: Vec<bi::BundleImportFile> =
        files.iter().map(|f| bi::BundleImportFile { path: f.path.clone(), content: f.content.clone() }).collect();
    let digest = bi::content_digest_files(&bi_files);
    let req = CommitReq {
        include_widgets: vec![],
        file_path: None,
        zip_base64: None,
        files: Some(files),
        expected_content_digest: digest,
        bundle_name: None,
        include_instructions: false,
        include_context_files: vec![],
        include_skills: vec![SkillSelection {
            source_dir: "skills/deploy".to_string(),
            import_as: Some(oversized_name),
        }],
    };
    let resp = bundle_import_commit_impl(&state.id_store, &state.identity_store, &state.mstore, &state.broker, req).await.unwrap();
    assert!(resp.imported_skill_ids.is_empty());
    let warnings = resp.warnings;
    assert!(!warnings.is_empty(), "expected an already-exists warning");
    for w in warnings {
        let s = w.as_str();
        assert!(
            s.chars().count() <= bi::MAX_DISPLAY_FIELD_CHARS + 3 + 40,
            "warning not bounded ({} chars): {s:?}",
            s.chars().count()
        );
    }
    let skipped = &resp.skipped_skills[0];
    assert!(skipped.chars().count() <= bi::MAX_DISPLAY_FIELD_CHARS + 3);
}

// A bundle carries no MCP servers: an archive's are named in a warning,
// never stored (SPEC_BUNDLE_CONTENTS_MEMORY_NOT_MCP_2026_10_07.md §3.1).
#[tokio::test]
async fn commit_imports_no_mcp_servers_and_names_them_in_a_warning() {
    let state = test_state();
    let files = vec![
        entry(
            "armory.json",
            &manifest(serde_json::json!({ "mcpServers": ["mcp/github.server.json", "mcp/other.server.json"] })),
        ),
        entry("mcp/github.server.json", r#"{"name":"github","command":"npx","args":["-y","gh-mcp"]}"#),
        entry("mcp/other.server.json", r#"{"command":"other"}"#),
    ];
    let bi_files: Vec<bi::BundleImportFile> =
        files.iter().map(|f| bi::BundleImportFile { path: f.path.clone(), content: f.content.clone() }).collect();
    let digest = bi::content_digest_files(&bi_files);
    let req = CommitReq {
        include_widgets: vec![],
        file_path: None,
        zip_base64: None,
        files: Some(files),
        expected_content_digest: digest,
        bundle_name: None,
        include_instructions: false,
        include_context_files: vec![],
        include_skills: vec![],
    };
    let resp = bundle_import_commit_impl(&state.id_store, &state.identity_store, &state.mstore, &state.broker, req).await.unwrap();
    let saved = state.id_store.bundle_get(&resp.bundle_id).unwrap().unwrap();
    assert_eq!(saved.mcp_servers, "[]");
    let refs: i64 = state
        .mstore
        .conn()
        .lock()
        .unwrap()
        .query_row("SELECT COUNT(*) FROM db_bundle_mcp_ref", [], |r| r.get(0))
        .unwrap();
    assert_eq!(refs, 0);
    assert!(
        resp.warnings.iter().any(|w| w
            == "mcpServers: not imported (github, mcp/other.server.json). Bundles don't carry MCP servers; add them in Connectors"),
        "{:?}",
        resp.warnings
    );
}

#[tokio::test]
async fn read_abf_file_path_rejects_a_missing_path() {
    let err = read_abf_file_path("C:\\definitely\\not\\a\\real\\path.abf").unwrap_err();
    assert!(err.contains("failed to open") || err.contains("failed to stat"));
}

#[tokio::test]
async fn read_abf_file_path_rejects_a_directory() {
    let dir = std::env::temp_dir();
    let err = read_abf_file_path(dir.to_str().unwrap()).unwrap_err();
    assert!(err.contains("not a regular file") || err.contains("failed to open"));
}

#[tokio::test]
async fn read_abf_file_path_reads_a_small_file_correctly() {
    let path = std::env::temp_dir().join(format!("abf-test-{}.bin", std::process::id()));
    std::fs::write(&path, b"hello abf").unwrap();
    let result = read_abf_file_path(path.to_str().unwrap());
    std::fs::remove_file(&path).ok();
    assert_eq!(result.unwrap(), b"hello abf".to_vec());
}

#[tokio::test]
async fn read_abf_file_path_rejects_a_file_over_the_size_cap_via_sparse_file() {
    // Verified via a sparse/pre-allocated file (metadata-based rejection,
    // before any read) rather than actually writing 100MB+ to disk.
    let path = std::env::temp_dir().join(format!("abf-test-oversized-{}.bin", std::process::id()));
    {
        let file = std::fs::File::create(&path).unwrap();
        file.set_len(MAX_ABF_FILE_WITH_HISTORY_BYTES + 1).unwrap();
    }
    let result = read_abf_file_path(path.to_str().unwrap());
    std::fs::remove_file(&path).ok();
    let err = result.unwrap_err();
    assert!(err.contains("exceeds the limit"), "expected a size-limit error, got: {err}");
}

/// An agent exported with a long history is a file over the size an import reads whole: it is read without the
/// conversations (#51445).
#[tokio::test]
async fn read_abf_file_path_reads_a_file_that_is_large_only_for_its_conversations() {
    use std::io::Write;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("agent.abf");
    let stored = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    let mut out = zip::ZipWriter::new(std::fs::File::create(&path).unwrap());
    out.start_file("agent/bundle.json", stored).unwrap();
    out.write_all(b"{}").unwrap();
    out.start_file("agent/history/long.jsonl", stored).unwrap();
    let block = vec![b'x'; 1024 * 1024];
    for _ in 0..=MAX_ABF_FILE_SIZE_BYTES / block.len() as u64 {
        out.write_all(&block).unwrap();
    }
    out.finish().unwrap();
    assert!(std::fs::metadata(&path).unwrap().len() > MAX_ABF_FILE_SIZE_BYTES);

    let raw = read_abf_file_path(path.to_str().unwrap()).unwrap();
    let (files, warnings) = bi::unzip_bundle_import(&raw).unwrap();
    assert_eq!(files.iter().map(|f| f.path.as_str()).collect::<Vec<_>>(), ["bundle.json"]);
    assert!(warnings[0].starts_with("history: 1 conversation(s)"), "{warnings:?}");
}

#[cfg(unix)]
#[tokio::test]
async fn read_abf_file_path_rejects_a_symlink() {
    let target = std::env::temp_dir().join(format!("abf-symlink-target-{}.bin", std::process::id()));
    let link = std::env::temp_dir().join(format!("abf-symlink-{}.bin", std::process::id()));
    std::fs::write(&target, b"real content").unwrap();
    std::os::unix::fs::symlink(&target, &link).unwrap();
    let result = read_abf_file_path(link.to_str().unwrap());
    std::fs::remove_file(&target).ok();
    std::fs::remove_file(&link).ok();
    assert!(result.is_err(), "opening a symlink via file_path must fail, not silently follow it");
}

#[test]
fn bound_warnings_for_response_caps_the_combined_list() {
    let many: Vec<String> = (0..500).map(|i| format!("warning {i}")).collect();
    let (bounded, truncated) = bound_warnings_for_response(many);
    assert!(truncated);
    assert!(bounded.len() <= 201);
    assert!(bounded.last().unwrap().contains("not shown"));
}

#[test]
fn bound_warnings_for_response_leaves_a_short_list_untouched() {
    let few = vec!["a".to_string(), "b".to_string()];
    let (bounded, truncated) = bound_warnings_for_response(few.clone());
    assert!(!truncated);
    assert_eq!(bounded, few);
}

#[test]
fn resolve_import_input_rejects_when_zero_or_multiple_inputs_given() {
    let budget = bi::WarningBudget::unbounded();
    let none = resolve_import_input(None, None, None, budget).unwrap_err();
    assert!(none.contains("exactly one"));
    let both = resolve_import_input(Some("x".to_string()), Some("y".to_string()), None, budget).unwrap_err();
    assert!(both.contains("exactly one"));
}

/// A bundle exported with a widget (SPEC_WIDGET_SHARING_2026_10_10.md §3):
/// its preview lists the widget, checked, and its binary files never reach
/// the text importer (no "not valid UTF-8" warning).
#[tokio::test]
async fn a_bundle_exported_with_a_widget_previews_it() {
    use crate::backend::bundle_export::{BundleExport, BundleExportFile};
    use crate::backend::bundle_widgets as bw;
    let state = test_state();
    let png: &[u8] = &[0x89, b'P', b'N', b'G', 0, 0xff, 0xfe];
    let widget = bw::BundleWidget {
        id: "acme.board".into(),
        files: std::collections::BTreeMap::from([
            (
                "widget.json".to_string(),
                serde_json::json!({ "manifestVersion": 1, "id": "acme.board", "name": "Board", "version": "1.2.0", "contributes": { "panes": [{ "name": "main" }] } })
                    .to_string()
                    .into_bytes(),
            ),
            ("index.html".to_string(), b"<p>board</p>".to_vec()),
            ("logo.png".to_string(), png.to_vec()),
        ]),
    };
    let (_tmp, root) = bw::stage(&widget).unwrap();
    let hash = crate::backend::widget::packages::package_hash(&crate::backend::widget::packages::hash_files(&root).unwrap());
    let export = BundleExport {
        root_slug: "with-widget".into(),
        files: vec![
            BundleExportFile {
                path: "bundle.json".into(),
                content: serde_json::json!({
                    "$schema": bi::SCHEMA_V0_3, "name": "with-widget", "version": "0.1.0", "description": "",
                    "components": { "instructions": ["instructions/AGENTS.md"] }, "metadata": {}
                })
                .to_string(),
            },
            BundleExportFile { path: "instructions/AGENTS.md".into(), content: "Use the board.".into() },
        ],
        skipped_skills: vec![],
        warnings: vec![],
    };
    let zip = bw::zip_export_with_widgets(&export, &[(widget.id.clone(), hash.clone(), widget.files.clone())]).unwrap();
    use base64::Engine as _;
    let req = PreviewReq { file_path: None, zip_base64: Some(base64::engine::general_purpose::STANDARD.encode(&zip)), files: None };
    let resp = bundle_import_preview_impl(&state.id_store, &state.identity_store, &state.mstore, req).await.unwrap();
    assert_eq!(resp.instructions_preview, "Use the board.");
    assert_eq!(resp.widgets.len(), 1);
    let w = &resp.widgets[0];
    assert_eq!((w.id.as_str(), w.version.as_str(), w.hash.as_str(), w.error.as_deref()), ("acme.board", "1.2.0", hash.as_str(), None));
    assert!(resp.warnings.iter().all(|x| !x.contains("widgets/")), "{:?}", resp.warnings);
}
