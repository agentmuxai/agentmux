// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The store of a card's "done means" points (SPEC_KANBAN_DONE_MEANS_2026_12_22.md). The rules are in
//! [`super::work_done_rules`]; a point's verdict is a gate mark (`work_factory_gates.rs`) under `done-<id>`, so there is one
//! place a verdict lives.
//!
//! The two tables are made on open with no schema version step: a version step would make an older AgentMux sharing this
//! store refuse the whole store, while tables it never reads leave its Kanban as it was.

use std::collections::{HashMap, HashSet};

use rusqlite::{params, params_from_iter, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};

use super::store::Store;
use super::work_board::BoardTask;
use super::work_card_prs::WorkCardPr;
use super::work_done_rules::{gate_id, hand_in, points_named, standing, words, HandIn, Point, PointKind, Standing};
use super::work_factory_gates::{mark_state, GateMark, NewMark};
use super::work_queue::work_state;
use super::StoreError;

/// A point sent back this many times puts its task on hold.
pub const MAX_ROUNDS: i64 = 3;

pub(crate) const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS db_work_done (
    work_id  TEXT NOT NULL,
    id       INTEGER NOT NULL,
    position INTEGER NOT NULL,
    kind     TEXT NOT NULL,
    text     TEXT NOT NULL,
    rounds   INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (work_id, id)
);
CREATE TABLE IF NOT EXISTS db_work_done_cards (
    work_id        TEXT PRIMARY KEY,
    next_id        INTEGER NOT NULL DEFAULT 1,
    waiting        INTEGER NOT NULL DEFAULT 0,
    unanswered     INTEGER NOT NULL DEFAULT 0,
    holder_changed INTEGER NOT NULL DEFAULT 0,
    sent_back      TEXT NOT NULL DEFAULT '',
    told_closed    TEXT NOT NULL DEFAULT '',
    going_back     TEXT NOT NULL DEFAULT ''
);
";

/// One point as the card shows it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CardPoint {
    pub id: i64,
    pub kind: PointKind,
    /// What it reads as: an evidence point's words, a checked one's fixed words.
    pub text: String,
    pub standing: Standing,
    /// What the holder said for it; empty for a checked point, which AgentMux reads itself.
    #[serde(default)]
    pub evidence: String,
    /// Who said so.
    #[serde(default)]
    pub by: String,
}

/// A card's points and where they stand.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct CardDone {
    pub points: Vec<CardPoint>,
    pub met: usize,
    /// Handed in, waiting in Review only for a check to turn true: not the person's to act on.
    pub waiting: bool,
    /// Handed in by a caller that said nothing about the points.
    pub unanswered: bool,
    /// The holder changed the points of its own task.
    pub holder_changed: bool,
    /// The most often one point was sent back, and what was said the last time.
    pub rounds: i64,
    #[serde(default)]
    pub sent_back: String,
}

/// What a holder says about one point at hand-in.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Answer {
    /// The point's number on the card, from 1.
    pub point: usize,
    pub evidence: String,
}

/// What a hand-in comes to, before anything is written.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Judged {
    /// The task has no points.
    NoPoints,
    /// The caller sent no `done` at all.
    Unanswered,
    Refused(String),
    Accept {
        /// A checked point is not true yet.
        wait: bool,
        /// The holder's words for evidence points: (point id, words).
        claims: Vec<(i64, String)>,
    },
}

/// One round of going back.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Round {
    /// The most often one of the failed points has now been sent back.
    pub n: i64,
    /// It reached [`MAX_ROUNDS`]: hold the task and tell the holder's leader.
    pub hold: bool,
}

#[derive(Debug, Clone, Default)]
struct Flags {
    next_id: i64,
    waiting: bool,
    unanswered: bool,
    holder_changed: bool,
    sent_back: String,
}

