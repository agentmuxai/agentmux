// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The Kanban's schema: one version and ordered steps, in the identity store.
//!
//! The Kanban's tables (cards, their history, boards and stages, pull-request links, media, and
//! the token ledger) live in `identity-store.db` but were created by [`super::work_boards`]'s
//! direct DDL plus scattered `ALTER`s on every open, with nothing recording which shape a file
//! held. So an upgrade could not say what it found, and a column added to a `CREATE TABLE` that
//! had already run on a person's machine never reached their file: only an `ALTER` did.
//!
//! This module gives them the same treatment the stores' own schemas get: one version
//! ([`KANBAN_SCHEMA_VERSION`]) and every change as an ordered
//! [`Step`]. A step is frozen — it carries the DDL as the release wrote it, never a call into
//! live code — so two machines upgrading from the same shape get the same tables. [`apply`] runs
//! every step up to the build's version in one `BEGIN IMMEDIATE` transaction, so a failure leaves
//! the file at the shape it had; every statement is `IF NOT EXISTS` or a column the guard skips,
//! so a second open changes nothing.
//!
//! The number kept in `db_kanban_schema` is the forward-compatibility lock, the same rule as the
//! stores' `user_version`: [`check_before_open`] reads it before anything is written, and a file
//! stamped newer than this build speaks is refused with [`StoreError::SchemaTooNew`], left
//! untouched. It is not the file's shape: a build stamps [`KANBAN_LOCK_VERSION`], so a step an
//! older build can ignore does not lock that build out when a person goes back a version.
//!
//! The work queue itself (`db_work_queue`) is not here: it is part of the identity store's own
//! schema and version ([`super::migrations::IDENTITY_STORE_SCHEMA_VERSION`] v5, v10, v11).
//!
//! **Why its own counter, not the identity store's `user_version`.** A bump of
//! `IDENTITY_STORE_SCHEMA_VERSION` makes every older AgentMux on the computer refuse the shared
//! identity store — that constant's doc comment says to bump only for a change an older build
//! would misread or corrupt. The Kanban's tables change far more often than that, so they have
//! their own number, raised by the same rule.
//!
//! The upgrade floor is `migrations`' (0.55.0): an install at it has no Kanban tables at all.
//! The first release that wrote any was 0.59.36, and that is v1 here.

use rusqlite::{params, Connection, OptionalExtension};

use super::migrations::apply_additive_columns;
use super::StoreError;

/// The shape this build writes, and the newest `db_kanban_schema.version` it opens. Add a
/// [`Step`] for every change from now on; a released shape already written is never edited.
pub const KANBAN_SCHEMA_VERSION: i64 = 21;

/// What this build stamps a file with: the oldest shape a build must know to open it. An older
/// AgentMux refuses a file stamped above its own newest shape, and with it the whole identity
/// store, so this is raised only for a step an older build would misread or corrupt.
///
/// A step above this number only adds: new tables and plain indexes, or columns that are nullable
/// or have a default a newer build reads as "not set". And the builds that still open the file
/// must not rewrite whole rows of a table that gained one (`INSERT OR REPLACE`, copy and rename,
/// delete and insert), read it with `SELECT *` by position, or insert into it without naming the
/// columns. A new value in an old column (a new state, kind or source) is not an addition: an older
/// build reads it its own way, so it raises this number unless that reading is harmless.
///
/// Accepted when a person goes back to 0.60.96: it closes a card on merge without the card's
/// "done" points (the open card still lists each one's state), a factory gate's commits named
/// there aren't added to `named_heads` (an old mark can count until the commit is named again),
/// it does not record who linked a pull request (another repository's merge still closes the task),
/// and with Vault sync on it purges a set-aside entry at 30 days without this build's newer check.
pub const KANBAN_LOCK_VERSION: i64 = 17;

const _: () = assert!(KANBAN_LOCK_VERSION <= KANBAN_SCHEMA_VERSION);

/// The one-row table holding the shape a file was last brought to.
const VERSION_TABLE: &str = "
    CREATE TABLE IF NOT EXISTS db_kanban_schema (
        id      INTEGER PRIMARY KEY CHECK (id = 1),
        version INTEGER NOT NULL DEFAULT 0
    );";

