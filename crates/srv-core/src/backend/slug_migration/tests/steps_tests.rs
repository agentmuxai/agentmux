// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Each step alone, as a table: apply gives state X, applying again keeps X
//! (idempotent), and the undo gives back the before-image, file bytes and
//! database rows alike.

use super::super::backup;
use super::super::journal::{Step, STEPS};
use super::super::steps::{self, Agent, Ctx};
use super::fixture::*;

fn loap2() -> Agent {
    Agent { uid: LOAP2.into(), name: "Loap #2".into(), old: "loap-loap-2".into(), new: "loap-2".into() }
}

#[test]
fn each_step_is_idempotent_and_undoes_to_its_before_image() {
    for step in STEPS {
        let fx = Fx::standard();
        let installs = fx.home.installs().unwrap();
        let a = loap2();
        let run_dir = fx.home.backups().join("slug-migration-test");
        let entries = {
            let ctx = Ctx { home: &fx.home, installs: &installs, run_dir: run_dir.clone(), backups: &[], retired_at: 7 };
            backup::take(&run_dir, &super::super::run::backup_list(&ctx, std::slice::from_ref(&a)).unwrap()).unwrap()
        };
        let ctx = Ctx { home: &fx.home, installs: &installs, run_dir, backups: &entries, retired_at: 7 };
        let original = fx.snapshot();
        let before = steps::before(&ctx, &a, step).unwrap();
        let changes = steps::apply(&ctx, &a, step, &before).unwrap();
        let x = fx.snapshot();
        if step != Step::S5 {
            assert_ne!(x, original, "{step:?} changed something: {changes:?}");
        }
        let again = steps::apply(&ctx, &a, step, &before).unwrap();
        assert_eq!(fx.snapshot(), x, "{step:?} applied twice is the same state");
        if step != Step::S5 {
            assert!(again.is_empty(), "{step:?} reports no new change: {again:?}");
        }
        steps::undo(&ctx, &a, step, &before).unwrap();
        let back = fx.snapshot();
        let diff: Vec<_> = original.iter().filter(|(k, v)| back.get(*k) != Some(*v)).map(|(k, _)| k).collect();
        let extra: Vec<_> = back.keys().filter(|k| !original.contains_key(*k)).collect();
        assert!(diff.is_empty() && extra.is_empty(), "{step:?} undo left {diff:?} changed and {extra:?} new");
    }
}

/// S1 writes the slug through the record lock, not `upsert`, which would
/// keep the old one; the old one is recorded lowercased with the run's time.
#[test]
fn s1_renames_the_shared_definition_and_keeps_the_old_slug() {
    let fx = Fx::standard();
    let installs = fx.home.installs().unwrap();
    let ctx = Ctx { home: &fx.home, installs: &installs, run_dir: Default::default(), backups: &[], retired_at: 1234 };
    let a = loap2();
    let before = steps::before(&ctx, &a, Step::S1).unwrap();
    steps::apply(&ctx, &a, Step::S1, &before).unwrap();
    let rec = read_json(&fx.home.definitions().join(format!("{LOAP2}.json")));
    assert_eq!(rec["data"]["slug"], "loap-2");
    assert_eq!(rec["data"]["former_slugs"], serde_json::json!([{ "slug": "loap-loap-2", "retired_at": 1234 }]));
    // A later mirror write from a channel that still holds the old slug can't put it back (P0.2).
    let store = fx.store(&fx.home.root.join("channels/stable/versions/0.59.1/data"));
    store.set_def_registry(fx.defs.clone());
    let mut def = store.agent_def_get(LOAP2).unwrap().unwrap();
    def.description = "edited".into();
    store.agent_def_update(&mut def).unwrap();
    assert_eq!(read_json(&fx.home.definitions().join(format!("{LOAP2}.json")))["data"]["slug"], "loap-2");
}

