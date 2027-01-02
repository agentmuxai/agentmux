// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
//! The Kanban side of the task queue (docs/specs/SPEC_WARDEN_KANBAN_2026_10_20.md).
//!
//! A task is still one `db_work_queue` row; this module adds what the board
//! needs beside it, in tables of its own so older builds on the same computer
//! (which share this store) never see them:
//!
//! - `db_work_cards`: one per task. Its short number (`#12`), the repository,
//!   branch and PR, the operator's order in the backlog (`rank`), whether a
//!   person must accept it, the agent's checklist, note and question, and who
//!   asked for it.
//! - `db_work_events`: the task's history, one row per move, note, question,
//!   answer or link.
//!
//! And the transitions the board adds to the queue's own (`work_queue.rs`):
//! hold and unhold (by the operator or an agent), a holder pausing its own
//! task, claiming one named task, assign, ask and answer, submit, accept and
//! send back, retry, and start (a claim made for an agent by the operator).
//! Each is one
//! conditional UPDATE, like the queue's, so it can't race another.

use rusqlite::{TransactionBehavior, params, OptionalExtension, Row};
use serde::{Deserialize, Serialize};

use super::store::Store;
use super::work_deps::{attach_after, AfterTask, WAITS_ON_UNFINISHED};
use super::work_queue::{row_to_item, work_state, ClaimFilter, HolderMatch, WorkItem, COLS};
use super::work_queue_holder::{holder_or_expired_update, holder_update};
use super::work_boards::{
    alloc_num, attach_boards, default_board_id, now_ms_clock, number_unboarded, parse_ref, resolve, BoardError,
};
use super::StoreError;

#[path = "work_board_match.rs"]
mod matching;
pub use matching::TaskMatch;

#[cfg(test)]
thread_local! {
    /// Runs once inside the next list's read transaction, after its reads: a test's stand-in for another process
    /// committing at that point.
    static DURING_LIST_READ: std::cell::RefCell<Option<Box<dyn FnOnce()>>> = const { std::cell::RefCell::new(None) };
}

/// The cards' and their history's tables are created and migrated by [`super::work_schema`]
/// (versioned, ordered steps), with the rest of the Kanban's.

/// How long a finished task's history is kept after it last changed.
pub const EVENTS_RETENTION_MS: i64 = 30 * 24 * 60 * 60 * 1000;

/// Who asked for a task (`requested_by_kind`).
pub mod requested {
    /// The operator: in the Kanban, or by a message that started (or joined)
    /// the turn in which an agent filed it.
    pub const OPERATOR: &str = "operator";
    /// Another agent's message started that turn.
    pub const AGENT: &str = "agent";
    /// A schedule, a service notice or AgentMux itself.
    pub const OTHER: &str = "other";
    /// srv couldn't tell (the call carried no agent token).
    pub const UNKNOWN: &str = "unknown";
}

/// One step of a task's checklist; `status` is `pending`, `in_progress` or
/// `completed`, as the providers write it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChecklistItem {
    pub text: String,
    pub status: String,
}

impl WorkCard {
    /// How a message names the task: `#12` on the default board, else `work#12`.
    pub fn name(&self) -> String {
        if self.task_ref.is_empty() { format!("#{}", self.num) } else { self.task_ref.clone() }
    }

    /// The `id` an agent passes to `Tasks`: the bare number on the default board, else `work#12`.
    pub fn id_arg(&self) -> String {
        self.name().trim_start_matches('#').to_string()
    }
}

/// The board's fields of one task.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct WorkCard {
    /// The task's number on its board (`#12`, or `work#12` off the default board): what people
    /// and agents say. The store's own key for the card is not shown.
    pub num: i64,
    /// The board it is on: its id, its slug, and how its ref is written (`#12` or `work#12`).
    #[serde(default)]
    pub board_id: String,
    #[serde(default)]
    pub board: String,
    #[serde(default)]
    pub task_ref: String,
    pub repo: String,
    pub branch: String,
    pub pr_url: String,
    /// The operator's order in the backlog, in `created_at` units; `None`
    /// means by when it was filed.
    pub rank: Option<f64>,
    pub review_required: bool,
    pub checklist: Vec<ChecklistItem>,
    /// The holder's open question while the task is `blocked`.
    pub question: String,
    /// The holder's last progress note.
    pub note: String,
    /// Who asked: the operator, or the agent whose message started the turn.
    pub requested_by: String,
    /// One of [`requested`].
    pub requested_by_kind: String,
    /// The operator's own words, when an agent filed the task during a turn
    /// the operator started.
    pub request_text: String,
    /// The agent that wrote the task down (empty when the operator did).
    pub filed_by: String,
    pub last_reminded_at: Option<i64>,
    pub updated_at: i64,
    /// The tasks this one starts after (`work_deps.rs`), finished or not.
    #[serde(default)]
    pub after: Vec<AfterTask>,
    /// The tasks that start after this one, finished or not.
    #[serde(default)]
    pub followers: Vec<AfterTask>,
    /// What GitHub said about its PR: merged when, released in which
    /// release (`work_prs.rs`). `None` until srv has looked.
    #[serde(default)]
    pub pr: Option<super::work_prs::WorkPr>,
    /// Every pull request of the card, newest first (`work_card_prs.rs`); `pr_url` is the newest open one.
    #[serde(default)]
    pub prs: Vec<super::work_card_prs::WorkCardPr>,
    /// What those add up to: how many are open and merged, and whether the card is waiting on its holder.
    #[serde(default)]
    pub pr_rollup: super::work_card_prs::PrRollup,
    /// The path of the document it wrote (`links.doc`), empty when none.
    #[serde(default)]
    pub doc: String,
    /// The files it carries and the UI-change flag (`work_media.rs`).
    #[serde(default)]
    pub media: super::work_media::MediaSummary,
    /// What the task's agents used, counted by srv (`work_spend.rs`); absent from an older srv.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tokens: Option<super::work_spend::CardTokens>,
    /// Its "done means" points and where they stand (`work_done.rs`); absent for a card without any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub done: Option<super::work_done::CardDone>,
}

/// A task as the board shows it: the queue row and its card.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BoardTask {
    #[serde(flatten)]
    pub item: WorkItem,
    pub card: WorkCard,
}

/// One line of a task's history.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkEvent {
    pub id: i64,
    pub work_id: String,
    pub at: i64,
    /// Who: an agent's name, `operator`, or `agentmux`.
    pub actor: String,
    /// `agent`, `operator`, `system`, or `delegate` (an agent deciding on a
    /// task in review).
    pub actor_kind: String,
    /// `created`, `filed_for_later`, `claimed`, `started`, `held`, `unheld`,
    /// `assigned`, `ranked`, `edited`, `updated`, `asked`, `answered`,
    /// `submitted`, `completed`, `accepted`, `sent_back`, `released`,
    /// `expired`, `cancelled`, `retried`, `linked`, `reminded`, `tracked`.
    pub kind: String,
    pub from_state: String,
    pub to_state: String,
    pub body: String,
}

/// What a card is created with. Everything else starts empty.
#[derive(Debug, Clone, Default)]
pub struct NewCard {
    /// The id of the board it is filed on (`Store::work_board_resolve`); empty means the default.
    pub board: String,
    pub repo: String,
    pub branch: String,
    pub review_required: bool,
    pub requested_by: String,
    pub requested_by_kind: String,
    pub request_text: String,
    pub filed_by: String,
}

/// The card fields an agent's `update` or `submit` may set; `None` leaves one
/// as it is.
#[derive(Debug, Clone, Default)]
pub struct CardUpdate {
    pub note: Option<String>,
    pub checklist: Option<Vec<ChecklistItem>>,
    pub branch: Option<String>,
    pub pr_url: Option<String>,
    /// Where `pr_url` came from, for the card's list of pull requests (`work_card_prs.rs`): the holder when
    /// `None`.
    pub pr_source: Option<super::work_card_prs::PrSource>,
    /// Who linked `pr_url`: their id. `None` leaves the row's id alone. An empty string is stored as a value
    /// no agent has, so the row cannot pass for one from before the column.
    pub pr_by: Option<String>,
    /// An annotate records `pr_by` only when the row has none yet. A holder's own link and a hand-in replace it.
    pub pr_by_keep: bool,
    /// The path of the document the task wrote (`db_work_docs`).
    pub doc: Option<String>,
}