/// One thing a step does to the schema.
enum Action {
    /// A batch of `CREATE TABLE`/`CREATE INDEX` statements, all `IF NOT EXISTS`, so it is safe on
    /// every open. Never an `ALTER`: those go in [`Action::Columns`], which skips one already there.
    Sql(&'static str),
    /// Columns added to a table an earlier shape made.
    Columns(&'static [&'static str]),
}

/// One released shape of the Kanban's tables: what the release that first wrote it added.
struct Step {
    version: i64,
    /// The release that first shipped this shape, for a reader tracing a file's history.
    release: &'static str,
    actions: &'static [Action],
}

const STEPS: &[Step] = &[
    Step {
        version: 1,
        release: "0.59.36",
        actions: &[Action::Sql(
            "CREATE TABLE IF NOT EXISTS db_work_cards (
                 num               INTEGER PRIMARY KEY AUTOINCREMENT,
                 work_id           TEXT NOT NULL UNIQUE,
                 repo              TEXT NOT NULL DEFAULT '',
                 branch            TEXT NOT NULL DEFAULT '',
                 pr_url            TEXT NOT NULL DEFAULT '',
                 rank              REAL,
                 review_required   INTEGER NOT NULL DEFAULT 0,
                 checklist         TEXT NOT NULL DEFAULT '',
                 question          TEXT NOT NULL DEFAULT '',
                 note              TEXT NOT NULL DEFAULT '',
                 requested_by      TEXT NOT NULL DEFAULT '',
                 requested_by_kind TEXT NOT NULL DEFAULT '',
                 request_text      TEXT NOT NULL DEFAULT '',
                 filed_by          TEXT NOT NULL DEFAULT '',
                 last_reminded_at  INTEGER,
                 updated_at        INTEGER NOT NULL DEFAULT 0
             );
             CREATE TABLE IF NOT EXISTS db_work_events (
                 id          INTEGER PRIMARY KEY AUTOINCREMENT,
                 work_id     TEXT NOT NULL,
                 at          INTEGER NOT NULL,
                 actor       TEXT NOT NULL DEFAULT '',
                 actor_kind  TEXT NOT NULL DEFAULT '',
                 kind        TEXT NOT NULL,
                 from_state  TEXT NOT NULL DEFAULT '',
                 to_state    TEXT NOT NULL DEFAULT '',
                 body        TEXT NOT NULL DEFAULT ''
             );
             CREATE INDEX IF NOT EXISTS idx_ids_work_events_work ON db_work_events(work_id, at);",
        )],
    },
    Step {
        version: 2,
        release: "0.59.37",
        actions: &[Action::Sql(
            "CREATE TABLE IF NOT EXISTS db_work_deps (
                 work_id   TEXT NOT NULL,
                 after_id  TEXT NOT NULL,
                 PRIMARY KEY (work_id, after_id)
             );
             CREATE INDEX IF NOT EXISTS idx_ids_work_deps_after ON db_work_deps(after_id);",
        )],
    },
    Step {
        version: 3,
        release: "0.59.41",
        actions: &[Action::Sql(
            "CREATE TABLE IF NOT EXISTS db_work_prs (
                 work_id     TEXT PRIMARY KEY,
                 merged_at   INTEGER,
                 released_in TEXT NOT NULL DEFAULT '',
                 released_at INTEGER,
                 updated_at  INTEGER NOT NULL DEFAULT 0
             );",
        )],
    },
    Step {
        version: 4,
        release: "0.60.0",
        actions: &[Action::Sql(
            "CREATE TABLE IF NOT EXISTS db_work_docs (
                 work_id    TEXT PRIMARY KEY,
                 path       TEXT NOT NULL,
                 updated_at INTEGER NOT NULL DEFAULT 0
             );",
        )],
    },
    Step {
        version: 5,
        release: "0.60.3",
        actions: &[Action::Sql(
            "CREATE TABLE IF NOT EXISTS db_work_media (
                 id              INTEGER PRIMARY KEY AUTOINCREMENT,
                 work_id         TEXT NOT NULL,
                 sha256          TEXT NOT NULL,
                 name            TEXT NOT NULL,
                 kind            TEXT NOT NULL,
                 mime            TEXT NOT NULL DEFAULT '',
                 size            INTEGER NOT NULL DEFAULT 0,
                 caption         TEXT NOT NULL DEFAULT '',
                 attached_by     TEXT NOT NULL DEFAULT '',
                 attached_by_uid TEXT NOT NULL DEFAULT '',
                 attempt         INTEGER NOT NULL DEFAULT 0,
                 at              INTEGER NOT NULL,
                 removed_at      INTEGER,
                 removed_by      TEXT NOT NULL DEFAULT ''
             );
             CREATE INDEX IF NOT EXISTS idx_ids_work_media_work ON db_work_media(work_id);
             CREATE INDEX IF NOT EXISTS idx_ids_work_media_sha ON db_work_media(sha256);
             CREATE TABLE IF NOT EXISTS db_work_ui (
                 work_id         TEXT PRIMARY KEY,
                 ui_change       INTEGER NOT NULL DEFAULT 0,
                 no_media_reason TEXT NOT NULL DEFAULT '',
                 reason_attempt  INTEGER NOT NULL DEFAULT 0,
                 updated_at      INTEGER NOT NULL DEFAULT 0
             );",
        )],
    },
    Step {
        version: 6,
        release: "0.60.22",
        actions: &[
            Action::Sql(
                "CREATE TABLE IF NOT EXISTS db_boards (
                     id                TEXT PRIMARY KEY,
                     slug              TEXT NOT NULL UNIQUE,
                     name              TEXT NOT NULL,
                     tier              TEXT NOT NULL DEFAULT 'local',
                     readable          INTEGER NOT NULL DEFAULT 1,
                     agents            TEXT NOT NULL DEFAULT '',
                     is_default        INTEGER NOT NULL DEFAULT 0,
                     archived          INTEGER NOT NULL DEFAULT 0,
                     next_num          INTEGER NOT NULL DEFAULT 1,
                     aliases           TEXT NOT NULL DEFAULT '',
                     pending_delete_at INTEGER,
                     created_by        TEXT NOT NULL DEFAULT '',
                     created_at        INTEGER NOT NULL DEFAULT 0,
                     updated_at        INTEGER NOT NULL DEFAULT 0
                 );
                 CREATE TABLE IF NOT EXISTS db_board_events (
                     id          INTEGER PRIMARY KEY AUTOINCREMENT,
                     board_id    TEXT NOT NULL,
                     at          INTEGER NOT NULL,
                     actor       TEXT NOT NULL DEFAULT '',
                     actor_kind  TEXT NOT NULL DEFAULT '',
                     kind        TEXT NOT NULL,
                     body        TEXT NOT NULL DEFAULT '',
                     detail      TEXT NOT NULL DEFAULT ''
                 );
                 CREATE INDEX IF NOT EXISTS idx_ids_board_events_board ON db_board_events(board_id, at);",
            ),
            Action::Columns(&[
                "ALTER TABLE db_work_cards ADD COLUMN board_id TEXT NOT NULL DEFAULT ''",
                "ALTER TABLE db_work_cards ADD COLUMN board_num INTEGER NOT NULL DEFAULT 0",
            ]),
            Action::Sql(
                "CREATE UNIQUE INDEX IF NOT EXISTS idx_ids_work_cards_board_num
                     ON db_work_cards(board_id, board_num) WHERE board_id <> '';
                 CREATE INDEX IF NOT EXISTS idx_ids_work_cards_board ON db_work_cards(board_id);",
            ),
        ],
    },
    Step {
        version: 7,
        release: "0.60.35",
        actions: &[Action::Columns(&["ALTER TABLE db_boards ADD COLUMN stages TEXT NOT NULL DEFAULT ''"])],
    },
    Step {
        version: 8,
        release: "0.60.36",
        actions: &[Action::Sql(
            "CREATE INDEX IF NOT EXISTS idx_ids_work_events_actor ON db_work_events(actor COLLATE NOCASE, kind, at);
             CREATE INDEX IF NOT EXISTS idx_ids_work_events_kind ON db_work_events(kind, at);",
        )],
    },
    Step {
        version: 9,
        release: "0.60.37",
        actions: &[Action::Columns(&["ALTER TABLE db_boards ADD COLUMN stages_rev INTEGER NOT NULL DEFAULT 0"])],
    },
    Step {
        version: 10,
        release: "0.60.38",
        actions: &[Action::Sql(
            "CREATE TABLE IF NOT EXISTS db_work_card_prs (
                 work_id    TEXT NOT NULL,
                 repo       TEXT NOT NULL,
                 number     INTEGER NOT NULL,
                 state      TEXT NOT NULL DEFAULT 'open',
                 head       TEXT NOT NULL DEFAULT '',
                 reviews    TEXT NOT NULL DEFAULT '{}',
                 checks     TEXT NOT NULL DEFAULT 'none',
                 opened_at  INTEGER,
                 merged_at  INTEGER,
                 updated_at INTEGER NOT NULL DEFAULT 0,
                 source     TEXT NOT NULL DEFAULT 'holder',
                 unlinked   INTEGER NOT NULL DEFAULT 0,
                 linked_at  INTEGER NOT NULL DEFAULT 0,
                 PRIMARY KEY (work_id, repo, number)
             );
             CREATE INDEX IF NOT EXISTS idx_work_card_prs_pr ON db_work_card_prs (repo, number);
             CREATE TABLE IF NOT EXISTS db_work_pr_unmatched (
                 repo       TEXT NOT NULL,
                 number     INTEGER NOT NULL,
                 state      TEXT NOT NULL DEFAULT 'open',
                 agent_id   TEXT NOT NULL DEFAULT '',
                 task_ref   TEXT NOT NULL DEFAULT '',
                 why        TEXT NOT NULL DEFAULT '',
                 head       TEXT NOT NULL DEFAULT '',
                 updated_at INTEGER NOT NULL DEFAULT 0,
                 first_seen INTEGER NOT NULL DEFAULT 0,
                 last_seen  INTEGER NOT NULL DEFAULT 0,
                 PRIMARY KEY (repo, number)
             );",
        )],
    },
    Step {
        version: 11,
        release: "0.60.39",
        actions: &[Action::Columns(&[
            "ALTER TABLE db_work_card_prs ADD COLUMN repo_id INTEGER",
            "ALTER TABLE db_work_card_prs ADD COLUMN checks_head TEXT NOT NULL DEFAULT ''",
            "ALTER TABLE db_work_card_prs ADD COLUMN checks_at INTEGER NOT NULL DEFAULT 0",
            "ALTER TABLE db_work_card_prs ADD COLUMN flow_merge TEXT NOT NULL DEFAULT ''",
            "ALTER TABLE db_work_card_prs ADD COLUMN flow_at INTEGER NOT NULL DEFAULT 0",
        ])],
    },
    Step {
        version: 12,
        release: "0.60.49",
        actions: &[
            Action::Sql(
                "CREATE TABLE IF NOT EXISTS db_work_spend (
                     work_id        TEXT NOT NULL,
                     stage          TEXT NOT NULL,
                     agent          TEXT NOT NULL,
                     host           TEXT NOT NULL,
                     provider       TEXT NOT NULL,
                     model          TEXT NOT NULL,
                     cause          TEXT NOT NULL,
                     basis          TEXT NOT NULL,
                     calls          INTEGER NOT NULL DEFAULT 0,
                     uncached_input INTEGER NOT NULL DEFAULT 0,
                     cache_read     INTEGER NOT NULL DEFAULT 0,
                     cache_write_5m INTEGER NOT NULL DEFAULT 0,
                     cache_write_1h INTEGER NOT NULL DEFAULT 0,
                     output         INTEGER NOT NULL DEFAULT 0,
                     reasoning      INTEGER NOT NULL DEFAULT 0,
                     first_at       INTEGER NOT NULL,
                     last_at        INTEGER NOT NULL,
                     PRIMARY KEY (work_id, stage, agent, host, provider, model, cause, basis)
                 );
                 CREATE TABLE IF NOT EXISTS db_work_spend_calls (
                     zone TEXT NOT NULL,
                     id   TEXT NOT NULL,
                     at   INTEGER NOT NULL,
                     PRIMARY KEY (zone, id)
                 );
                 CREATE INDEX IF NOT EXISTS idx_ids_work_spend_calls_at ON db_work_spend_calls(at);
                 CREATE TABLE IF NOT EXISTS db_work_rounds (
                     work_id TEXT NOT NULL,
                     kind    TEXT NOT NULL,
                     key     TEXT NOT NULL,
                     at      INTEGER NOT NULL,
                     PRIMARY KEY (work_id, kind, key)
                 );
                 CREATE TABLE IF NOT EXISTS db_work_weight (
                     work_id TEXT NOT NULL,
                     tool    TEXT NOT NULL,
                     calls   INTEGER NOT NULL DEFAULT 0,
                     total   INTEGER NOT NULL DEFAULT 0,
                     largest INTEGER NOT NULL DEFAULT 0,
                     PRIMARY KEY (work_id, tool)
                 );
                 CREATE TABLE IF NOT EXISTS db_work_waste (
                     work_id TEXT NOT NULL,
                     name    TEXT NOT NULL,
                     n       INTEGER NOT NULL DEFAULT 0,
                     PRIMARY KEY (work_id, name)
                 );",
            ),
            Action::Columns(&[
                "ALTER TABLE db_work_spend_calls ADD COLUMN key TEXT NOT NULL DEFAULT ''",
                "ALTER TABLE db_work_spend_calls ADD COLUMN counted TEXT NOT NULL DEFAULT ''",
            ]),
        ],
    },
    Step {
        version: 13,
        release: "0.60.50",
        actions: &[Action::Sql(
            "CREATE TABLE IF NOT EXISTS db_work_closed (
                 work_id TEXT PRIMARY KEY,
                 how     TEXT NOT NULL,
                 at      INTEGER NOT NULL
             );",
        )],
    },
    // Gates as data (the Factory MuxAPI spec 1.4, 2): what an agent recorded
    // about one gate of one task, the history of those marks, and who watches a board's factory.
    Step {
        version: 14,
        release: "0.60.89",
        actions: &[
            Action::Sql(
                "CREATE TABLE IF NOT EXISTS db_factory_gate_marks (
                     board        TEXT NOT NULL,
                     gate         TEXT NOT NULL,
                     work_id      TEXT NOT NULL,
                     state        TEXT NOT NULL,
                     by_agent     TEXT NOT NULL,
                     at           INTEGER NOT NULL,
                     note         TEXT NOT NULL DEFAULT '',
                     evidence     TEXT NOT NULL DEFAULT '',
                     head_key     TEXT NOT NULL DEFAULT '',
                     quote_person TEXT NOT NULL DEFAULT '',
                     quote_text   TEXT NOT NULL DEFAULT '',
                     quote_at     INTEGER,
                     PRIMARY KEY (board, gate, work_id)
                 );
                 CREATE INDEX IF NOT EXISTS idx_factory_gate_marks_work ON db_factory_gate_marks (work_id);",
            ),
            Action::Sql(
                "CREATE TABLE IF NOT EXISTS db_factory_gate_history (
                     id       INTEGER PRIMARY KEY AUTOINCREMENT,
                     board    TEXT NOT NULL,
                     gate     TEXT NOT NULL,
                     work_id  TEXT NOT NULL,
                     event    TEXT NOT NULL,
                     by_agent TEXT NOT NULL DEFAULT '',
                     at       INTEGER NOT NULL,
                     note     TEXT NOT NULL DEFAULT '',
                     evidence TEXT NOT NULL DEFAULT '',
                     attested INTEGER NOT NULL DEFAULT 0
                 );
                 CREATE INDEX IF NOT EXISTS idx_factory_gate_history_gate ON db_factory_gate_history (board, gate, id);",
            ),
            Action::Sql(
                "CREATE TABLE IF NOT EXISTS db_factory_watches (
                     board      TEXT NOT NULL,
                     agent      TEXT NOT NULL,
                     agent_uid  TEXT NOT NULL DEFAULT '',
                     on_events  TEXT NOT NULL,
                     minutes    INTEGER,
                     wake       INTEGER NOT NULL DEFAULT 0,
                     created_at INTEGER NOT NULL,
                     PRIMARY KEY (board, agent)
                 );",
            ),
        ],
    },
    // A board's factory record and its change ledger (the Factory MuxAPI spec 1.2).
    Step {
        version: 15,
        release: "0.60.89",
        actions: &[Action::Sql(
            "CREATE TABLE IF NOT EXISTS db_factory_records (
                 board_id         TEXT PRIMARY KEY,
                 template         TEXT NOT NULL,
                 template_version INTEGER NOT NULL DEFAULT 1,
                 record           TEXT NOT NULL,
                 rev              INTEGER NOT NULL DEFAULT 1,
                 created_by       TEXT NOT NULL,
                 created_at       INTEGER NOT NULL,
                 updated_at       INTEGER NOT NULL
             );
             CREATE TABLE IF NOT EXISTS db_factory_changes (
                 id         TEXT PRIMARY KEY,
                 board_id   TEXT NOT NULL,
                 at         INTEGER NOT NULL,
                 actor      TEXT NOT NULL,
                 actor_kind TEXT NOT NULL,
                 kind       TEXT NOT NULL,
                 summary    TEXT NOT NULL,
                 patch      TEXT NOT NULL,
                 previous   TEXT NOT NULL,
                 undone_by  TEXT
             );
             CREATE INDEX IF NOT EXISTS idx_factory_changes_board ON db_factory_changes (board_id, at);",
        )],
    },
    // A stage's hold flag and work-in-progress limit (Factory operate). Empty `held_reason` means
    // the stage is not held. Claims and Tasks start read the flag; they do not rewrite each task.
    Step {
        version: 16,
        release: "0.60.90",
        actions: &[Action::Sql(
            "CREATE TABLE IF NOT EXISTS db_factory_stage_ops (
                 board        TEXT NOT NULL,
                 stage        TEXT NOT NULL,
                 held_reason  TEXT NOT NULL DEFAULT '',
                 wip          INTEGER,
                 age_limit_s  INTEGER,
                 enforce      INTEGER NOT NULL DEFAULT 0,
                 seat         TEXT NOT NULL DEFAULT '',
                 by_agent     TEXT NOT NULL DEFAULT '',
                 at           INTEGER NOT NULL DEFAULT 0,
                 PRIMARY KEY (board, stage)
             );",
        )],
    },
    // The gate and task each person's quote passed, so the same words pass no other (the Factory MuxAPI spec 2.3).
    Step {
        version: 17,
        release: "0.60.93",
        actions: &[Action::Sql(
            "CREATE TABLE IF NOT EXISTS db_factory_quote_uses (
                 quote_person TEXT NOT NULL,
                 quote_at     INTEGER NOT NULL,
                 quote_text   TEXT NOT NULL,
                 board        TEXT NOT NULL,
                 gate         TEXT NOT NULL,
                 work_id      TEXT NOT NULL,
                 at           INTEGER NOT NULL,
                 head_key     TEXT NOT NULL DEFAULT '',
                 spent        INTEGER NOT NULL DEFAULT 0,
                 PRIMARY KEY (quote_person, quote_at, quote_text)
             );",
        )],
    },
    // The commits notices and reports named for a linked pull request: the other columns hold only the last one.
    Step {
        version: 18,
        release: "0.60.97",
        actions: &[Action::Columns(&["ALTER TABLE db_work_card_prs ADD COLUMN named_heads TEXT NOT NULL DEFAULT '[]'"])],
    },
    // Who linked the pull request: the holder's id, written when they link it or hand it in. Empty before that.
    Step {
        version: 19,
        release: "0.60.101",
        actions: &[Action::Columns(&["ALTER TABLE db_work_card_prs ADD COLUMN linked_by TEXT NOT NULL DEFAULT ''"])],
    },
    // Where each task was and when, for its timeline: the history is trimmed and does not name the column.
    Step {
        version: 20,
        release: "0.60.105",
        actions: &[Action::Sql(
            "CREATE TABLE IF NOT EXISTS db_work_steps (
                 work_id TEXT NOT NULL,
                 at      INTEGER NOT NULL,
                 step    TEXT NOT NULL,
                 waiting INTEGER NOT NULL DEFAULT 0,
                 ended   INTEGER NOT NULL DEFAULT 0,
                 who     TEXT NOT NULL DEFAULT '',
                 rebuilt INTEGER NOT NULL DEFAULT 0,
                 PRIMARY KEY (work_id, at, step)
             );",
        )],
    },
    // Tasks added to a factory's board that wait to be started (`work_autostart.rs`). Any claim ends the wait, whoever
    // makes it, so one task is started once.
    Step {
        version: 21,
        release: "0.60.105",
        actions: &[Action::Sql(
            "CREATE TABLE IF NOT EXISTS db_work_autostart (
                 work_id  TEXT PRIMARY KEY,
                 board    TEXT NOT NULL,
                 why      TEXT NOT NULL DEFAULT '',
                 tried_at INTEGER NOT NULL DEFAULT 0,
                 sending  TEXT NOT NULL DEFAULT ''
             );
             CREATE TRIGGER IF NOT EXISTS db_work_autostart_claimed AFTER UPDATE OF state ON db_work_queue
                 WHEN NEW.state = 'claimed'
             BEGIN
                 DELETE FROM db_work_autostart WHERE work_id = NEW.id AND sending = '';
             END;",
        )],
    },
];