/// S3 rotates: the old name's keys are gone everywhere, the old name is
/// tombstoned, and another agent's keys are untouched.
#[test]
fn s3_deletes_only_the_old_names_keys_and_tombstones_it() {
    let fx = Fx::standard();
    let installs = fx.home.installs().unwrap();
    let ctx = Ctx { home: &fx.home, installs: &installs, run_dir: Default::default(), backups: &[], retired_at: 1 };
    let a = loap2();
    let before = steps::before(&ctx, &a, Step::S3).unwrap();
    steps::apply(&ctx, &a, Step::S3, &before).unwrap();
    for db in ctx.objects_dbs() {
        assert_eq!(query::<String>(&db, "SELECT agent_id FROM db_agent_jekt_keys WHERE agent_id = 'loap-loap-2'"), None);
        assert_eq!(
            query::<String>(&db, "SELECT deleted_uid FROM db_agent_key_tombstones WHERE name = 'loap-loap-2'").as_deref(),
            Some(LOAP2)
        );
    }
    let stable_a = fx.home.root.join("channels/stable/versions/0.59.1/data/db/objects.db");
    assert_eq!(query::<String>(&stable_a, "SELECT agent_id FROM db_agent_lan_keys WHERE agent_id = 'naki'").as_deref(), Some("naki"));
}

/// Undoing S3 after the agent relaunched under its new id drops the keys it
/// minted there, so no later agent of that name inherits them, and puts the
/// old name's back.
#[test]
fn s3_undo_drops_keys_minted_under_the_new_name() {
    let fx = Fx::standard();
    let installs = fx.home.installs().unwrap();
    let a = loap2();
    let run_dir = fx.home.backups().join("slug-migration-test");
    let entries = {
        let ctx = Ctx { home: &fx.home, installs: &installs, run_dir: run_dir.clone(), backups: &[], retired_at: 1 };
        backup::take(&run_dir, &super::super::run::backup_list(&ctx, std::slice::from_ref(&a)).unwrap()).unwrap()
    };
    let ctx = Ctx { home: &fx.home, installs: &installs, run_dir, backups: &entries, retired_at: 1 };
    let before = steps::before(&ctx, &a, Step::S3).unwrap();
    steps::apply(&ctx, &a, Step::S3, &before).unwrap();
    let stable_a = fx.home.root.join("channels/stable/versions/0.59.1/data");
    fx.keys(&stable_a, "loap-2");
    steps::undo(&ctx, &a, Step::S3, &before).unwrap();
    let db = stable_a.join("db/objects.db");
    assert_eq!(query::<String>(&db, "SELECT agent_id FROM db_agent_jekt_keys WHERE agent_id = 'loap-2'"), None);
    assert_eq!(query::<String>(&db, "SELECT hmac_key FROM db_agent_jekt_keys WHERE agent_id = 'loap-loap-2'").as_deref(), Some("hmac-loap-loap-2"));
}

/// A table can gain a column between the backup and the undo (a later
/// build adds one as it opens the database). The undo still puts the rows
/// back, the new column at its default.
#[test]
fn an_undo_restores_rows_into_a_table_that_gained_a_column() {
    let fx = Fx::standard();
    let installs = fx.home.installs().unwrap();
    let a = loap2();
    let run_dir = fx.home.backups().join("slug-migration-test");
    let entries = {
        let ctx = Ctx { home: &fx.home, installs: &installs, run_dir: run_dir.clone(), backups: &[], retired_at: 1 };
        backup::take(&run_dir, &super::super::run::backup_list(&ctx, std::slice::from_ref(&a)).unwrap()).unwrap()
    };
    let ctx = Ctx { home: &fx.home, installs: &installs, run_dir, backups: &entries, retired_at: 1 };
    let before = steps::before(&ctx, &a, Step::S3).unwrap();
    steps::apply(&ctx, &a, Step::S3, &before).unwrap();
    let db = fx.home.root.join("channels/stable/versions/0.59.1/data/db/objects.db");
    fx.exec(&db, "ALTER TABLE db_agent_jekt_keys ADD COLUMN added_later TEXT NOT NULL DEFAULT 'none';");
    steps::undo(&ctx, &a, Step::S3, &before).unwrap();
    let row = "FROM db_agent_jekt_keys WHERE agent_id = 'loap-loap-2'";
    assert_eq!(query::<String>(&db, &format!("SELECT hmac_key {row}")).as_deref(), Some("hmac-loap-loap-2"));
    assert_eq!(query::<String>(&db, &format!("SELECT added_later {row}")).as_deref(), Some("none"));
}

