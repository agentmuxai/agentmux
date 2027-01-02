// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The steps of an agent turn, called without a controller.

use super::*;
use crate::backend::obj::MetaMapType;
use crate::server::tests::test_state;
use serde_json::json;

fn block_with(meta: &[(&str, serde_json::Value)]) -> Block {
    let mut block = Block { oid: uuid::Uuid::new_v4().to_string(), ..Default::default() };
    let mut m = MetaMapType::new();
    for (k, v) in meta {
        m.insert(k.to_string(), v.clone());
    }
    block.meta = m;
    block
}

#[test]
fn a_pane_with_no_command_runs_claude_with_the_stream_json_args() {
    let base = spawn_base(&block_with(&[]));
    assert_eq!(base.cli_command, "claude");
    assert_eq!(base.working_dir, "");
    assert_eq!(base.cli_args, ["-p", "--input-format", "stream-json", "--output-format", "stream-json"]);
}

#[test]
fn a_pane_runs_the_command_args_and_directory_its_meta_names() {
    let block = block_with(&[("cmd", json!("/bin/agent")), ("cmd:args", json!(["--one", "--two"])), ("cmd:cwd", json!("/work/x"))]);
    let base = spawn_base(&block);
    assert_eq!(base.cli_command, "/bin/agent");
    assert_eq!(base.cli_args, ["--one", "--two"]);
    assert_eq!(base.working_dir, "/work/x");
}

/// #49047: a container agent's turns read `cmd:args` each time and its picker writes `agent:runtime` only, so the model
/// stored at launch must not outrank the one the picker chose; a host agent's args are not touched here.
#[test]
fn a_container_agents_picked_model_outranks_the_one_stored_at_launch() {
    let meta = |mode: &str| {
        vec![
            ("agentProvider", json!("claude")),
            ("agentMode", json!(mode)),
            ("agent:runtime", json!({"model": "sonnet", "effort": "high"})),
            ("cmd:args", json!(["-p", "--model", "claude-fable-5-2", "--effort", "max"])),
        ]
    };
    let model_of = |base: &SpawnBase| base.cli_args.iter().position(|a| a == "--model").map(|i| base.cli_args[i + 1].clone());
    assert_eq!(model_of(&spawn_base(&block_with(&meta("container")))).as_deref(), Some("sonnet"));
    assert_eq!(model_of(&spawn_base(&block_with(&meta("host")))).as_deref(), Some("claude-fable-5-2"));
}

#[tokio::test]
async fn a_refusal_before_any_process_is_recorded_as_the_blocks_last_failure() {
    let state = test_state();
    let deps = AgentTurnDeps::from_state(&state);
    let mut block = block_with(&[]);
    state.mstore.insert(&mut block).unwrap();

    surface_refusal(&deps, &block.oid, "Attachments aren't supported for container agents yet.");

    let stored: Block = state.mstore.must_get(&block.oid).unwrap();
    let failure = stored.meta.get(crate::backend::blockcontroller::core::META_LAST_FAILURE).expect("a last failure");
    assert!(failure.to_string().contains("Attachments aren't supported"), "{failure}");
}