fn points_of(conn: &Connection, work_id: &str) -> Result<Vec<(Point, i64)>, StoreError> {
    let mut stmt = conn.prepare("SELECT id, kind, text, rounds FROM db_work_done WHERE work_id = ?1 ORDER BY position")?;
    let rows = stmt.query_map(params![work_id], |r| {
        let (id, kind, text, rounds): (i64, String, String, i64) = (r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?);
        Ok((id, kind, text, rounds))
    })?;
    let mut out = Vec::new();
    for row in rows {
        let (id, kind, text, rounds) = row?;
        // A kind a newer build wrote reads as a sentence somebody has to answer, never as met.
        out.push((Point { id, kind: PointKind::parse(&kind).unwrap_or(PointKind::Evidence), text }, rounds));
    }
    Ok(out)
}

fn flags_of(conn: &Connection, work_id: &str) -> Result<Flags, StoreError> {
    let found = conn
        .query_row(
            "SELECT next_id, waiting, unanswered, holder_changed, sent_back FROM db_work_done_cards WHERE work_id = ?1",
            params![work_id],
            |r| {
                Ok(Flags {
                    next_id: r.get(0)?,
                    waiting: r.get::<_, i64>(1)? != 0,
                    unanswered: r.get::<_, i64>(2)? != 0,
                    holder_changed: r.get::<_, i64>(3)? != 0,
                    sent_back: r.get(4)?,
                })
            },
        )
        .optional()?;
    Ok(found.unwrap_or(Flags { next_id: 1, ..Flags::default() }))
}

fn view(points: &[(Point, i64)], flags: Flags, marks: &[GateMark], prs: &[WorkCardPr]) -> CardDone {
    let shown: Vec<CardPoint> = points
        .iter()
        .map(|(p, _)| {
            let mark = marks.iter().find(|m| m.gate == gate_id(p.id));
            CardPoint {
                id: p.id,
                kind: p.kind,
                text: words(p).to_string(),
                standing: standing(p, marks, prs),
                evidence: mark.map_or_else(String::new, |m| if m.evidence.is_empty() { m.note.clone() } else { m.evidence.clone() }),
                by: mark.map_or_else(String::new, |m| m.by.clone()),
            }
        })
        .collect();
    CardDone {
        met: shown.iter().filter(|p| p.standing == Standing::Met).count(),
        points: shown,
        waiting: flags.waiting,
        unanswered: flags.unanswered,
        holder_changed: flags.holder_changed,
        rounds: points.iter().map(|(_, r)| *r).max().unwrap_or(0),
        sent_back: flags.sent_back,
    }
}

/// Give each card that has points its view of them. Cards without points stay as they were.
pub(crate) fn attach_done(conn: &Connection, tasks: &mut [BoardTask]) -> Result<(), StoreError> {
    let ids: Vec<&str> = tasks.iter().map(|t| t.item.id.as_str()).collect();
    let mut with = HashSet::new();
    for chunk in ids.chunks(500) {
        let marks = vec!["?"; chunk.len()].join(",");
        let mut stmt = conn.prepare(&format!("SELECT DISTINCT work_id FROM db_work_done WHERE work_id IN ({marks})"))?;
        for id in stmt.query_map(params_from_iter(chunk.iter()), |r| r.get::<_, String>(0))? {
            with.insert(id?);
        }
    }
    let mut found: HashMap<String, CardDone> = HashMap::new();
    for t in tasks.iter().filter(|t| with.contains(&t.item.id)) {
        let points = points_of(conn, &t.item.id)?;
        let flags = flags_of(conn, &t.item.id)?;
        let marks = super::work_factory_gates::done_marks(conn, &t.item.id)?;
        let mut done = view(&points, flags, &marks, &t.card.prs);
        // Only a card in Review can be waiting or unanswered.
        if t.item.state != work_state::REVIEW {
            done.waiting = false;
            done.unanswered = false;
        }
        found.insert(t.item.id.clone(), done);
    }
    for t in tasks {
        t.card.done = found.remove(&t.item.id);
    }
    Ok(())
}

/// A card's answer holds its points and where they stand (`card.done`), so a write to either marks the card changed: the
/// incremental Kanban list picks rows by `updated_at`, and does not resend a claimed card that did not change.
pub(crate) fn mark_card_changed(conn: &Connection, work_id: &str) -> Result<(), StoreError> {
    conn.execute(
        "UPDATE db_work_cards SET updated_at = MAX(updated_at, ?2) WHERE work_id = ?1",
        params![work_id, agentmux_common::time::now_ms()],
    )?;
    Ok(())
}