/// Refuse a file whose Kanban shape is newer than this build speaks, before anything is written —
/// the rule [`super::migrations::check_schema_compat`] applies to the stores' `user_version`.
pub(crate) fn check_before_open(conn: &Connection) -> Result<(), StoreError> {
    let found = version(conn)?;
    if found > KANBAN_SCHEMA_VERSION {
        tracing::warn!(
            db = "identity-store.db (kanban schema)",
            found,
            expected = KANBAN_SCHEMA_VERSION,
            "the Kanban schema is newer than this build — refusing to open. Upgrade AgentMux or switch channels."
        );
        return Err(StoreError::SchemaTooNew {
            db: "identity-store.db (kanban schema)".to_string(),
            found,
            expected: KANBAN_SCHEMA_VERSION,
        });
    }
    Ok(())
}

/// The shape the file holds; 0 for a file that has never been through this module (every released
/// build before it, and a fresh file).
fn version(conn: &Connection) -> Result<i64, StoreError> {
    if !crate::migrations::table_exists(conn, "db_kanban_schema")? {
        return Ok(0);
    }
    Ok(conn
        .query_row("SELECT version FROM db_kanban_schema WHERE id = 1", [], |r| r.get(0))
        .optional()?
        .unwrap_or(0))
}

/// Bring the Kanban's tables to [`KANBAN_SCHEMA_VERSION`] and stamp [`KANBAN_LOCK_VERSION`], in
/// one transaction. Idempotent: every statement is `IF NOT EXISTS` or a column skipped when present,
/// so it is safe on every open (and repairs a table a person's file lost, as the stores' own
/// schema does). Call after [`check_before_open`] approved the file.
///
/// Not for use inside a caller's transaction: it opens its own `BEGIN IMMEDIATE`.
pub(crate) fn apply(conn: &Connection) -> Result<(), StoreError> {
    // Read-only, and first: a file a newer build wrote is never altered. Callers that open the
    // store call this before the identity schema too, so a refusal writes nothing at all.
    check_before_open(conn)?;
    run(conn, KANBAN_SCHEMA_VERSION, KANBAN_LOCK_VERSION)
}