#[tokio::test]
async fn a_pane_opened_with_a_retired_harness_runs_no_turn_and_the_pane_says_why() {
    let state = test_state();
    let deps = AgentTurnDeps::from_state(&state);
    let mut block = block_with(&[("agentOutputFormat", json!("agy-stream-json")), ("cmd", json!("agy"))]);
    state.mstore.insert(&mut block).unwrap();
    let err = refuse_retired_harness(&deps, &block.oid, &block.meta).err().expect("refused");
    assert!(err.contains("Google's own") && err.contains("Antigravity CLI") && err.contains("another harness"), "{err}");
    let stored: Block = state.mstore.must_get(&block.oid).unwrap();
    let failure = stored.meta.get(crate::backend::blockcontroller::core::META_LAST_FAILURE).expect("the pane is told");
    assert!(failure.to_string().contains(&err), "{failure}");
    // A pane on a harness that is offered is not touched.
    let ok = block_with(&[("agentOutputFormat", json!("claude-stream-json"))]);
    assert!(refuse_retired_harness(&deps, &ok.oid, &ok.meta).is_ok());
    // A removed harness whose pane recorded a format that offered harnesses share is recognised by its provider.
    for (provider, format) in [("aider", "raw"), ("cline", "acp"), ("goose", "acp"), ("openclaw", "acp"), ("kilo", "acp"), ("crush", "raw"), ("muxcode", "claude-stream-json")] {
        let mut saved = block_with(&[("agentProvider", json!(provider)), ("agentOutputFormat", json!(format))]);
        state.mstore.insert(&mut saved).unwrap();
        let err = refuse_retired_harness(&deps, &saved.oid, &saved.meta).err().unwrap_or_else(|| panic!("{provider} ran"));
        assert!(err.contains("no longer available"), "{provider}: {err}");
    }
    let offered = block_with(&[("agentProvider", json!("pi")), ("agentOutputFormat", json!("acp"))]);
    assert!(refuse_retired_harness(&deps, &offered.oid, &offered.meta).is_ok());
    // Antigravity CLI (`agy`), which runs Google's own program over ACP, is offered.
    let agy = block_with(&[("agentProvider", json!("agy")), ("agentOutputFormat", json!("acp"))]);
    assert!(refuse_retired_harness(&deps, &agy.oid, &agy.meta).is_ok());
}

#[tokio::test]
async fn a_container_agents_turn_on_a_machine_with_no_container_runtime_ends_with_the_reason_on_the_pane() {
    let state = test_state();
    let deps = AgentTurnDeps::from_state(&state);
    let mut block = block_with(&[("agentMode", json!("container"))]);
    state.mstore.insert(&mut block).unwrap();

    let err = runtime_for_turn(&deps, &block.oid).await.err().expect("no runtime to run the turn in");

    let stored: Block = state.mstore.must_get(&block.oid).unwrap();
    let failure = stored.meta.get(crate::backend::blockcontroller::core::META_LAST_FAILURE).expect("the pane is told");
    assert!(failure.to_string().contains(&err), "{failure}");
}

fn resolved(number: usize, name: &str, path: std::path::PathBuf) -> crate::backend::attachments::prompt::Resolved {
    crate::backend::attachments::prompt::Resolved { number, name: name.to_string(), path, mime: "image/png".into(), page_count: None, note: None }
}

fn resolved_with_note(number: usize, name: &str, path: std::path::PathBuf, note: &str) -> crate::backend::attachments::prompt::Resolved {
    crate::backend::attachments::prompt::Resolved { note: Some(note.to_string()), ..resolved(number, name, path) }
}

const HASH_A: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const HASH_B: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

#[test]
fn an_images_send_copy_keeps_its_id_and_send_suffix_so_reload_and_the_image_counter_still_recognize_it() {
    let host = tempfile::tempdir().unwrap();
    let send_copy = host.path().join(format!("{HASH_A}.v1-e2000.send.png"));
    std::fs::write(&send_copy, b"png bytes").unwrap();
    let cwd = tempfile::tempdir().unwrap();

    let (found, missing) = rehome_for_container(vec![resolved(1, "shot.png", send_copy)], Vec::new(), cwd.path().to_str().unwrap());

    assert!(missing.is_empty(), "{missing:?}");
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].path, std::path::PathBuf::from(format!("/workspace/{CONTAINER_ATTACHMENTS_SUBDIR}/{HASH_A}.v1-e2000.send.png")));
    assert_eq!(std::fs::read(cwd.path().join(CONTAINER_ATTACHMENTS_SUBDIR).join(format!("{HASH_A}.v1-e2000.send.png"))).unwrap(), b"png bytes");
}