impl Store {
    /// Set a task's points. A point keeps its id, its mark and its rounds while its kind and words stay; a new or reworded
    /// one gets an id never used on this task before, so no earlier mark applies to it.
    pub fn work_done_set(&self, work_id: &str, points: &[(PointKind, String)], by_holder: bool) -> Result<Vec<Point>, StoreError> {
        let mut conn = self.conn().lock().unwrap();
        let tx = conn.transaction()?;
        let mut old = points_of(&tx, work_id)?;
        let mut next = flags_of(&tx, work_id)?.next_id;
        tx.execute("DELETE FROM db_work_done WHERE work_id = ?1", params![work_id])?;
        let mut out = Vec::new();
        for (position, (kind, text)) in points.iter().enumerate() {
            let kept = old.iter().position(|(p, _)| p.kind == *kind && p.text == *text).map(|i| old.remove(i));
            let (id, rounds) = match kept {
                Some((p, rounds)) => (p.id, rounds),
                None => {
                    next += 1;
                    (next - 1, 0)
                }
            };
            tx.execute(
                "INSERT INTO db_work_done (work_id, id, position, kind, text, rounds) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![work_id, id, position as i64, kind.as_str(), text, rounds],
            )?;
            out.push(Point { id, kind: *kind, text: text.clone() });
        }
        tx.execute(
            "INSERT INTO db_work_done_cards (work_id, next_id, holder_changed) VALUES (?1, ?2, ?3)
             ON CONFLICT(work_id) DO UPDATE SET next_id = excluded.next_id, holder_changed = excluded.holder_changed",
            params![work_id, next, by_holder],
        )?;
        mark_card_changed(&tx, work_id)?;
        tx.commit()?;
        Ok(out)
    }

    /// A task's points, in the card's order.
    pub fn work_done_points(&self, work_id: &str) -> Result<Vec<Point>, StoreError> {
        let conn = self.conn().lock().unwrap();
        Ok(points_of(&conn, work_id)?.into_iter().map(|(p, _)| p).collect())
    }

    /// The points as numbered lines, as `claim` and `get` show them; empty for a task without points.
    pub fn work_done_lines(&self, work_id: &str) -> Result<Vec<String>, StoreError> {
        Ok(self.work_done_points(work_id)?.iter().enumerate().map(|(i, p)| format!("{}. {}", i + 1, words(p))).collect())
    }

    /// The points that are not met now, as "point N (words)"; empty when all are, or there are none.
    pub fn work_done_unmet(&self, work_id: &str) -> Result<Vec<String>, StoreError> {
        let points = self.work_done_points(work_id)?;
        if points.is_empty() {
            return Ok(Vec::new());
        }
        let (marks, prs) = (self.work_done_marks(work_id)?, self.work_card_prs(work_id)?);
        Ok(points
            .iter()
            .enumerate()
            .filter(|(_, p)| standing(p, &marks, &prs) != Standing::Met)
            .map(|(i, p)| format!("point {} ({})", i + 1, words(p)))
            .collect())
    }

    fn work_done_marks(&self, work_id: &str) -> Result<Vec<GateMark>, StoreError> {
        let conn = self.conn().lock().unwrap();
        super::work_factory_gates::done_marks(&conn, work_id)
    }