/// S6 gives each name-only row the new name and the uid; S7 rewrites the
/// identity in `cmd:env` and the layout snapshot, keeps every other variable,
/// and retargets the workspace `.mcp.json` without its old key.
#[test]
fn s6_and_s7_rewrite_names_and_keep_everything_else() {
    let fx = Fx::standard();
    let installs = fx.home.installs().unwrap();
    let ctx = Ctx { home: &fx.home, installs: &installs, run_dir: Default::default(), backups: &[], retired_at: 1 };
    let a = loap2();
    for step in [Step::S6, Step::S7] {
        let before = steps::before(&ctx, &a, step).unwrap();
        steps::apply(&ctx, &a, step, &before).unwrap();
    }
    let store_db = fx.home.shared.join("store.db");
    assert_eq!(query::<String>(&store_db, "SELECT target || '/' || target_uid FROM db_cron_jobs WHERE id = 'cron-1'").as_deref(), Some(&*format!("loap-2/{LOAP2}")));
    assert_eq!(query::<String>(&store_db, "SELECT target_uid FROM db_cron_jobs WHERE id = 'cron-2'").as_deref(), Some(""));
    assert_eq!(query::<String>(&store_db, "SELECT target || '/' || target_uid FROM db_jobs WHERE id = 'job-1'").as_deref(), Some(&*format!("loap-2/{LOAP2}")));
    assert_eq!(query::<String>(&store_db, "SELECT target_uid FROM db_jobs WHERE id = 'job-2'").as_deref(), Some(""));
    let queue = fx.home.shared.join("identity-store.db");
    assert_eq!(query::<String>(&queue, "SELECT target_agent_uid FROM db_work_queue WHERE id = 'w-1'").as_deref(), Some(LOAP2));
    let stable_a = fx.home.root.join("channels/stable/versions/0.59.1/data/db/objects.db");
    assert_eq!(query::<String>(&stable_a, "SELECT granted_peer_agent_id FROM db_conversation_trust_grants").as_deref(), Some("loap-2"));
    // A person's Chat block stays on the agent it was put on, and only that one moves.
    assert_eq!(query::<String>(&stable_a, "SELECT group_concat(id, ',') FROM (SELECT id FROM chat_block ORDER BY id)").as_deref(), Some("loap-2,naki"));
    let stable_b = fx.home.root.join("channels/stable/versions/0.59.2/data/db/objects.db");
    let mut block: serde_json::Value = serde_json::from_slice(&query::<Vec<u8>>(&stable_b, "SELECT data FROM db_block WHERE oid = 'block-loap2'").unwrap()).unwrap();
    // Sealed when an earlier test in this process left the Vault key held (`cargo test` runs them in one process): opened to read.
    crate::backend::storage::block_env_seal::open_row("block-loap2", &mut block);
    let env = &block["meta"]["cmd:env"];
    assert_eq!(env["AGENTMUX_AGENT_ID"], "loap-2");
    assert_eq!(env["GIT_AUTHOR_EMAIL"], "loap-2@agentmux.local");
    assert_eq!(env["API_TOKEN"], "keep-me");
    let client: serde_json::Value =
        serde_json::from_slice(&query::<Vec<u8>>(&stable_b, "SELECT data FROM db_client WHERE oid = 'client-block-loap2'").unwrap()).unwrap();
    assert_eq!(client["meta"]["session:last_topology"]["windows"][0]["tabs"][0]["blocks"][0]["meta"]["cmd:env"]["AGENTMUX_AGENT_SLUG"], "loap-2");
    let mcp = read_json(&fx.root().join("ws/loap-2/.mcp.json"));
    assert_eq!(mcp["mcpServers"]["agentmux"]["env"]["AGENTMUX_AGENT_ID"], "loap-2");
    assert!(mcp["mcpServers"]["agentmux"]["env"].get("AGENTMUX_JEKT_KEY").is_none(), "the old name's key goes");
    assert_eq!(mcp["mcpServers"]["mine"]["command"], "my-server");
}