#[test]
fn a_containers_attachment_copies_are_kept_out_of_the_projects_commits() {
    let host = tempfile::tempdir().unwrap();
    let send_copy = host.path().join(format!("{HASH_A}.v1-e2000.send.png"));
    std::fs::write(&send_copy, b"png bytes").unwrap();
    let cwd = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(cwd.path().join(".git/info")).unwrap();

    rehome_for_container(vec![resolved(1, "shot.png", send_copy)], Vec::new(), cwd.path().to_str().unwrap());

    let exclude = std::fs::read_to_string(cwd.path().join(".git/info/exclude")).unwrap_or_default();
    assert!(exclude.lines().any(|l| l == format!("/{CONTAINER_ATTACHMENTS_SUBDIR}")), "{exclude}");
}

#[cfg(unix)]
#[test]
fn a_cwd_reached_through_a_symlinked_ancestor_is_not_refused() {
    // The symlink-safety walk must trust host_cwd and everything above it (a symlinked /tmp on macOS, a
    // symlinked home directory): a container agent cannot replace any of that, only the
    // .agentmux-attachments subtree it can actually write to (#7434).
    let host = tempfile::tempdir().unwrap();
    let send_copy = host.path().join(format!("{HASH_A}.send.png"));
    std::fs::write(&send_copy, b"png bytes").unwrap();

    let real_cwd = tempfile::tempdir().unwrap();
    let link_parent = tempfile::tempdir().unwrap();
    let symlinked_cwd = link_parent.path().join("cwd-via-symlink");
    std::os::unix::fs::symlink(real_cwd.path(), &symlinked_cwd).unwrap();

    let (found, missing) = rehome_for_container(vec![resolved(1, "shot.png", send_copy)], Vec::new(), symlinked_cwd.to_str().unwrap());

    assert!(missing.is_empty(), "{missing:?}");
    assert_eq!(found.len(), 1);
    assert_eq!(std::fs::read(real_cwd.path().join(CONTAINER_ATTACHMENTS_SUBDIR).join(format!("{HASH_A}.send.png"))).unwrap(), b"png bytes");
}

#[test]
fn a_named_copy_keeps_its_named_hash_realname_shape() {
    let host = tempfile::tempdir().unwrap();
    let named_dir = host.path().join("named").join(HASH_B);
    std::fs::create_dir_all(&named_dir).unwrap();
    let send_copy = named_dir.join("spec.pdf");
    std::fs::write(&send_copy, b"pdf bytes").unwrap();
    let cwd = tempfile::tempdir().unwrap();

    let (found, missing) = rehome_for_container(vec![resolved(1, "spec.pdf", send_copy)], Vec::new(), cwd.path().to_str().unwrap());

    assert!(missing.is_empty(), "{missing:?}");
    assert_eq!(found[0].path, std::path::PathBuf::from(format!("/workspace/{CONTAINER_ATTACHMENTS_SUBDIR}/named/{HASH_B}/spec.pdf")));
    assert_eq!(std::fs::read(cwd.path().join(CONTAINER_ATTACHMENTS_SUBDIR).join("named").join(HASH_B).join("spec.pdf")).unwrap(), b"pdf bytes");
}

#[test]
fn a_documents_extracted_text_companion_is_rehomed_and_the_note_rewritten() {
    let host = tempfile::tempdir().unwrap();
    let named_dir = host.path().join("named").join(HASH_B);
    std::fs::create_dir_all(&named_dir).unwrap();
    let send_copy = named_dir.join("spec.pdf");
    std::fs::write(&send_copy, b"pdf bytes").unwrap();
    let text_copy = host.path().join(format!("{HASH_B}.v1.text.txt"));
    std::fs::write(&text_copy, b"extracted text").unwrap();
    let cwd = tempfile::tempdir().unwrap();
    let note = format!("PDF, 12 pages; text version: {}", text_copy.display());

    let (found, missing) = rehome_for_container(vec![resolved_with_note(1, "spec.pdf", send_copy, &note)], Vec::new(), cwd.path().to_str().unwrap());

    assert!(missing.is_empty(), "{missing:?}");
    assert_eq!(found.len(), 1);
    assert_eq!(
        found[0].note.as_deref(),
        Some(format!("PDF, 12 pages; text version: /workspace/{CONTAINER_ATTACHMENTS_SUBDIR}/{HASH_B}.v1.text.txt").as_str())
    );
    assert_eq!(std::fs::read(cwd.path().join(CONTAINER_ATTACHMENTS_SUBDIR).join(format!("{HASH_B}.v1.text.txt"))).unwrap(), b"extracted text");
}