/// Run only the steps up to `upto`, and stamp `upto`, as the releases before the lock did. A
/// test's way to build a released file to upgrade from; never called by the build itself.
#[cfg(any(test, feature = "test-support"))]
pub(crate) fn apply_through(conn: &Connection, upto: i64) -> Result<(), StoreError> {
    run(conn, upto, upto)
}

fn run(conn: &Connection, upto: i64, stamp: i64) -> Result<(), StoreError> {
    conn.execute_batch("BEGIN IMMEDIATE;")?;
    let done = (|| -> Result<(), StoreError> {
        // Again, now that no one else can write: a newer build may have stamped the file since.
        check_before_open(conn)?;
        conn.execute_batch(VERSION_TABLE)?;
        for step in STEPS.iter().filter(|s| s.version <= upto) {
            for action in step.actions {
                match action {
                    Action::Sql(sql) => conn.execute_batch(sql)?,
                    Action::Columns(columns) => apply_additive_columns(conn, columns.iter().copied())?,
                }
            }
        }
        // A stamp up to `upto` covers only steps this build knows, so it is replaced by this
        // build's (0.60.97 stamped a step that only adds).
        conn.execute(
            "INSERT INTO db_kanban_schema (id, version) VALUES (1, ?1)
             ON CONFLICT(id) DO UPDATE SET version = excluded.version WHERE version <= ?2",
            params![stamp, upto],
        )?;
        Ok(())
    })();
    match done {
        Ok(()) => {
            conn.execute_batch("COMMIT;")?;
            Ok(())
        }
        Err(e) => {
            let _ = conn.execute_batch("ROLLBACK;");
            Err(e)
        }
    }
}

#[cfg(test)]
#[path = "work_schema_tests.rs"]
mod tests;
