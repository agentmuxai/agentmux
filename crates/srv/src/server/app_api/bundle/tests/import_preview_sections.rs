// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What `bundle.import.preview` shows for the sections `import_preview_commit.rs` leaves out:
//! account requirements, MCP servers, context files and a name that is already taken.

use super::super::*;
use crate::backend::bundle_import as bi;
use crate::server::tests::test_state;

fn entry(path: &str, content: &str) -> FileEntry {
    FileEntry { path: path.to_string(), content: content.to_string() }
}

fn manifest(components: serde_json::Value) -> String {
    serde_json::json!({
        "$schema": "https://docs.agentmux.ai/schemas/armory-bundle/v0.1/bundle.schema.json",
        "name": "preview-bundle",
        "version": "0.1.0",
        "description": "Preview test",
        "components": components,
        "metadata": {},
    })
    .to_string()
}

async fn preview(state: &AppState, files: Vec<FileEntry>) -> crate::backend::rpc_types::BundleImportPreviewResponse {
    let req = PreviewReq { file_path: None, zip_base64: None, files: Some(files) };
    bundle_import_preview_impl(&state.id_store, &state.identity_store, &state.mstore, req).await.unwrap()
}

#[tokio::test]
async fn each_account_requirement_is_shown_as_met_or_not_by_the_accounts_here() {
    let state = test_state();
    state.id_store.identity_upsert(&crate::identity::oauth_tokens::tests::oauth_account("acc-have", "have-provider", "cid")).unwrap();
    let requirements = serde_json::json!({ "requirements": [
        { "id": "r-have", "credentialProvider": "have-provider", "env": "HAVE_TOKEN" },
        { "id": "r-miss", "credentialProvider": "missing-provider", "env": "MISS_TOKEN" },
    ]});
    let files = vec![
        entry("armory.json", &manifest(serde_json::json!({ "accounts": "accounts/requirements.json" }))),
        entry("accounts/requirements.json", &requirements.to_string()),
    ];

    let resp = preview(&state, files).await;

    let shown: Vec<(&str, &str, &str, bool)> =
        resp.requirements.iter().map(|r| (r.id.as_str(), r.provider.as_str(), r.env.as_str(), r.resolved)).collect();
    assert_eq!(shown, vec![("r-have", "have-provider", "HAVE_TOKEN", true), ("r-miss", "missing-provider", "MISS_TOKEN", false)]);
    assert_eq!(resp.requirements[1].match_count, 0);
}

#[tokio::test]
async fn an_mcp_server_is_shown_by_its_name_and_command_and_nothing_else_of_its_config() {
    let state = test_state();
    let files = vec![
        entry("armory.json", &manifest(serde_json::json!({ "mcpServers": ["mcp/github.server.json", "mcp/other.server.json"] }))),
        entry("mcp/github.server.json", r#"{"name":"github","command":"npx","args":["-y","gh-mcp"],"env":{"TOKEN":"do-not-show-this"}}"#),
        entry("mcp/other.server.json", r#"{"command":"other"}"#),
    ];

    let resp = preview(&state, files).await;

    let shown: Vec<(&str, Option<&str>, Option<&str>)> = resp
        .mcp_servers
        .iter()
        .map(|m| (m.source_path.as_str(), m.display.name.as_deref(), m.display.command.as_deref()))
        .collect();
    assert_eq!(
        shown,
        vec![("mcp/github.server.json", Some("github"), Some("npx")), ("mcp/other.server.json", None, Some("other"))]
    );
    let everything = serde_json::to_string(&resp).unwrap();
    assert!(!everything.contains("do-not-show-this") && !everything.contains("gh-mcp"), "the config leaked into the preview");
}

#[tokio::test]
async fn context_files_are_listed_with_their_ids_display_paths_and_sizes() {
    let state = test_state();
    let files = vec![
        entry("armory.json", &manifest(serde_json::json!({ "instructions": ["instructions/context/a.md", "instructions/context/b.md"] }))),
        entry("instructions/context/a.md", "content A"),
        entry("instructions/context/b.md", "longer content B"),
    ];

    let resp = preview(&state, files).await;

    let shown: Vec<(usize, &str, usize)> = resp.context_files.iter().map(|c| (c.id as usize, c.display_path.as_str(), c.size_bytes)).collect();
    assert_eq!(shown, vec![(0, "a.md", 9), (1, "b.md", 16)]);
}

#[tokio::test]
async fn a_bundle_name_that_is_already_taken_is_flagged_but_does_not_block() {
    let state = test_state();
    let files = vec![
        entry("armory.json", &manifest(serde_json::json!({ "instructions": ["instructions/AGENTS.md"] }))),
        entry("instructions/AGENTS.md", "Be concise."),
    ];
    assert!(!preview(&state, files.clone()).await.name_collision);
    let bi_files: Vec<bi::BundleImportFile> =
        files.iter().map(|f| bi::BundleImportFile { path: f.path.clone(), content: f.content.clone() }).collect();
    let req = CommitReq {
        include_widgets: vec![],
        file_path: None,
        zip_base64: None,
        files: Some(files.clone()),
        expected_content_digest: bi::content_digest_files(&bi_files),
        bundle_name: None,
        include_instructions: true,
        include_context_files: vec![],
        include_skills: vec![],
    };
    bundle_import_commit_impl(&state.id_store, &state.identity_store, &state.mstore, &state.broker, req).await.unwrap();

    let again = preview(&state, files).await;

    assert!(again.name_collision, "the name now exists");
    assert_eq!(again.instructions_preview, "Be concise.", "and the preview still shows the bundle");
}