#[test]
fn a_missing_text_companion_drops_just_that_part_of_the_note() {
    let host = tempfile::tempdir().unwrap();
    let send_copy = host.path().join(format!("{HASH_A}.send.png"));
    std::fs::write(&send_copy, b"doc bytes").unwrap();
    let cwd = tempfile::tempdir().unwrap();
    let gone_text = std::env::temp_dir().join(format!("{HASH_B}.gone.text.txt"));
    let note = format!("Word document; text version: {}; contains macros", gone_text.display());

    let (found, missing) = rehome_for_container(vec![resolved_with_note(1, "report.docx", send_copy, &note)], Vec::new(), cwd.path().to_str().unwrap());

    assert!(missing.is_empty(), "the main attachment still succeeds: {missing:?}");
    assert_eq!(found[0].note.as_deref(), Some("Word document; contains macros"));
}

#[test]
fn a_failed_text_extraction_note_is_not_mistaken_for_a_path_to_rehome() {
    // file_note's failure note reads "no text version: {e}" (store.rs), which contains the
    // "text version: " marker as a substring but names no path — this must not match (#2586).
    let host = tempfile::tempdir().unwrap();
    let send_copy = host.path().join(format!("{HASH_A}.send.png"));
    std::fs::write(&send_copy, b"doc bytes").unwrap();
    let cwd = tempfile::tempdir().unwrap();
    let note = "Word document; no text version: permission denied";

    let (found, missing) = rehome_for_container(vec![resolved_with_note(1, "report.docx", send_copy, note)], Vec::new(), cwd.path().to_str().unwrap());

    assert!(missing.is_empty(), "{missing:?}");
    assert_eq!(found[0].note.as_deref(), Some(note), "an unmatched segment is passed through unchanged");
}

#[test]
fn two_attachments_with_different_ids_land_at_their_own_distinct_paths() {
    let host = tempfile::tempdir().unwrap();
    let cwd = tempfile::tempdir().unwrap();
    let a = host.path().join(format!("{HASH_A}.send.png"));
    let b = host.path().join(format!("{HASH_B}.send.png"));
    std::fs::write(&a, b"first").unwrap();
    std::fs::write(&b, b"second").unwrap();

    let (found, missing) = rehome_for_container(
        vec![resolved(1, "notes.png", a), resolved(2, "notes.png", b)],
        Vec::new(),
        cwd.path().to_str().unwrap(),
    );

    assert!(missing.is_empty(), "{missing:?}");
    assert_eq!(found.len(), 2);
    assert_ne!(found[0].path, found[1].path, "each attachment's own id keeps it distinct: {found:?}");
}

#[test]
fn a_rehomed_image_still_counts_as_one_in_the_transcripts_image_count() {
    // Round-trips rehome_for_container's own output through the real list-builder and the real
    // transcript parser (crate::backend::transcript::images::images_in_line, #7434), not just the path
    // shape, so a change to either side that stops recognizing a container path fails here.
    let host = tempfile::tempdir().unwrap();
    let send_copy = host.path().join(format!("{HASH_A}.v1.send.png"));
    std::fs::write(&send_copy, b"png bytes").unwrap();
    let cwd = tempfile::tempdir().unwrap();

    let (found, missing) = rehome_for_container(vec![resolved(1, "shot.png", send_copy)], Vec::new(), cwd.path().to_str().unwrap());
    assert!(missing.is_empty(), "{missing:?}");

    let list = crate::backend::attachments::prompt::list_block(&found, &missing, &[]);
    let line = json!({ "type": "user", "message": { "role": "user", "content": format!("look\n\n{list}") } }).to_string();
    assert_eq!(crate::backend::transcript::images::images_in_line(line.as_bytes()), 1, "{list}");
}