    /// What handing in comes to. Writes nothing: see [`Self::work_done_record`].
    pub fn work_done_judge(&self, work_id: &str, answers: Option<&[Answer]>) -> Result<Judged, StoreError> {
        let points = self.work_done_points(work_id)?;
        if points.is_empty() {
            return Ok(Judged::NoPoints);
        }
        let Some(answers) = answers else { return Ok(Judged::Unanswered) };
        let mut claims = Vec::new();
        for a in answers {
            let Some(point) = a.point.checked_sub(1).and_then(|i| points.get(i)) else {
                return Ok(Judged::Refused(format!("`done` names point {}, and this task has {}", a.point, points.len())));
            };
            let said = a.evidence.trim();
            if said.is_empty() {
                return Ok(Judged::Refused(format!("`done` gives no evidence for point {}", a.point)));
            }
            // A checked point is AgentMux's to say.
            if point.kind == PointKind::Evidence {
                claims.push((point.id, said.to_string()));
            }
        }
        let mut marks = self.work_done_marks(work_id)?;
        for (id, said) in &claims {
            let gate = gate_id(*id);
            // A reviewer's `failed` stands until the task has gone back.
            if marks.iter().any(|m| m.gate == gate && m.state == mark_state::FAILED) {
                continue;
            }
            marks.retain(|m| m.gate != gate);
            marks.push(claimed_mark(gate, work_id, said));
        }
        Ok(match hand_in(&points, &marks, &self.work_card_prs(work_id)?) {
            HandIn::Refuse(why) => Judged::Refused(why),
            HandIn::Wait => Judged::Accept { wait: true, claims },
            HandIn::Proceed => Judged::Accept { wait: false, claims },
        })
    }

    /// After the hand-in went through: the holder's words as marks, and whether the card waits or is unanswered.
    pub fn work_done_record(&self, work_id: &str, board: &str, judged: &Judged, by: &str, now_ms: i64) -> Result<(), StoreError> {
        let (waiting, unanswered) = match judged {
            Judged::NoPoints | Judged::Refused(_) => return Ok(()),
            Judged::Unanswered => (false, true),
            Judged::Accept { wait, claims } => {
                for (id, said) in claims {
                    let mark = NewMark {
                        board: board.to_string(),
                        gate: gate_id(*id),
                        work_id: work_id.to_string(),
                        state: mark_state::PASSED.to_string(),
                        by: by.to_string(),
                        evidence: said.clone(),
                        ..Default::default()
                    };
                    self.factory_gate_mark(&mark, now_ms)?;
                }
                (*wait, false)
            }
        };
        let conn = self.conn().lock().unwrap();
        conn.execute(
            "UPDATE db_work_done_cards SET waiting = ?2, unanswered = ?3, sent_back = '', told_closed = '', going_back = '' WHERE work_id = ?1",
            params![work_id, waiting, unanswered],
        )?;
        mark_card_changed(&conn, work_id)?;
        Ok(())
    }

    /// The tasks handed in that wait for a check.
    pub fn work_done_waiting(&self) -> Result<Vec<String>, StoreError> {
        let conn = self.conn().lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT d.work_id FROM db_work_done_cards d JOIN db_work_queue q ON q.id = d.work_id
              WHERE d.waiting = 1 AND q.state = ?1",
        )?;
        let rows = stmt.query_map(params![work_state::REVIEW], |r| r.get(0))?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// The wait is over. True for the caller that ended it, so what follows happens once.
    pub fn work_done_end_wait(&self, work_id: &str) -> Result<bool, StoreError> {
        let conn = self.conn().lock().unwrap();
        let ended = conn.execute("UPDATE db_work_done_cards SET waiting = 0 WHERE work_id = ?1 AND waiting = 1", params![work_id])? > 0;
        if ended {
            mark_card_changed(&conn, work_id)?;
        }
        Ok(ended)
    }

    /// A task accepted or reopened (`moved`) waits for no check: a check turning true must not close what a person reopened.
    pub(crate) fn work_done_wait_over<T>(&self, work_id: &str, moved: Option<T>) -> Result<Option<T>, StoreError> {
        if moved.is_some() {
            self.work_done_end_wait(work_id)?;
        }
        Ok(moved)
    }

    /// The ids of the points somebody marked `failed`, and of checked points whose check fails.
    pub fn work_done_failed(&self, work_id: &str) -> Result<Vec<i64>, StoreError> {
        let points = self.work_done_points(work_id)?;
        if points.is_empty() {
            return Ok(Vec::new());
        }
        let (marks, prs) = (self.work_done_marks(work_id)?, self.work_card_prs(work_id)?);
        Ok(points.iter().filter(|p| standing(p, &marks, &prs) == Standing::Failed).map(|p| p.id).collect())
    }