pub(super) const CARD_COLS: &str = "c.board_num AS num, c.board_id, c.repo, c.branch, c.pr_url, c.rank, c.review_required, c.checklist, \
                         c.question, c.note, c.requested_by, c.requested_by_kind, c.request_text, \
                         c.filed_by, c.last_reminded_at, c.updated_at";

pub(super) fn row_to_card(row: &Row) -> rusqlite::Result<WorkCard> {
    let checklist: String = row.get("checklist")?;
    Ok(WorkCard {
        num: row.get("num")?,
        board_id: row.get("board_id")?,
        board: String::new(),
        task_ref: String::new(),
        repo: row.get("repo")?,
        branch: row.get("branch")?,
        pr_url: row.get("pr_url")?,
        rank: row.get("rank")?,
        review_required: row.get::<_, i64>("review_required")? != 0,
        checklist: serde_json::from_str(&checklist).unwrap_or_default(),
        question: row.get("question")?,
        note: row.get("note")?,
        requested_by: row.get("requested_by")?,
        requested_by_kind: row.get("requested_by_kind")?,
        request_text: row.get("request_text")?,
        filed_by: row.get("filed_by")?,
        last_reminded_at: row.get("last_reminded_at")?,
        updated_at: row.get("updated_at")?,
        after: Vec::new(),
        followers: Vec::new(),
        pr: None,
        prs: Vec::new(),
        pr_rollup: Default::default(),
        doc: String::new(),
        media: Default::default(),
        tokens: None,
        done: None,
    })
}

fn row_to_event(row: &Row) -> rusqlite::Result<WorkEvent> {
    Ok(WorkEvent {
        id: row.get("id")?,
        work_id: row.get("work_id")?,
        at: row.get("at")?,
        actor: row.get("actor")?,
        actor_kind: row.get("actor_kind")?,
        kind: row.get("kind")?,
        from_state: row.get("from_state")?,
        to_state: row.get("to_state")?,
        body: row.get("body")?,
    })
}

/// The queue's columns, qualified for a join with `db_work_cards c`.
pub(super) fn q_cols() -> String {
    COLS.split(',').map(|c| format!("q.{}", c.trim())).collect::<Vec<_>>().join(", ")
}

/// The card of `work_id`, made on the default board when it has none. Returns its number there.
pub(super) fn ensure_card(conn: &rusqlite::Connection, work_id: &str, now_ms: i64) -> Result<i64, StoreError> {
    let existing: Option<i64> =
        conn.query_row("SELECT board_num FROM db_work_cards WHERE work_id = ?1", params![work_id], |r| r.get(0)).optional()?;
    if let Some(n) = existing {
        return Ok(n);
    }
    let board = default_board_id(conn)?;
    let n = alloc_num(conn, &board)?;
    conn.execute(
        "INSERT INTO db_work_cards (work_id, updated_at, board_id, board_num) VALUES (?1, ?2, ?3, ?4)",
        params![work_id, now_ms, board, n],
    )?;
    Ok(n)
}

/// A transition's result: the task's state before, and after.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Moved {
    pub from: String,
    pub to: String,
}

impl Store {
    /// The card of `work_id`, created empty when the task has none (a task an
    /// older build enqueued). Returns its number.
    pub fn work_card_ensure(&self, work_id: &str, now_ms: i64) -> Result<i64, StoreError> {
        let conn = self.conn().lock().unwrap();
        number_unboarded(&conn)?;
        ensure_card(&conn, work_id, now_ms)
    }