#[test]
fn a_send_copy_that_is_gone_joins_missing_instead_of_failing_the_whole_turn() {
    let cwd = tempfile::tempdir().unwrap();
    let gone = std::env::temp_dir().join(format!("{HASH_A}.send.png"));

    let (found, missing) = rehome_for_container(vec![resolved(1, "shot.png", gone)], vec!["already-missing.png".to_string()], cwd.path().to_str().unwrap());

    assert!(found.is_empty());
    assert_eq!(missing, vec!["already-missing.png".to_string(), "shot.png".to_string()]);
}

#[test]
fn a_path_with_no_recognizable_id_joins_missing_rather_than_being_sent_to_the_container_unidentified() {
    let cwd = tempfile::tempdir().unwrap();
    let plain = std::env::temp_dir().join("plain-name-no-hash.png");

    let (found, missing) = rehome_for_container(vec![resolved(1, "shot.png", plain)], Vec::new(), cwd.path().to_str().unwrap());

    assert!(found.is_empty());
    assert_eq!(missing, vec!["shot.png".to_string()]);
}

#[test]
fn id_bearing_suffix_reads_a_flat_derived_file_a_named_copy_and_rejects_neither_shape() {
    assert_eq!(id_bearing_suffix(std::path::Path::new(&format!("/s/{HASH_A}.v1.send.png"))), Some(std::path::PathBuf::from(format!("{HASH_A}.v1.send.png"))));
    assert_eq!(
        id_bearing_suffix(std::path::Path::new(&format!("/s/named/{HASH_B}/report.pdf"))),
        Some(std::path::PathBuf::from("named").join(HASH_B).join("report.pdf"))
    );
    assert_eq!(id_bearing_suffix(std::path::Path::new("/s/plain.png")), None);
    // A 64-char run that isn't hex (e.g. has a 'g') is not mistaken for an id.
    assert_eq!(id_bearing_suffix(std::path::Path::new(&format!("/s/{}.png", "g".repeat(64)))), None);
}

#[test]
fn attachment_destination_is_none_for_a_host_block_some_for_a_container_with_a_cwd_and_an_err_otherwise() {
    assert_eq!(attachment_destination(&block_with(&[])), Ok(None), "a host block has nothing to rehome");
    assert_eq!(
        attachment_destination(&block_with(&[("agentMode", json!("container")), ("cmd:cwd", json!("/work/agent"))])),
        Ok(Some("/work/agent".to_string()))
    );
    assert_eq!(
        attachment_destination(&block_with(&[("agentMode", json!("container"))])),
        Err("Attachments need a working folder, and this agent's pane has none yet.")
    );
    assert_eq!(
        attachment_destination(&block_with(&[("agentMode", json!("container")), ("cmd:cwd", json!("   "))])),
        Err("Attachments need a working folder, and this agent's pane has none yet."),
        "whitespace alone is no working folder either"
    );
}

#[test]
fn attachment_destination_expands_a_tilde_cwd_the_same_way_the_container_mount_does() {
    let Some(home) = agentmux_common::home::dir() else { return };
    let got = attachment_destination(&block_with(&[("agentMode", json!("container")), ("cmd:cwd", json!("~/.agentmux/agents/x-0930a"))]));
    assert_eq!(got, Ok(Some(home.join(".agentmux/agents/x-0930a").to_string_lossy().into_owned())));
}

#[tokio::test]
async fn a_turn_for_a_block_with_no_controller_is_refused_before_anything_is_read() {
    let state = test_state();
    let deps = AgentTurnDeps::from_state(&state);
    let origin = crate::backend::message_origin::MessageOrigin::broadcast();
    let err = super::super::input::run_agent_turn_joining(
        &deps,
        "blk-turn-no-controller".to_string(),
        "hi".to_string(),
        None,
        super::super::input::TurnRegistration::Skip,
        origin,
        Vec::new(),
        None,
        false,
    )
    .await
    .unwrap_err();
    assert_eq!(err, "no controller for block blk-turn-no-controller");
}