/// S6 keeps the agent in its conversations and on the boards that list it: memberships, what it wrote and the lists
/// move to the new name, and the undo puts them back.
#[test]
fn s6_moves_chat_memberships_messages_and_board_lists() {
    let fx = Fx::standard();
    let objects = fx.home.root.join("channels/stable/versions/0.59.1/data/db/objects.db");
    let boards = fx.home.shared.join("identity-store.db");
    fx.exec(
        &objects,
        "INSERT INTO chat_conversation (id, kind, created) VALUES ('c1', 'dm', 1);
         INSERT INTO chat_member (conversation, kind, id, joined, read_seq) VALUES ('c1', 'agent', 'loap-loap-2', 2, 7);
         INSERT INTO chat_member (conversation, kind, id, joined) VALUES ('c1', 'agent', 'naki', 3);
         INSERT INTO chat_message (id, conversation, author_kind, author_id, created) VALUES ('m1', 'c1', 'agent', 'loap-loap-2', 4);
         INSERT INTO chat_reaction (message, emoji, kind, id, at) VALUES ('m1', 'ok', 'agent', 'loap-loap-2', 5);",
    );
    fx.exec(&boards, r#"INSERT INTO db_boards (id, slug, name, agents) VALUES ('b1', 'side', 'Side', '["loap-loap-2","naki"]');"#);
    let installs = fx.home.installs().unwrap();
    let ctx = Ctx { home: &fx.home, installs: &installs, run_dir: Default::default(), backups: &[], retired_at: 1 };
    let a = loap2();
    let members = "SELECT group_concat(id || ':' || read_seq, ',') FROM (SELECT id, read_seq FROM chat_member WHERE conversation = 'c1' ORDER BY id)";
    let author = "SELECT author_id FROM chat_message WHERE id = 'm1'";
    let listed = "SELECT agents FROM db_boards WHERE id = 'b1'";
    let reacted = "SELECT group_concat(id, ',') FROM chat_reaction WHERE message = 'm1'";

    let before = steps::before(&ctx, &a, Step::S6).unwrap();
    steps::apply(&ctx, &a, Step::S6, &before).unwrap();
    assert_eq!(query::<String>(&objects, members).as_deref(), Some("loap-2:7,naki:0"));
    assert_eq!(query::<String>(&objects, author).as_deref(), Some("loap-2"));
    assert_eq!(query::<String>(&objects, reacted).as_deref(), Some("loap-2"));
    assert_eq!(query::<String>(&boards, listed).as_deref(), Some(r#"["loap-2","naki"]"#));

    steps::undo(&ctx, &a, Step::S6, &before).unwrap();
    assert_eq!(query::<String>(&objects, members).as_deref(), Some("loap-loap-2:7,naki:0"));
    assert_eq!(query::<String>(&objects, author).as_deref(), Some("loap-loap-2"));
    assert_eq!(query::<String>(&objects, reacted).as_deref(), Some("loap-loap-2"));
    assert_eq!(query::<String>(&boards, listed).as_deref(), Some(r#"["loap-loap-2","naki"]"#));
}

/// A conversation that ended after S6 takes nothing back: the undo still succeeds and restores the rest. A membership
/// or reaction cannot be written without the row it hangs from.
#[test]
fn s6_undo_skips_what_was_deleted_since_and_restores_the_rest() {
    let fx = Fx::standard();
    let objects = fx.home.root.join("channels/stable/versions/0.59.1/data/db/objects.db");
    fx.exec(
        &objects,
        "INSERT INTO chat_conversation (id, kind, created) VALUES ('c1', 'dm', 1), ('c2', 'dm', 1);
         INSERT INTO chat_member (conversation, kind, id, joined) VALUES ('c1', 'agent', 'loap-loap-2', 2), ('c2', 'agent', 'loap-loap-2', 2);
         INSERT INTO chat_message (id, conversation, author_kind, author_id, created) VALUES ('m1', 'c1', 'agent', 'loap-loap-2', 4);
         INSERT INTO chat_reaction (message, emoji, kind, id, at) VALUES ('m1', 'ok', 'agent', 'loap-loap-2', 5);",
    );
    let installs = fx.home.installs().unwrap();
    let ctx = Ctx { home: &fx.home, installs: &installs, run_dir: Default::default(), backups: &[], retired_at: 1 };
    let a = loap2();

    let before = steps::before(&ctx, &a, Step::S6).unwrap();
    steps::apply(&ctx, &a, Step::S6, &before).unwrap();
    fx.exec(
        &objects,
        "DELETE FROM chat_reaction WHERE message = 'm1';
         DELETE FROM chat_message WHERE conversation = 'c1';
         DELETE FROM chat_member WHERE conversation = 'c1';
         DELETE FROM chat_conversation WHERE id = 'c1';",
    );

    steps::undo(&ctx, &a, Step::S6, &before).unwrap();
    let members = "SELECT group_concat(conversation || ':' || id, ',') FROM (SELECT conversation, id FROM chat_member ORDER BY conversation)";
    assert_eq!(query::<String>(&objects, members).as_deref(), Some("c2:loap-loap-2"));
    assert_eq!(query::<i64>(&objects, "SELECT count(*) FROM chat_reaction"), Some(0));
}

/// A pane whose `cmd:env` is stored sealed is renamed like any other: S7 opens it to match and seals it again, and
/// its undo gives the old identity back, sealed.
#[test]
fn s7_renames_the_identity_in_a_sealed_pane_and_keeps_it_sealed() {
    use crate::backend::storage::block_env_seal::{open_row, seal_row, PREFIX};
    crate::backend::vault::seal::use_test_key();
    let fx = Fx::standard();
    let installs = fx.home.installs().unwrap();
    let a = loap2();
    // The undo restores the workspace `.mcp.json` from its backup, so the run's backups are taken first.
    let run_dir = fx.home.backups().join("slug-migration-test");
    let entries = {
        let ctx = Ctx { home: &fx.home, installs: &installs, run_dir: run_dir.clone(), backups: &[], retired_at: 1 };
        backup::take(&run_dir, &super::super::run::backup_list(&ctx, std::slice::from_ref(&a)).unwrap()).unwrap()
    };
    let ctx = Ctx { home: &fx.home, installs: &installs, run_dir, backups: &entries, retired_at: 1 };
    let db = fx.home.root.join("channels/stable/versions/0.59.2/data/db/objects.db");
    let stored = |db: &std::path::Path| -> Vec<u8> { query::<Vec<u8>>(db, "SELECT data FROM db_block WHERE oid = 'block-loap2'").unwrap() };
    let mut block: serde_json::Value = serde_json::from_slice(&stored(&db)).unwrap();
    seal_row("block-loap2", &mut block);
    rusqlite::Connection::open(&db)
        .unwrap()
        .execute("UPDATE db_block SET data = ?1 WHERE oid = 'block-loap2'", [serde_json::to_vec(&block).unwrap()])
        .unwrap();
    let sealed_before = stored(&db);
    assert!(sealed_before.windows(PREFIX.len()).any(|w| w == PREFIX.as_bytes()));
    assert!(!sealed_before.windows(8).any(|w| w == b"loap-2@a"), "no identity text in the row");

    let before = steps::before(&ctx, &a, Step::S7).unwrap();
    steps::apply(&ctx, &a, Step::S7, &before).unwrap();
    let after = stored(&db);
    assert!(after.windows(PREFIX.len()).any(|w| w == PREFIX.as_bytes()), "sealed again");
    let mut opened: serde_json::Value = serde_json::from_slice(&after).unwrap();
    assert_eq!(open_row("block-loap2", &mut opened), None);
    assert_eq!(opened["meta"]["cmd:env"]["AGENTMUX_AGENT_ID"], "loap-2");
    assert_eq!(opened["meta"]["cmd:env"]["API_TOKEN"], "keep-me");

    steps::undo(&ctx, &a, Step::S7, &before).unwrap();
    let mut back: serde_json::Value = serde_json::from_slice(&stored(&db)).unwrap();
    assert_eq!(open_row("block-loap2", &mut back), None);
    assert_eq!(back["meta"]["cmd:env"]["AGENTMUX_AGENT_ID"], "loap-loap-2");
    assert_eq!(stored(&db), sealed_before, "the undo puts the row's own bytes back, not a new ciphertext of the same words");
}

/// S8 keeps both folders when the new name's exists, and moves nothing.
#[test]
fn s8_keeps_both_folders_when_the_target_exists() {
    let fx = Fx::standard();
    let config = fx.root().join("channels/stable/config");
    std::fs::create_dir_all(config.join("gh-loap-2")).unwrap();
    let installs = fx.home.installs().unwrap();
    let ctx = Ctx { home: &fx.home, installs: &installs, run_dir: Default::default(), backups: &[], retired_at: 1 };
    let a = loap2();
    let before = steps::before(&ctx, &a, Step::S8).unwrap();
    let changes = steps::apply(&ctx, &a, Step::S8, &before).unwrap();
    assert!(config.join("gh-loap-loap-2").is_dir() && config.join("gh-loap-2").is_dir());
    assert!(changes.iter().any(|c| c.contains("kept beside")), "{changes:?}");
    assert!(fx.home.bashwrap_dir.join("loap-2.cwd").is_file(), "the cwd file still moves");
}