    /// Count one round against each of `failed` and keep what was said. A point sent back and not handed in since is on its
    /// way already and counts no second round. `None` when none counted: an ordinary send-back.
    pub fn work_done_round(&self, work_id: &str, failed: &[i64], reason: &str) -> Result<Option<Round>, StoreError> {
        let mut conn = self.conn().lock().unwrap();
        let tx = conn.transaction()?;
        let was: String = tx
            .query_row("SELECT going_back FROM db_work_done_cards WHERE work_id = ?1", params![work_id], |r| r.get(0))
            .optional()?
            .unwrap_or_default();
        let mut going_back: Vec<i64> = was.split(',').filter_map(|id| id.parse().ok()).collect();
        let mut numbers = Vec::new();
        let mut most = 0;
        for (i, (p, rounds)) in points_of(&tx, work_id)?.iter().enumerate() {
            if !failed.contains(&p.id) {
                continue;
            }
            numbers.push((i + 1).to_string());
            if going_back.contains(&p.id) {
                continue;
            }
            tx.execute("UPDATE db_work_done SET rounds = rounds + 1 WHERE work_id = ?1 AND id = ?2", params![work_id, p.id])?;
            going_back.push(p.id);
            most = most.max(rounds + 1);
        }
        let going_back = going_back.iter().map(ToString::to_string).collect::<Vec<_>>().join(",");
        let said = match numbers.len() {
            0 => String::new(),
            1 => format!("point {}", numbers[0]),
            _ => format!("points {}", numbers.join(", ")),
        };
        // A reason that already opens by naming a point is the whole line.
        let names_it = reason.to_ascii_lowercase().starts_with("point") && !points_named(reason).is_empty();
        let why = reason.chars().take(200).collect::<String>();
        let said = match () {
            _ if said.is_empty() || why.is_empty() => said,
            _ if names_it => why,
            _ => format!("{said}: {why}"),
        };
        tx.execute(
            "UPDATE db_work_done_cards SET waiting = 0, unanswered = 0, sent_back = ?2, going_back = ?3 WHERE work_id = ?1",
            params![work_id, said, going_back],
        )?;
        mark_card_changed(&tx, work_id)?;
        tx.commit()?;
        Ok((most > 0).then_some(Round { n: most, hold: most >= MAX_ROUNDS }))
    }

    /// Whether this is the first time the holder is to hear that `what` closed unmerged.
    pub fn work_done_tell_closed(&self, work_id: &str, what: &str) -> Result<bool, StoreError> {
        let conn = self.conn().lock().unwrap();
        let n = conn.execute("UPDATE db_work_done_cards SET told_closed = ?2 WHERE work_id = ?1 AND told_closed != ?2", params![work_id, what])?;
        Ok(n > 0)
    }

    /// Whether a merge may close this task. A task without points: yes. With points: every one met, and not one that asked
    /// for a review along with a check, which stays in Review for the person once the check is true.
    pub fn work_done_merge_closes(&self, work_id: &str, review_required: bool) -> Result<bool, StoreError> {
        let points = self.work_done_points(work_id)?;
        if points.is_empty() {
            return Ok(true);
        }
        if review_required && points.iter().any(|p| p.kind != PointKind::Evidence) {
            return Ok(false);
        }
        Ok(self.work_done_unmet(work_id)?.is_empty())
    }

    /// Drop the points of tasks no longer in the queue.
    pub fn work_done_prune(&self) -> Result<usize, StoreError> {
        let conn = self.conn().lock().unwrap();
        let n = conn.execute("DELETE FROM db_work_done WHERE work_id NOT IN (SELECT id FROM db_work_queue)", [])?;
        conn.execute("DELETE FROM db_work_done_cards WHERE work_id NOT IN (SELECT id FROM db_work_queue)", [])?;
        Ok(n)
    }
}

/// The mark a holder's words would make, for judging before anything is written.
fn claimed_mark(gate: String, work_id: &str, said: &str) -> GateMark {
    GateMark {
        board: String::new(),
        gate,
        work_id: work_id.to_string(),
        state: mark_state::PASSED.to_string(),
        by: String::new(),
        at: 0,
        note: String::new(),
        evidence: said.to_string(),
        head_key: String::new(),
        quote_person: String::new(),
        quote_text: String::new(),
        quote_at: None,
    }
}

#[cfg(test)]
#[path = "work_done_tests.rs"]
mod tests;