fn output_of(state: &crate::server::AppState, block_id: &str) -> String {
    state
        .filestore
        .read_file(block_id, crate::backend::blockcontroller::subprocess::SUBPROCESS_OUTPUT_SUBJECT)
        .ok()
        .flatten()
        .map(|bytes| String::from_utf8_lossy(&bytes).to_string())
        .unwrap_or_default()
}

/// Two panes of one agent read one history. The one that is refused says so in its recovery row; nothing is written that the
/// pane which has the agent would show, whether or not the refused one was bound with Open here.
#[tokio::test]
async fn a_refusal_for_an_agent_open_in_another_pane_reaches_the_recovery_row_and_no_history() {
    for bound_with_open_here in [false, true] {
        let state = test_state();
        let deps = AgentTurnDeps::from_state(&state);
        let mut block = block_with(&[(crate::backend::open_here_mark::META_OPEN_HERE, json!(bound_with_open_here))]);
        state.mstore.insert(&mut block).unwrap();
        let refusal = crate::backend::blockcontroller::persistent::held_elsewhere_error("blk-holder", false);

        surface_refusal(&deps, &block.oid, &refusal);

        assert_eq!(output_of(&state, &block.oid), "", "no red line in the conversation");
        let stored: Block = state.mstore.must_get(&block.oid).unwrap();
        let failure = stored.meta.get(crate::backend::blockcontroller::core::META_LAST_FAILURE).expect("the recovery row gets it");
        assert!(failure.to_string().contains("open_in_other_pane"), "{failure}");
    }
}

/// Signed out on a first start is normal: the sign-in banner says so. A lost account is a fault, and a deleted one reads
/// like a first start (its links go with it), so the history tells them apart.
#[tokio::test]
async fn only_a_first_starts_missing_account_stays_out_of_the_conversation() {
    let install_card = json!({ "type": "system", "subtype": crate::backend::cli_notice::INSTALL_SUBTYPE });
    // (linked, what the pane already holds, whether the refusal is written into it)
    for (linked, before, shown) in [(false, "", false), (false, "notice", false), (false, "conversation", true), (true, "", true)] {
        let state = test_state();
        let deps = AgentTurnDeps::from_state(&state);
        let mut block = block_with(&[]);
        state.mstore.insert(&mut block).unwrap();
        match before {
            "notice" => crate::backend::cli_notice::append_to_pane(&state.broker, &state.filestore, &state.mstore, &block.oid, &install_card),
            "conversation" => surface_refusal(&deps, &block.oid, "Attachments aren't supported for container agents yet."),
            _ => {}
        }
        let refusal = crate::identity::resolver::SpawnGateError::MissingCredentials { provider: "codex".into(), linked }.to_string();

        surface_refusal(&deps, &block.oid, &refusal);

        assert_eq!(output_of(&state, &block.oid).contains("no credentials for codex"), shown, "linked: {linked}, before: {before}");
        let stored: Block = state.mstore.must_get(&block.oid).unwrap();
        assert!(stored.meta.contains_key(crate::backend::blockcontroller::core::META_LAST_FAILURE), "the banner still gets it");
    }
}

#[tokio::test]
async fn a_pane_bound_by_open_here_keeps_every_other_refusal_in_its_history() {
    let state = test_state();
    let deps = AgentTurnDeps::from_state(&state);
    let mut block = block_with(&[(crate::backend::open_here_mark::META_OPEN_HERE, json!(true))]);
    state.mstore.insert(&mut block).unwrap();

    surface_refusal(&deps, &block.oid, "Attachments aren't supported for container agents yet.");

    assert!(output_of(&state, &block.oid).contains("Attachments aren't supported"));
}