    /// Create the card of a task just enqueued, or fill the empty one a claim
    /// or a list made for it meanwhile (`work_card_ensure`). Returns its number.
    pub fn work_card_create(&self, work_id: &str, card: &NewCard, now_ms: i64) -> Result<i64, StoreError> {
        let mut conn = self.conn().lock().unwrap();
        number_unboarded(&conn)?;
        // One transaction: another AgentMux must never see the task waiting to be started without its card.
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let want = if card.board.is_empty() { default_board_id(&tx)? } else { card.board.clone() };
        // A card a claim or list made first (on the default board) keeps its number only if it is
        // on the board asked for; else it takes the next number there.
        let existing: Option<(String, i64)> = tx
            .query_row("SELECT board_id, board_num FROM db_work_cards WHERE work_id = ?1", params![work_id], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })
            .optional()?;
        let board_num = match existing {
            Some((board, n)) if board == want => n,
            _ => alloc_num(&tx, &want)?,
        };
        super::work_autostart::add(&tx, work_id, &want)?;
        tx.execute(
            "INSERT INTO db_work_cards
                (work_id, repo, branch, review_required, requested_by, requested_by_kind,
                 request_text, filed_by, updated_at, board_id, board_num)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)
             ON CONFLICT(work_id) DO UPDATE SET
                repo = excluded.repo, branch = excluded.branch, review_required = excluded.review_required,
                requested_by = excluded.requested_by, requested_by_kind = excluded.requested_by_kind,
                request_text = excluded.request_text, filed_by = excluded.filed_by, updated_at = excluded.updated_at,
                board_id = excluded.board_id, board_num = excluded.board_num",
            params![
                work_id,
                card.repo,
                card.branch,
                card.review_required as i64,
                card.requested_by,
                card.requested_by_kind,
                card.request_text,
                card.filed_by,
                now_ms,
                want,
                board_num
            ],
        )?;
        tx.commit()?;
        Ok(board_num)
    }

    /// Whether `filer` has filed a task since `since_ms` (a turn's start): by the time the task was enqueued, on any board.
    pub fn work_card_filed_since(&self, filer: &str, since_ms: i64) -> Result<bool, StoreError> {
        let conn = self.conn().lock().unwrap();
        let found = conn
            .query_row(
                "SELECT 1 FROM db_work_cards c JOIN db_work_queue q ON q.id = c.work_id
                  WHERE c.filed_by = ?1 AND q.created_at >= ?2 LIMIT 1",
                params![filer, since_ms],
                |_| Ok(()),
            )
            .optional()?;
        Ok(found.is_some())
    }

    /// The task with this id or ref: `#12` or `12` (on the default board), or `work#12`.
    pub fn work_board_get(&self, id_or_ref: &str) -> Result<Option<BoardTask>, StoreError> {
        let key = id_or_ref.trim();
        let conn = self.conn().lock().unwrap();
        number_unboarded(&conn)?;
        let (board_id, num) = match parse_ref(key) {
            Some((slug, n)) => match resolve(&conn, slug.as_deref(), now_ms_clock()) {
                Ok(b) => (b.id, n),
                Err(BoardError::Store(e)) => return Err(e),
                Err(BoardError::Refused(_)) => (String::new(), -1),
            },
            None => (String::new(), -1),
        };
        let sql = format!(
            "SELECT {q}, {CARD_COLS} FROM db_work_queue q JOIN db_work_cards c ON c.work_id = q.id
              WHERE q.id = ?1 OR (c.board_id = ?2 AND c.board_num = ?3)
              ORDER BY (q.id = ?1) DESC",
            q = q_cols()
        );
        let Some(t) = conn
            .query_row(&sql, params![key, board_id, num], |r| Ok(BoardTask { item: row_to_item(r)?, card: row_to_card(r)? }))
            .optional()?
        else {
            return Ok(None);
        };
        let mut one = [t];
        attach_boards(&conn, &mut one)?;
        attach_after(&conn, &mut one)?;
        super::work_prs::attach_prs(&conn, &mut one)?;
        super::work_card_prs::attach_card_prs(&conn, &mut one)?;
        super::work_done::attach_done(&conn, &mut one)?;
        super::work_media::attach_media(&conn, &mut one)?;
        super::work_spend::attach_tokens(&conn, &mut one)?;
        let [t] = one;
        Ok(Some(t))
    }

    /// The rows changed at or since `since_ms` (by queue or card update), among the tasks the list shows, and the
    /// newest update time read under the same connection lock so an incremental read cannot skip a concurrent write.
    pub fn work_board_list_since_in(
        &self,
        board_id: Option<&str>,
        finished_since_ms: i64,
        since_ms: i64,
        limit: usize,
        now_ms: i64,
    ) -> Result<(Vec<BoardTask>, i64, i64), StoreError> {
        let conn = self.conn().lock().unwrap();
        // These can write, so they come before the read transaction: one that has read and then writes is refused at
        // once (SQLITE_BUSY_SNAPSHOT) when another process committed in between.
        number_unboarded(&conn)?;
        let mut stmt =
            conn.prepare("SELECT id FROM db_work_queue WHERE id NOT IN (SELECT work_id FROM db_work_cards) ORDER BY created_at")?;
        let missing = stmt.query_map([], |r| r.get::<_, String>(0))?.collect::<Result<Vec<_>, _>>()?;
        drop(stmt);
        for id in &missing {
            ensure_card(&conn, id, now_ms)?;
        }
        // One read transaction gives the changed rows and the full-window count the same snapshot: a writer in
        // another process committing between two autocommit SELECTs used to make the client think a row vanished
        // and resync the whole board.
        let tx = conn.unchecked_transaction()?;
        let sql = format!(
            "SELECT {q}, {CARD_COLS} FROM db_work_queue q JOIN db_work_cards c ON c.work_id = q.id
              WHERE (q.state NOT IN ('{done}', '{cancelled}', '{failed}') OR q.updated_at >= ?1)
                AND (
                    q.updated_at >= ?4 OR c.updated_at >= ?4
                    -- A claimed task's holder state (working/waiting/out of quota) rides in the answer's `agents`
                    -- list and is re-linked on the client, so unchanged claimed rows are not resent on every delta.
                    OR EXISTS (
                        SELECT 1 FROM db_work_deps d JOIN db_work_queue p ON p.id = d.after_id
                         WHERE d.work_id = q.id AND p.updated_at >= ?4
                    )
                    OR EXISTS (
                        SELECT 1 FROM db_work_deps d JOIN db_work_cards pc ON pc.work_id = d.after_id
                         WHERE d.work_id = q.id AND pc.updated_at >= ?4
                    )
                )
                AND (?3 = '' OR c.board_id = ?3)
                AND (q.state NOT IN ('{done}', '{cancelled}', '{failed}') OR q.id IN (
                    SELECT f.id FROM db_work_queue f JOIN db_work_cards fc ON fc.work_id = f.id
                     WHERE f.state IN ('{done}', '{cancelled}', '{failed}') AND f.updated_at >= ?1
                       AND (?3 = '' OR fc.board_id = ?3)
                     ORDER BY f.updated_at DESC LIMIT ?2))
              ORDER BY q.updated_at DESC",
            q = q_cols(),
            done = work_state::DONE,
            cancelled = work_state::CANCELLED,
            failed = work_state::FAILED,
        );
        let mut stmt = tx.prepare(&sql)?;
        let rows = stmt.query_map(params![finished_since_ms, limit as i64, board_id.unwrap_or(""), since_ms], |r| {
            Ok(BoardTask { item: row_to_item(r)?, card: row_to_card(r)? })
        })?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r?);
        }
        attach_boards(&tx, &mut out)?;
        attach_after(&tx, &mut out)?;
        super::work_prs::attach_prs(&tx, &mut out)?;
        super::work_card_prs::attach_card_prs(&tx, &mut out)?;
        super::work_done::attach_done(&tx, &mut out)?;
        super::work_media::attach_media(&tx, &mut out)?;
        let q: i64 = tx.query_row("SELECT COALESCE(MAX(updated_at), 0) FROM db_work_queue", [], |r| r.get(0))?;
        let c: i64 = tx.query_row("SELECT COALESCE(MAX(updated_at), 0) FROM db_work_cards", [], |r| r.get(0))?;
        // The full-list count read under this same connection lock and snapshot as the changed rows: a task created
        // or purged between two separate queries made the client think a row vanished and resync the whole board.
        let total = super::work_board_counts::count_window(&tx, board_id, finished_since_ms, limit)?;
        #[cfg(test)]
        if let Some(commit_elsewhere) = DURING_LIST_READ.take() {
            commit_elsewhere();
        }
        drop(stmt);
        tx.commit()?;
        // After the read transaction, for the reason above: this records how a cancelled or failed task ended.
        super::work_spend::attach_tokens(&conn, &mut out)?;
        Ok((out, q.max(c), total))
    }

    /// Finished tasks (done, cancelled, failed) last changed before the `(before_ms, before_id)` cursor (or before
    /// `before_ms` when no id is given), newest first, at most `limit`; the bool says whether older finished tasks
    /// remain after this page. The tie-breaker on `id` means rows sharing one millisecond are paged, never skipped.
    pub fn work_board_finished_before(
        &self,
        board_id: Option<&str>,
        before_ms: i64,
        before_id: Option<&str>,
        limit: usize,
        now_ms: i64,
    ) -> Result<(Vec<BoardTask>, bool), StoreError> {
        let conn = self.conn().lock().unwrap();
        number_unboarded(&conn)?;
        let mut stmt =
            conn.prepare("SELECT id FROM db_work_queue WHERE id NOT IN (SELECT work_id FROM db_work_cards) ORDER BY created_at")?;
        let missing = stmt.query_map([], |r| r.get::<_, String>(0))?.collect::<Result<Vec<_>, _>>()?;
        drop(stmt);
        for id in &missing {
            ensure_card(&conn, id, now_ms)?;
        }
        let cursor = match before_id {
            Some(_) => "q.updated_at < ?1 OR (q.updated_at = ?1 AND q.id < ?4)",
            None => "q.updated_at < ?1",
        };
        let sql = format!(
            "SELECT {q}, {CARD_COLS} FROM db_work_queue q JOIN db_work_cards c ON c.work_id = q.id
              WHERE q.state IN ('{done}', '{cancelled}', '{failed}')
                AND ({cursor})
                AND (?3 = '' OR c.board_id = ?3)
              ORDER BY q.updated_at DESC, q.id DESC
              LIMIT ?2",
            q = q_cols(),
            cursor = cursor,
            done = work_state::DONE,
            cancelled = work_state::CANCELLED,
            failed = work_state::FAILED,
        );
        let mut stmt = conn.prepare(&sql)?;
        let mut out = Vec::new();
        if let Some(before_id) = before_id {
            let rows = stmt.query_map(params![before_ms, (limit + 1) as i64, board_id.unwrap_or(""), before_id], |r| {
                Ok(BoardTask { item: row_to_item(r)?, card: row_to_card(r)? })
            })?;
            for r in rows {
                out.push(r?);
            }
        } else {
            let rows = stmt.query_map(params![before_ms, (limit + 1) as i64, board_id.unwrap_or("")], |r| {
                Ok(BoardTask { item: row_to_item(r)?, card: row_to_card(r)? })
            })?;
            for r in rows {
                out.push(r?);
            }
        }
        let more = out.len() > limit;
        out.truncate(limit);
        attach_boards(&conn, &mut out)?;
        attach_after(&conn, &mut out)?;
        super::work_prs::attach_prs(&conn, &mut out)?;
        super::work_card_prs::attach_card_prs(&conn, &mut out)?;
        super::work_done::attach_done(&conn, &mut out)?;
        super::work_media::attach_media(&conn, &mut out)?;
        super::work_spend::attach_tokens(&conn, &mut out)?;
        Ok((out, more))
    }

    /// Whether any finished task last changed before `before_ms` (for the "show older" control).
    pub fn work_board_has_finished_before(&self, board_id: Option<&str>, before_ms: i64) -> Result<bool, StoreError> {
        let conn = self.conn().lock().unwrap();
        let sql = format!(
            "SELECT EXISTS(
                SELECT 1 FROM db_work_queue q JOIN db_work_cards c ON c.work_id = q.id
                WHERE q.state IN ('{done}', '{cancelled}', '{failed}')
                  AND q.updated_at < ?1
                  AND (?2 = '' OR c.board_id = ?2)
             )",
            done = work_state::DONE,
            cancelled = work_state::CANCELLED,
            failed = work_state::FAILED,
        );
        let found: i64 = conn.query_row(&sql, params![before_ms, board_id.unwrap_or("")], |r| r.get(0))?;
        Ok(found != 0)
    }

    /// Every task held under a lease (state `claimed`), with its card, on every board and with no row limit: who holds
    /// what, for the quiet watch. Without the board's attachments (after, PR, media), which it does not read.
    pub fn work_claimed_list(&self, now_ms: i64) -> Result<Vec<BoardTask>, StoreError> {
        let conn = self.conn().lock().unwrap();
        number_unboarded(&conn)?;
        let mut stmt = conn.prepare(
            "SELECT id FROM db_work_queue WHERE state = 'claimed' AND id NOT IN (SELECT work_id FROM db_work_cards)",
        )?;
        let missing = stmt.query_map([], |r| r.get::<_, String>(0))?.collect::<Result<Vec<_>, _>>()?;
        drop(stmt);
        for id in &missing {
            ensure_card(&conn, id, now_ms)?;
        }
        let sql = format!(
            "SELECT {q}, {CARD_COLS} FROM db_work_queue q JOIN db_work_cards c ON c.work_id = q.id WHERE q.state = '{claimed}'",
            q = q_cols(),
            claimed = work_state::CLAIMED,
        );
        let mut stmt = conn.prepare(&sql)?;
        let rows = stmt.query_map([], |r| Ok(BoardTask { item: row_to_item(r)?, card: row_to_card(r)? }))?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r?);
        }
        Ok(out)
    }

    /// The newest change to any task, for a board in another instance that
    /// didn't hear the event (`0` when there are none).
    pub fn work_board_stamp(&self) -> Result<i64, StoreError> {
        let conn = self.conn().lock().unwrap();
        let q: i64 = conn.query_row("SELECT COALESCE(MAX(updated_at), 0) FROM db_work_queue", [], |r| r.get(0))?;
        let c: i64 = conn.query_row("SELECT COALESCE(MAX(updated_at), 0) FROM db_work_cards", [], |r| r.get(0))?;
        Ok(q.max(c))
    }

    /// The tasks waiting for this agent (open, targeted at it by UID or by
    /// name, claimable now, on a board it sees), in the order it will take them: the claim's
    /// order (§6.5).
    pub fn work_board_waiting_for(&self, agent_id: &str, uid: &str, limit: usize, now_ms: i64) -> Result<Vec<BoardTask>, StoreError> {
        let conn = self.conn().lock().unwrap();
        let sql = format!(
            "SELECT {q}, {CARD_COLS} FROM db_work_queue q JOIN db_work_cards c ON c.work_id = q.id
              WHERE q.state = '{open}' AND q.attempts < q.max_attempts
                AND (q.not_before IS NULL OR q.not_before <= ?4)
                AND NOT {WAITS_ON_UNFINISHED}
                AND {hold}
                AND ((q.target_agent_uid <> '' AND q.target_agent_uid = ?2)
                     OR (q.target_agent_uid = '' AND q.target_agent <> '' AND q.target_agent = ?1))
                AND {visible}
              ORDER BY q.priority DESC, COALESCE(c.rank, q.created_at) ASC
              LIMIT ?3",
            q = q_cols(),
            open = work_state::OPEN,
            hold = super::work_factory_stages::hold_exclusion_sql("q"),
            visible = super::work_boards::card_visible_to_agent("?1", "?2"),
        );
        let mut stmt = conn.prepare(&sql)?;
        let rows = stmt.query_map(params![agent_id, uid, limit as i64, now_ms], |r| {
            Ok(BoardTask { item: row_to_item(r)?, card: row_to_card(r)? })
        })?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r?);
        }
        attach_boards(&conn, &mut out)?;
        Ok(out)
    }

    /// Add one line to a task's history.
    pub fn work_event_add(&self, ev: &WorkEvent) -> Result<(), StoreError> {
        let conn = self.conn().lock().unwrap();
        conn.execute(
            "INSERT INTO db_work_events (work_id, at, actor, actor_kind, kind, from_state, to_state, body)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![ev.work_id, ev.at, ev.actor, ev.actor_kind, ev.kind, ev.from_state, ev.to_state, ev.body],
        )?;
        // A task sent back is a round of rework, counted as it happens: the history is trimmed later.
        if ev.kind == "sent_back" {
            super::work_waste::round_in(&conn, &ev.work_id, super::work_waste::round::REWORK, &ev.at.to_string(), ev.at)?;
        }
        Ok(())
    }

    /// The id of the task `agent` held at `at_ms`: the latest one it took by then that nothing had ended (completed,
    /// submitted and not sent back to it, released, handed back, paused, expired, cancelled, given to another agent or
    /// taken back) before `at_ms`. An agent took a
    /// task when it claimed it (the agent is the line's actor), or when the board started it on the agent or began
    /// tracking its work (the operator is the actor, and the line's text names the agent). What the Audit links a row
    /// to. The history is kept 30 days after a task finishes, so an older row has none.
    pub fn work_held_at(&self, agent: &str, at_ms: i64) -> Result<Option<String>, StoreError> {
        Ok(self.work_holds_at(agent, at_ms)?.into_iter().next())
    }

    /// Every task `agent` held at `at_ms` (see [`work_held_at`](Self::work_held_at) for what holding is), the one it
    /// took last first: more than one means the agent held several at once.
    pub fn work_holds_at(&self, agent: &str, at_ms: i64) -> Result<Vec<String>, StoreError> {
        let conn = self.conn().lock().unwrap();
        let mut stmt = conn.prepare(
            "WITH took AS (
                   SELECT id, work_id, at FROM db_work_events
                    WHERE kind = 'claimed' AND actor = ?1 COLLATE NOCASE AND at <= ?2
                   UNION ALL
                   SELECT id, work_id, at FROM db_work_events
                    WHERE kind = 'started' AND body = ('on ' || ?1) COLLATE NOCASE AND at <= ?2
                   UNION ALL
                   SELECT id, work_id, at FROM db_work_events
                    WHERE kind = 'tracked' AND body = (?1 || '''s work') COLLATE NOCASE AND at <= ?2
                 )
                 SELECT t.work_id FROM took t
                  WHERE NOT EXISTS (SELECT 1 FROM db_work_events x
                                     WHERE x.work_id = t.work_id AND x.at > t.at AND x.at <= ?2
                                       AND (x.kind IN ('completed', 'released', 'handed_back', 'expired', 'cancelled',
                                                       'assigned', 'reassigned', 'taken_back')
                                            OR (x.kind = 'held' AND x.from_state = 'claimed')
                                            OR (x.kind = 'submitted' AND NOT EXISTS (
                                                    SELECT 1 FROM db_work_events b
                                                     WHERE b.work_id = t.work_id AND b.kind = 'sent_back' AND b.to_state = 'claimed'
                                                       AND b.at >= x.at AND b.at <= ?2))))
                  ORDER BY t.at DESC, t.id DESC",
        )?;
        let rows = stmt.query_map(params![agent, at_ms], |r| r.get::<_, String>(0))?;
        let mut out: Vec<String> = Vec::new();
        for id in rows {
            let id = id?;
            if !out.contains(&id) {
                out.push(id);
            }
        }
        Ok(out)
    }

    /// A task's history, oldest first (the newest `limit`).
    pub fn work_events(&self, work_id: &str, limit: usize) -> Result<Vec<WorkEvent>, StoreError> {
        let conn = self.conn().lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT * FROM (SELECT id, work_id, at, actor, actor_kind, kind, from_state, to_state, body
                              FROM db_work_events WHERE work_id = ?1 ORDER BY at DESC, id DESC LIMIT ?2)
              ORDER BY at ASC, id ASC",
        )?;
        let rows = stmt.query_map(params![work_id, limit as i64], row_to_event)?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r?);
        }
        Ok(out)
    }

    /// Forget the history of tasks finished more than [`EVENTS_RETENTION_MS`]
    /// ago. Returns how many lines went.
    pub fn work_events_prune(&self, now_ms: i64) -> Result<usize, StoreError> {
        let conn = self.conn().lock().unwrap();
        Ok(conn.execute(
            &format!(
                "DELETE FROM db_work_events WHERE work_id IN (
                    SELECT id FROM db_work_queue
                     WHERE state IN ('{done}', '{cancelled}', '{failed}') AND updated_at < ?1)",
                done = work_state::DONE,
                cancelled = work_state::CANCELLED,
                failed = work_state::FAILED,
            ),
            params![now_ms - EVENTS_RETENTION_MS],
        )?)
    }

    /// Set the card fields an agent's `update` or `submit` carries.
    pub fn work_card_update(&self, work_id: &str, u: &CardUpdate, now_ms: i64) -> Result<(), StoreError> {
        let checklist = u.checklist.as_ref().map(|c| serde_json::to_string(c).unwrap_or_default());
        let mut conn = self.conn().lock().unwrap();
        let tx = conn.transaction()?;
        // A different PR: what was learned about the old one (its merge, its
        // release) isn't this one's.
        if let Some(pr) = &u.pr_url {
            tx.execute(
                "DELETE FROM db_work_prs WHERE work_id = ?1
                   AND EXISTS (SELECT 1 FROM db_work_cards WHERE work_id = ?1 AND pr_url <> ?2)",
                params![work_id, pr],
            )?;
        }
        tx.execute(
            "UPDATE db_work_cards
                SET note = COALESCE(?2, note),
                    checklist = COALESCE(?3, checklist),
                    branch = COALESCE(?4, branch),
                    pr_url = COALESCE(?5, pr_url),
                    updated_at = ?6
              WHERE work_id = ?1",
            params![work_id, u.note, checklist, u.branch, u.pr_url, now_ms],
        )?;
        // The address is a pull request of the card too: the list carries it (and keeps the ones before it).
        if let Some(pr) = &u.pr_url {
            let repo: Option<String> =
                tx.query_row("SELECT repo FROM db_work_cards WHERE work_id = ?1", params![work_id], |r| r.get(0)).optional()?;
            if let Some((repo, number)) = super::work_card_prs::parse_pr_ref(pr, repo.as_deref().unwrap_or("")) {
                let source = u.pr_source.unwrap_or(super::work_card_prs::PrSource::Holder);
                super::work_card_prs::link_in(&tx, work_id, &repo, number, source, u.pr_by.as_deref(), u.pr_by_keep, now_ms)?;
            }
        }
        tx.commit()?;
        drop(conn);
        if let Some(doc) = &u.doc {
            self.work_doc_set(work_id, doc, now_ms)?;
        }
        Ok(())
    }

    /// Set a card's question (`""` clears it).
    pub fn work_card_set_question(&self, work_id: &str, question: &str, now_ms: i64) -> Result<(), StoreError> {
        let conn = self.conn().lock().unwrap();
        conn.execute(
            "UPDATE db_work_cards SET question = ?2, updated_at = ?3 WHERE work_id = ?1",
            params![work_id, question, now_ms],
        )?;
        Ok(())
    }

    /// The operator's edits to a card: its order in the backlog, whether it
    /// needs review, its repository. `None` leaves one as it is.
    pub fn work_card_edit(
        &self,
        work_id: &str,
        rank: Option<f64>,
        review_required: Option<bool>,
        repo: Option<&str>,
        filed_by: Option<&str>,
        now_ms: i64,
    ) -> Result<(), StoreError> {
        let conn = self.conn().lock().unwrap();
        conn.execute(
            "UPDATE db_work_cards
                SET rank = COALESCE(?2, rank),
                    review_required = COALESCE(?3, review_required),
                    repo = COALESCE(?4, repo),
                    filed_by = COALESCE(?5, filed_by),
                    updated_at = ?6
              WHERE work_id = ?1",
            params![work_id, rank, review_required.map(|b| b as i64), repo, filed_by, now_ms],
        )?;
        Ok(())
    }

    /// Record that the waiting tasks of an agent were named in a reminder.
    pub fn work_cards_mark_reminded(&self, work_ids: &[String], now_ms: i64) -> Result<(), StoreError> {
        let conn = self.conn().lock().unwrap();
        for id in work_ids {
            conn.execute(
                "UPDATE db_work_cards SET last_reminded_at = ?2 WHERE work_id = ?1",
                params![id, now_ms],
            )?;
        }
        Ok(())
    }

    /// The operator's edits to the task itself. `None` leaves a field as it is.
    pub fn work_task_edit(
        &self,
        work_id: &str,
        title: Option<&str>,
        payload: Option<&str>,
        kind: Option<&str>,
        priority: Option<i64>,
        now_ms: i64,
    ) -> Result<bool, StoreError> {
        let conn = self.conn().lock().unwrap();
        Ok(conn.execute(
            "UPDATE db_work_queue
                SET title = COALESCE(?2, title), payload = COALESCE(?3, payload),
                    kind = COALESCE(?4, kind), priority = COALESCE(?5, priority), updated_at = ?6
              WHERE id = ?1",
            params![work_id, title, payload, kind, priority, now_ms],
        )? > 0)
    }

    /// A one-statement state change: `from` (any of) to `to`, with `set`
    /// (extra assignments) applied. Returns the state it moved from.
    fn work_move(
        &self,
        work_id: &str,
        from: &[&str],
        to: &str,
        set: &str,
        extra: &[&dyn rusqlite::ToSql],
        now_ms: i64,
    ) -> Result<Option<Moved>, StoreError> {
        let conn = self.conn().lock().unwrap();
        let before: Option<String> = conn
            .query_row("SELECT state FROM db_work_queue WHERE id = ?1", params![work_id], |r| r.get(0))
            .optional()?;
        let Some(before) = before else { return Ok(None) };
        if !from.contains(&before.as_str()) {
            return Ok(None);
        }
        let set = if set.is_empty() { String::new() } else { format!(", {set}") };
        let sql = format!(
            "UPDATE db_work_queue SET state = ?1, updated_at = MAX(updated_at, ?2), expired_holder = '', expired_holder_uid = ''{set} WHERE id = ?3 AND state = ?4"
        );
        let mut binds: Vec<&dyn rusqlite::ToSql> = vec![&to, &now_ms, &work_id, &before];
        binds.extend_from_slice(extra);
        let n = conn.execute(&sql, binds.as_slice())?;
        Ok((n > 0).then(|| Moved { from: before, to: to.to_string() }))
    }

    /// Put a waiting task on hold, so no agent takes it.
    pub fn work_hold(&self, work_id: &str, now_ms: i64) -> Result<Option<Moved>, StoreError> {
        self.work_move(work_id, &[work_state::OPEN], work_state::HELD, "", &[], now_ms)
    }

    /// Release a held task to whoever it is for.
    pub fn work_unhold(&self, work_id: &str, now_ms: i64) -> Result<Option<Moved>, StoreError> {
        self.work_move(work_id, &[work_state::HELD], work_state::OPEN, "", &[], now_ms)
    }

    /// The holder pauses its task (`Tasks` `hold` on its own claim,
    /// SPEC_KANBAN_AGENTS_HOLD_AND_UNHOLD_2026_10_22.md §3.2): `claimed` to
    /// `held`, the claim given up. Pausing isn't failing, so the attempt
    /// doesn't count against the task: its limit grows by one. `attempts`
    /// itself never goes down, since it is the fence: the next claim gets a
    /// new number, and a late call from this one is refused. A task it took
    /// from anyone or from a group becomes its own, so the pause comes back to
    /// it. Fenced like the queue's holder transitions.
    pub fn work_hold_own(
        &self,
        id: &str,
        agent_id: &str,
        caller_uid: &str,
        attempt: i64,
        now_ms: i64,
    ) -> Result<Option<HolderMatch>, StoreError> {
        let conn = self.conn().lock().unwrap();
        // Every right-hand side reads the row as it was, so the targets are
        // decided from the old (empty) ones and the old holder.
        holder_update(
            &conn,
            |holder| {
                format!(
                    "UPDATE db_work_queue
                        SET state = '{h}', max_attempts = max_attempts + 1,
                            target_agent = CASE WHEN target_agent = '' AND target_agent_uid = ''
                                                THEN claimed_by ELSE target_agent END,
                            target_agent_uid = CASE WHEN target_agent = '' AND target_agent_uid = ''
                                                    THEN claimed_by_uid ELSE target_agent_uid END,
                            target_group = '',
                            claimed_by = '', claimed_by_uid = '', claim_expires = NULL,
                            expired_holder = '', expired_holder_uid = '', updated_at = ?4
                      WHERE id = ?1 AND {holder} AND attempts = ?3 AND state = '{c}'",
                    h = work_state::HELD,
                    c = work_state::CLAIMED,
                )
            },
            params![id, agent_id, attempt, now_ms, "", caller_uid],
        )
    }

    /// An agent claims one named task (`Tasks` `claim` with `id`, §3.3 of the
    /// same spec): open, or held (claiming it lifts the hold), and only when
    /// [`Store::work_queue_claim`] would let this claimer take it: for it, for
    /// anyone or for one of its groups, of the asked-for kind if any,
    /// attempts left, not before its time, and not waiting on an unfinished
    /// task. One conditional UPDATE, so a
    /// task that moved meanwhile is never taken. Returns the claimed row and
    /// the state it was in.
    pub fn work_claim_one(
        &self,
        id: &str,
        filter: &ClaimFilter,
        now_ms: i64,
        lease_ms: i64,
    ) -> Result<Option<(WorkItem, String)>, StoreError> {
        let conn = self.conn().lock().unwrap();
        let before: Option<String> = conn
            .query_row("SELECT state FROM db_work_queue WHERE id = ?1", params![id], |r| r.get(0))
            .optional()?;
        if let Some(before) = before.filter(|s| s == work_state::OPEN || s == work_state::HELD) {
            // Bound, never interpolated, as in the queue's own claim.
            let groups: String = if filter.groups.is_empty() {
                String::new()
            } else {
                let marks: Vec<String> = (0..filter.groups.len()).map(|i| format!("?{}", i + 8)).collect();
                format!(" OR q.target_group IN ({})", marks.join(","))
            };
            let sql = format!(
                "UPDATE db_work_queue AS q
                    SET state = '{claimed}', claimed_by = ?1, claimed_by_uid = ?5, claim_expires = ?2,
                        attempts = attempts + 1, expired_holder = '', expired_holder_uid = '', updated_at = ?3
                  WHERE q.id = ?4 AND q.state = ?6
                    AND q.attempts < q.max_attempts
                    AND (q.not_before IS NULL OR q.not_before <= ?3)
                    AND ((q.target_agent_uid <> '' AND q.target_agent_uid = ?5)
                         OR (q.target_agent_uid = '' AND (q.target_agent = '' OR q.target_agent = ?1)))
                    AND (q.target_group = ''{groups})
                    AND (?7 = '' OR q.kind = ?7)
                    AND {hold}
                    AND NOT {waits}
                  RETURNING {COLS}",
                claimed = work_state::CLAIMED,
                hold = super::work_factory_stages::hold_exclusion_sql("q"),
                waits = WAITS_ON_UNFINISHED,
            );
            let expires = now_ms + lease_ms;
            let kind = filter.kind.clone().unwrap_or_default();
            let mut binds: Vec<&dyn rusqlite::ToSql> =
                vec![&filter.agent_id, &expires, &now_ms, &id, &filter.agent_uid, &before, &kind];
            for g in &filter.groups {
                binds.push(g);
            }
            if let Some(item) = conn.query_row(&sql, binds.as_slice(), row_to_item).optional()? {
                return Ok(Some((item, before)));
            }
        }
        claim_expired_locked(&conn, id, filter, now_ms, lease_ms)
    }

    /// An agent re-claims by id the task it last held whose lease expired, while nobody else has claimed it
    /// since. A new attempt fences that expired claim; any new claim clears the expired-holder memory.
    pub fn work_claim_expired(
        &self,
        id: &str,
        filter: &ClaimFilter,
        now_ms: i64,
        lease_ms: i64,
    ) -> Result<Option<(WorkItem, String)>, StoreError> {
        let conn = self.conn().lock().unwrap();
        claim_expired_locked(&conn, id, filter, now_ms, lease_ms)
    }

    /// Whether `agent_id` is the last holder whose lease expired on this task, with the old attempt number and
    /// nobody else having claimed it since (the same holder rule: UID when both sides have one, else name).
    pub fn work_expired_holder_match(
        &self,
        id: &str,
        agent_id: &str,
        caller_uid: &str,
        attempt: i64,
    ) -> Result<bool, StoreError> {
        let conn = self.conn().lock().unwrap();
        let found: Option<i64> = conn
            .query_row(
                &format!(
                    "SELECT 1 FROM db_work_queue
                      WHERE id = ?1 AND attempts = ?3
                        AND ((expired_holder_uid <> '' AND expired_holder_uid = ?4)
                             OR ((expired_holder_uid = '' OR ?4 = '') AND expired_holder <> '' AND expired_holder = ?2))
                        AND state IN ('{open}', '{held}', '{failed}', '{review}')",
                    open = work_state::OPEN,
                    held = work_state::HELD,
                    failed = work_state::FAILED,
                    review = work_state::REVIEW,
                ),
                params![id, agent_id, attempt, caller_uid],
                |r| r.get(0),
            )
            .optional()?;
        Ok(found.is_some())
    }

    /// Give a waiting task to an agent (`agent`, its UID when known), or to
    /// anyone (both empty). Only while it waits: open or held.
    pub fn work_assign(&self, work_id: &str, agent: &str, uid: &str, now_ms: i64) -> Result<bool, StoreError> {
        let conn = self.conn().lock().unwrap();
        Ok(conn.execute(
            &format!(
                "UPDATE db_work_queue SET target_agent = ?2, target_agent_uid = ?3, target_group = '',
                        expired_holder = '', expired_holder_uid = '', updated_at = ?4
                  WHERE id = ?1 AND state IN ('{open}', '{held}')",
                open = work_state::OPEN,
                held = work_state::HELD,
            ),
            params![work_id, agent, uid, now_ms],
        )? > 0)
    }

    /// The operator starts a waiting task on an agent: a claim made for it, a
    /// new attempt, the task given to that agent. Returns the claimed row.
    pub fn work_start_for(
        &self,
        work_id: &str,
        agent: &str,
        uid: &str,
        now_ms: i64,
        lease_ms: i64,
    ) -> Result<Option<WorkItem>, StoreError> {
        self.work_start_for_kind(work_id, agent, uid, None, now_ms, lease_ms)
    }

    /// [`Store::work_start_for`] that also sets the task's kind in the same write (`None` keeps it), so a task a
    /// factory moves to another stage is never claimed under its old kind.
    pub fn work_start_for_kind(
        &self,
        work_id: &str,
        agent: &str,
        uid: &str,
        kind: Option<&str>,
        now_ms: i64,
        lease_ms: i64,
    ) -> Result<Option<WorkItem>, StoreError> {
        let conn = self.conn().lock().unwrap();
        let sql = format!(
            "UPDATE db_work_queue AS q
                SET state = '{claimed}', claimed_by = ?2, claimed_by_uid = ?3, claim_expires = ?4,
                    target_agent = ?2, target_agent_uid = ?3, target_group = '',
                    attempts = attempts + 1,
                    max_attempts = MAX(max_attempts, attempts + 1),
                    expired_holder = '', expired_holder_uid = '', updated_at = ?5,
                    kind = COALESCE(?6, kind)
              WHERE q.id = ?1 AND q.state IN ('{open}', '{held}')
                AND {hold}
              RETURNING {COLS}",
            claimed = work_state::CLAIMED,
            open = work_state::OPEN,
            held = work_state::HELD,
            hold = super::work_factory_stages::hold_exclusion_sql("q"),
        );
        Ok(conn
            .query_row(&sql, params![work_id, agent, uid, now_ms + lease_ms, now_ms, kind], row_to_item)
            .optional()?)
    }

    /// Set a task's kind, only while its attempt is still `attempt`.
    pub fn work_set_kind(&self, work_id: &str, kind: &str, attempt: i64, now_ms: i64) -> Result<bool, StoreError> {
        let conn = self.conn().lock().unwrap();
        Ok(conn.execute(
            "UPDATE db_work_queue SET kind = ?2, updated_at = ?3 WHERE id = ?1 AND attempts = ?4",
            params![work_id, kind, now_ms, attempt],
        )? > 0)
    }

    /// Undo [`Store::work_start_for`] when the task couldn't be delivered: it
    /// waits again as it did before (`state`, `target_agent`, its UID), and
    /// the attempt it was given is taken back. The group aim that start
    /// cleared stays empty; the caller writes it back with
    /// [`Store::work_restore_group`]. Only while that claim stands.
    pub fn work_unstart(
        &self,
        work_id: &str,
        agent: &str,
        attempt: i64,
        state: &str,
        target_agent: &str,
        target_uid: &str,
        now_ms: i64,
    ) -> Result<bool, StoreError> {
        let conn = self.conn().lock().unwrap();
        let tx = conn.unchecked_transaction()?;
        let undone = tx.execute(
            &format!(
                "UPDATE db_work_queue
                    SET state = ?4, attempts = attempts - 1, claimed_by = '', claimed_by_uid = '',
                        claim_expires = NULL, target_agent = ?5, target_agent_uid = ?6, updated_at = ?7
                  WHERE id = ?1 AND claimed_by = ?2 AND attempts = ?3 AND state = '{c}'",
                c = work_state::CLAIMED
            ),
            params![work_id, agent, attempt, state, target_agent, target_uid, now_ms],
        )? > 0;
        if undone {
            // The attempt is given back, so only this says the task is no longer one that waits to be started. A
            // factory's own start has its mark on the row, and keeps it to try again.
            tx.execute("DELETE FROM db_work_autostart WHERE work_id = ?1 AND sending = ''", params![work_id])?;
        }
        tx.commit()?;
        Ok(undone)
    }

    /// Put back the group aim [`Store::work_start_for`] cleared, after
    /// [`Store::work_unstart`] has returned the task to waiting. Only while
    /// nobody holds it.
    pub fn work_restore_group(&self, work_id: &str, group: &str, now_ms: i64) -> Result<bool, StoreError> {
        let conn = self.conn().lock().unwrap();
        Ok(conn.execute(
            &format!(
                "UPDATE db_work_queue SET target_group = ?2, updated_at = ?3
                  WHERE id = ?1 AND claimed_by = '' AND state IN ('{open}', '{held}')",
                open = work_state::OPEN,
                held = work_state::HELD,
            ),
            params![work_id, group, now_ms],
        )? > 0)
    }

    /// The holder asks the operator something: `claimed` to `blocked`, lease
    /// paused. Fenced like the queue's holder transitions.
    pub fn work_ask(
        &self,
        id: &str,
        agent_id: &str,
        caller_uid: &str,
        attempt: i64,
        now_ms: i64,
    ) -> Result<Option<HolderMatch>, StoreError> {
        let conn = self.conn().lock().unwrap();
        holder_update(
            &conn,
            |holder| {
                format!(
                    "UPDATE db_work_queue SET state = '{b}', claim_expires = NULL, updated_at = ?4
                      WHERE id = ?1 AND {holder} AND attempts = ?3 AND state = '{c}'",
                    b = work_state::BLOCKED,
                    c = work_state::CLAIMED
                )
            },
            params![id, agent_id, attempt, now_ms, "", caller_uid],
        )
    }

    /// The holder hands the task in: `claimed` (or `blocked`) to `review`,
    /// keeping the holder for a send-back. Fenced.
    pub fn work_submit(
        &self,
        id: &str,
        agent_id: &str,
        caller_uid: &str,
        attempt: i64,
        result: &str,
        now_ms: i64,
    ) -> Result<Option<HolderMatch>, StoreError> {
        let conn = self.conn().lock().unwrap();
        holder_or_expired_update(
            &conn,
            |holder, expired| {
                format!(
                    "UPDATE db_work_queue
                        SET state = '{r}', result = ?4, claim_expires = NULL,
                            claimed_by = CASE WHEN claimed_by = '' THEN ?2 ELSE claimed_by END,
                            claimed_by_uid = CASE WHEN claimed_by_uid = '' THEN ?6 ELSE claimed_by_uid END,
                            expired_holder = '', expired_holder_uid = '', updated_at = ?5
                      WHERE id = ?1 AND attempts = ?3
                        AND (({holder} AND state IN ('{c}', '{b}'))
                             OR ({expired} AND state IN ('{open}', '{held}', '{failed}', '{review}')))",
                    r = work_state::REVIEW,
                    c = work_state::CLAIMED,
                    b = work_state::BLOCKED,
                    open = work_state::OPEN,
                    held = work_state::HELD,
                    failed = work_state::FAILED,
                    review = work_state::REVIEW,
                )
            },
            params![id, agent_id, attempt, result, now_ms, caller_uid],
        )
    }

    /// The operator answered the holder's question: `blocked` back to
    /// `claimed`, with a fresh lease.
    pub fn work_answered(&self, work_id: &str, now_ms: i64, lease_ms: i64) -> Result<Option<Moved>, StoreError> {
        let expires = now_ms + lease_ms;
        self.work_move(work_id, &[work_state::BLOCKED], work_state::CLAIMED, "claim_expires = ?5", &[&expires], now_ms)
    }

    /// The operator accepts a handed-in task.
    pub fn work_accept(&self, work_id: &str, now_ms: i64) -> Result<Option<Moved>, StoreError> {
        let moved = self.work_move(work_id, &[work_state::REVIEW], work_state::DONE, "claim_expires = NULL", &[], now_ms)?;
        self.work_done_wait_over(work_id, moved)
    }

    /// The operator sends a handed-in task back to its holder, who still
    /// holds it (same attempt, fresh lease).
    pub fn work_send_back(&self, work_id: &str, now_ms: i64, lease_ms: i64) -> Result<Option<Moved>, StoreError> {
        let expires = now_ms + lease_ms;
        let moved = self.work_move(work_id, &[work_state::REVIEW], work_state::CLAIMED, "claim_expires = ?5", &[&expires], now_ms)?;
        self.factory_gates_undone_by_send_back(work_id, moved.is_some(), now_ms);
        Ok(moved)
    }

    /// The operator sends a handed-in task back when its holder is gone: it
    /// waits again, for that agent.
    pub fn work_send_back_waiting(&self, work_id: &str, now_ms: i64) -> Result<Option<Moved>, StoreError> {
        let moved = self.work_move(
            work_id,
            &[work_state::REVIEW, work_state::BLOCKED],
            work_state::OPEN,
            "target_agent = claimed_by, target_agent_uid = claimed_by_uid, claimed_by = '', claimed_by_uid = '', \
             claim_expires = NULL, max_attempts = MAX(max_attempts, attempts + 1)",
            &[],
            now_ms,
        )?;
        self.factory_gates_undone_by_send_back(work_id, moved.is_some(), now_ms);
        Ok(moved)
    }

    /// A task sent back too often on one point: on hold, for the agent that had it, its marks undone.
    pub fn work_done_hold(&self, work_id: &str, now_ms: i64) -> Result<Option<Moved>, StoreError> {
        let moved = self.work_move(
            work_id,
            &[work_state::REVIEW, work_state::CLAIMED, work_state::BLOCKED],
            work_state::HELD,
            "target_agent = CASE WHEN claimed_by = '' THEN target_agent ELSE claimed_by END, \
             target_agent_uid = CASE WHEN claimed_by_uid = '' THEN target_agent_uid ELSE claimed_by_uid END, \
             claimed_by = '', claimed_by_uid = '', claim_expires = NULL, max_attempts = MAX(max_attempts, attempts + 1)",
            &[],
            now_ms,
        )?;
        self.factory_gates_undone_by_send_back(work_id, moved.is_some(), now_ms);
        Ok(moved)
    }

    /// Whether one of the tasks numbered `nums` is waiting on `agent`: open,
    /// on hold, claimed or blocked, and targeted at it or held by it (by
    /// UID, else by name). A message that names such a task is handing the
    /// agent work (`backend::cold_hold`).
    pub fn work_numbers_waiting_on(&self, nums: &[i64], agent_uid: &str, agent_slug: &str) -> Result<bool, StoreError> {
        if nums.is_empty() {
            return Ok(false);
        }
        let conn = self.conn().lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT 1 FROM db_work_queue q JOIN db_work_cards c ON c.work_id = q.id
              WHERE c.board_num = ?1 AND c.board_id = (SELECT id FROM db_boards WHERE is_default = 1 LIMIT 1)
                AND q.state IN ('open', 'held', 'claimed', 'blocked')
                AND (q.target_agent_uid = ?2 OR q.claimed_by_uid = ?2
                     OR (q.target_agent_uid = '' AND ?3 != '' AND q.target_agent = ?3)
                     OR (q.claimed_by_uid = '' AND ?3 != '' AND q.claimed_by = ?3))
              LIMIT 1",
        )?;
        for n in nums {
            if stmt.exists(params![n, agent_uid, agent_slug])? {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// Whether `filer` filed a task for `agent` at or after `since_ms` that is
    /// still waiting or being worked (open, on hold, claimed or blocked). A
    /// message from the filer right after is the nudge that task needs
    /// (`backend::cold_hold`).
    pub fn work_filed_for_since(&self, filer_uid: &str, filer_name: &str, agent_uid: &str, agent_slug: &str, since_ms: i64) -> Result<bool, StoreError> {
        let conn = self.conn().lock().unwrap();
        let found: Option<i64> = conn
            .query_row(
                "SELECT 1 FROM db_work_queue q
                  WHERE q.created_at >= ?1 AND q.state IN ('open', 'held', 'claimed', 'blocked')
                    AND ((?2 != '' AND q.created_by_uid = ?2) OR (q.created_by_uid = '' AND ?3 != '' AND q.created_by = ?3))
                    AND (q.target_agent_uid = ?4 OR (q.target_agent_uid = '' AND ?5 != '' AND q.target_agent = ?5))
                  LIMIT 1",
                params![since_ms, filer_uid, filer_name, agent_uid, agent_slug],
                |r| r.get(0),
            )
            .optional()?;
        Ok(found.is_some())
    }

    /// The tasks accepted since `since_ms`, whoever accepted them: work id to
    /// (who, the history line's body, when, the kind of who), of the latest acceptance.
    pub fn work_recent_accepts(&self, since_ms: i64) -> Result<std::collections::HashMap<String, (String, String, i64, String)>, StoreError> {
        let conn = self.conn().lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT e.work_id, e.actor, e.body, e.at, e.actor_kind FROM db_work_events e
              WHERE e.kind = 'accepted' AND e.at >= ?1
                AND e.id = (SELECT MAX(id) FROM db_work_events WHERE work_id = e.work_id AND kind = 'accepted')",
        )?;
        let rows = stmt.query_map(params![since_ms], |r| Ok((r.get::<_, String>(0)?, (r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))))?;
        rows.collect::<Result<_, _>>().map_err(Into::into)
    }

    /// Whether a task was reopened and nobody has accepted it since. Nothing closes such a task by itself.
    pub fn work_reopened(&self, work_id: &str) -> Result<bool, StoreError> {
        let conn = self.conn().lock().unwrap();
        let last: Option<String> = conn
            .query_row(
                "SELECT kind FROM db_work_events WHERE work_id = ?1 AND kind IN ('accepted', 'reopened') ORDER BY id DESC LIMIT 1",
                params![work_id],
                |r| r.get(0),
            )
            .optional()?;
        Ok(last.as_deref() == Some("reopened"))
    }

    /// Take back an acceptance: Done to Review again.
    pub fn work_reopen(&self, work_id: &str, now_ms: i64) -> Result<Option<Moved>, StoreError> {
        let moved = self.work_move(work_id, &[work_state::DONE], work_state::REVIEW, "", &[], now_ms)?;
        self.work_done_wait_over(work_id, moved)
    }

    /// The operator tries a failed task again: it waits, with its attempts
    /// reset.
    pub fn work_retry(&self, work_id: &str, now_ms: i64) -> Result<Option<Moved>, StoreError> {
        self.work_move(
            work_id,
            &[work_state::FAILED],
            work_state::OPEN,
            "attempts = 0, claimed_by = '', claimed_by_uid = '', claim_expires = NULL",
            &[],
            now_ms,
        )
    }

    /// The operator takes a claimed or blocked task back from its holder
    /// (R5 of docs/specs/SPEC_UNRESPONSIVE_AGENTS_2026_10_23.md): it waits again,
    /// its claim and question gone. With `retarget` it is given to that agent
    /// (name, UID; both empty for anyone) in the same step, so no claim lands
    /// between. Taking back isn't the task failing: the attempt doesn't count
    /// against it (its limit grows by one). `attempts` stays as the fence: the
    /// next claim gets a new number, and a late call from the old holder is
    /// refused twice over, since the task no longer says it holds it. Returns
    /// the row as it now is.
    pub fn work_take_back(
        &self,
        work_id: &str,
        retarget: Option<(&str, &str)>,
        reason: &str,
        now_ms: i64,
    ) -> Result<Option<WorkItem>, StoreError> {
        let (set, agent, uid) = match retarget {
            Some((agent, uid)) => (true, agent, uid),
            None => (false, "", ""),
        };
        let conn = self.conn().lock().unwrap();
        let sql = format!(
            "UPDATE db_work_queue
                SET state = '{open}', claimed_by = '', claimed_by_uid = '', claim_expires = NULL,
                    expired_holder = '', expired_holder_uid = '',
                    max_attempts = max_attempts + 1,
                    target_agent = CASE WHEN ?2 THEN ?3 ELSE target_agent END,
                    target_agent_uid = CASE WHEN ?2 THEN ?4 ELSE target_agent_uid END,
                    target_group = CASE WHEN ?2 THEN '' ELSE target_group END,
                    result = ?5, updated_at = ?6
              WHERE id = ?1 AND state IN ('{claimed}', '{blocked}')
              RETURNING {COLS}",
            open = work_state::OPEN,
            claimed = work_state::CLAIMED,
            blocked = work_state::BLOCKED,
        );
        let item = conn
            .query_row(&sql, params![work_id, set, agent, uid, reason, now_ms], row_to_item)
            .optional()?;
        if item.is_some() {
            conn.execute("UPDATE db_work_cards SET question = '', updated_at = ?2 WHERE work_id = ?1", params![work_id, now_ms])?;
        }
        Ok(item)
    }

    /// Extend the lease of a claim whose holder srv knows is alive (§6.8:
    /// activity is the heartbeat). Only the live claim, never a newer one.
    pub fn work_extend_lease(&self, work_id: &str, attempt: i64, now_ms: i64, lease_ms: i64) -> Result<bool, StoreError> {
        // Called from async handlers, and the write waits for the disk: off the runtime worker, and done on return.
        crate::backend::storage::filestore::off_worker::off_worker(|| {
            let conn = self.conn().lock().unwrap();
            Ok(conn.execute(
                &format!(
                    "UPDATE db_work_queue SET claim_expires = ?3
                      WHERE id = ?1 AND attempts = ?2 AND state = '{c}'
                        AND (claim_expires IS NULL OR claim_expires < ?3)",
                    c = work_state::CLAIMED
                ),
                params![work_id, attempt, now_ms + lease_ms],
            )? > 0)
        })
    }

    /// Every claimed task, for the liveness check.
    pub fn work_claimed_all(&self) -> Result<Vec<WorkItem>, StoreError> {
        let conn = self.conn().lock().unwrap();
        let mut stmt = conn.prepare(&format!("SELECT {COLS} FROM db_work_queue WHERE state = ?1"))?;
        let rows = stmt.query_map(params![work_state::CLAIMED], row_to_item)?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r?);
        }
        Ok(out)
    }

    /// Whether this agent released (or let expire) this task in the last `window_ms`, or ever handed it
    /// back as outside its area: a reminder must not offer it again (§10).
    pub fn work_recently_released_by(&self, work_id: &str, agent: &str, now_ms: i64, window_ms: i64) -> Result<bool, StoreError> {
        let conn = self.conn().lock().unwrap();
        let n: i64 = conn.query_row(
            "SELECT COUNT(*) FROM db_work_events
              WHERE work_id = ?1 AND actor = ?2
                AND ((kind IN ('released', 'expired') AND at >= ?3) OR kind = 'handed_back')",
            params![work_id, agent, now_ms - window_ms],
            |r| r.get(0),
        )?;
        Ok(n > 0)
    }
}

/// Claim an expired task by id for the agent that last held it, as a new attempt.
fn claim_expired_locked(
    conn: &rusqlite::Connection,
    id: &str,
    filter: &ClaimFilter,
    now_ms: i64,
    lease_ms: i64,
) -> Result<Option<(WorkItem, String)>, StoreError> {
    let before: Option<String> = conn
        .query_row("SELECT state FROM db_work_queue WHERE id = ?1", params![id], |r| r.get(0))
        .optional()?;
    let Some(before) = before.filter(|s| {
        s == work_state::OPEN
            || s == work_state::HELD
            || s == work_state::FAILED
            || s == work_state::REVIEW
    }) else {
        return Ok(None);
    };
    let sql = format!(
        "UPDATE db_work_queue AS q
            SET state = '{claimed}', claimed_by = ?1, claimed_by_uid = ?5, claim_expires = ?2,
                attempts = attempts + 1, max_attempts = MAX(max_attempts, attempts + 1),
                expired_holder = '', expired_holder_uid = '', updated_at = ?3
          WHERE q.id = ?4 AND q.state = ?6
            AND ((q.expired_holder_uid <> '' AND q.expired_holder_uid = ?5)
                 OR ((q.expired_holder_uid = '' OR ?5 = '') AND q.expired_holder <> '' AND q.expired_holder = ?1))
            AND (?7 = '' OR q.kind = ?7)
            AND {hold}
            AND NOT {waits}
          RETURNING {COLS}",
        claimed = work_state::CLAIMED,
        hold = super::work_factory_stages::hold_exclusion_sql("q"),
        waits = WAITS_ON_UNFINISHED,
    );
    let expires = now_ms + lease_ms;
    let kind = filter.kind.clone().unwrap_or_default();
    let binds: Vec<&dyn rusqlite::ToSql> =
        vec![&filter.agent_id, &expires, &now_ms, &id, &filter.agent_uid, &before, &kind];
    Ok(conn.query_row(&sql, binds.as_slice(), row_to_item).optional()?.map(|item| (item, before)))
}

#[cfg(test)]
#[path = "work_board_tests.rs"]
mod tests;
