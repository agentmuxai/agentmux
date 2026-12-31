// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
//! What an agent seated in a factory is told to do there: the instructions the factory's plan gives the seat
//! (docs/specs/SPEC_FACTORY_RULES_2026_12_24.md). Staffing lists the agent in the factory's record (`seats_set`), and
//! the text is read from that record each time, so it follows it: a changed plan changes it, and it is gone once the
//! agent's seat no longer says the factory seat, the entry is removed (undo) or the factory is retired.

use serde_json::Value;

use super::plan::MAX_INSTRUCTIONS;
use crate::backend::reactive::sanitize::quote_in_system_note;
use crate::backend::storage::store::Store;
use crate::registry::AgentSeat;

/// Whether `seat`'s `field` (`area`, else the qualifier) says the factory seat `name`.
pub fn seat_says(seat: &AgentSeat, field: &str, name: &str) -> bool {
    let value = if field == "area" { seat.area.as_deref() } else { seat.qualifier.as_deref() };
    value.is_some_and(|v| v.trim().eq_ignore_ascii_case(name))
}

/// How a job's paragraph in the rules starts.
const JOB: &str = "Your job as ";

/// Between a job's seat and its board in that heading.
const OF_BOARD: &str = " in the factory of board ";

/// The paragraph that gives the seat `name` of board `board` its instructions `text`.
pub fn paragraph(name: &str, board: &str, text: &str) -> String {
    format!("{JOB}**{}**{OF_BOARD}{board}:\n{text}", quote_in_system_note(name))
}

/// The heading `title` as it reads now that its board has another slug; `None` when no board was renamed from it. A
/// changed slug is kept as an alias of its board, so a renamed board's job is not taken for one that is gone.
pub fn retitled(work: &Store, title: &str, now_ms: i64) -> Option<String> {
    let (seat, was) = title.rsplit_once(OF_BOARD)?;
    let boards = work.work_boards_list(true, now_ms).ok()?;
    let board = boards.iter().find(|b| b.aliases.iter().any(|a| a.slug == was && a.until > now_ms))?;
    Some(format!("{seat}{OF_BOARD}{}", board.slug))
}

/// The jobs a rules block gives instructions for, as their headings name them.
pub fn titles_in(rules: &str) -> impl Iterator<Item = &str> {
    rules.split("\n\n").filter_map(|p| p.lines().next()?.strip_prefix(JOB)?.strip_suffix(':'))
}

/// The jobs agent `agent_id` has in the factories of `work`, `seat` being its seat as it is now, as paragraphs for its
/// factory rules; `""` when it has none, and `None` when the factories can't be read, which is not the same.
pub fn jobs_of(work: &Store, agent_id: &str, seat: &AgentSeat) -> Option<String> {
    let mut boards = None;
    let mut jobs = Vec::new();
    for rec in work.factory_records_list().ok()? {
        let held = seats_held(&rec.record, agent_id, seat);
        if held.is_empty() {
            continue;
        }
        // Read only for an agent some factory lists. A retired factory's board is archived.
        if boards.is_none() {
            boards = Some(work.work_boards_list(false, 0).ok()?);
        }
        let Some(board) = boards.iter().flatten().find(|b| b.id == rec.board_id) else { continue };
        for name in held {
            for text in instructions_of(&rec.record, name) {
                // The board's slug, not its name: whoever sees a board may rename it.
                jobs.push(paragraph(name, &board.slug, &text));
            }
        }
    }
    Some(jobs.join("\n\n"))
}

/// The factory seats the record lists `agent_id` in that its seat still says.
fn seats_held<'a>(record: &'a Value, agent_id: &str, seat: &AgentSeat) -> Vec<&'a str> {
    let mut held: Vec<&str> = Vec::new();
    for entry in record["seats_set"].as_array().into_iter().flatten() {
        let (who, name) = (entry["agent"].as_str(), entry["seat"].as_str().unwrap_or_default());
        let field = entry["field"].as_str().unwrap_or("qualifier");
        if who == Some(agent_id) && seat_says(seat, field, name) && !held.iter().any(|h| h.eq_ignore_ascii_case(name)) {
            held.push(name);
        }
    }
    held
}

/// What the plan tells the agent in seat `name`. Each line is quoted on its own and empty ones are left out, so the text
/// keeps its lines and can't end its own paragraph or pose as a message's marker. A record stored before the plan had a
/// limit is cut to it.
pub fn instructions_of(record: &Value, name: &str) -> Vec<String> {
    let mut texts: Vec<String> = Vec::new();
    let lines = record["staffing"].as_array().into_iter().flatten();
    for line in lines.filter(|w| w["seat"].as_str().is_some_and(|s| s.trim().eq_ignore_ascii_case(name))) {
        let told = line["instructions"].as_str().unwrap_or_default().lines().map(quote_in_system_note);
        let text: String = told.filter(|l| !l.is_empty()).collect::<Vec<_>>().join("\n").chars().take(MAX_INSTRUCTIONS).collect();
        if !text.is_empty() && !texts.contains(&text) {
            texts.push(text);
        }
    }
    texts
}
