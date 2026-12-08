// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A task's token tally in detail, and how it reads to an agent (`docs/specs/SPEC_TOKEN_ANALYSIS_PER_KANBAN_TASK_2026_11_22.md`
//! section 4.9): the one line `Tasks get` shows (about 40 tokens), and the detail `Tasks tokens` returns on request, never
//! added to the answers an agent gets anyway. Counts only: nothing here can show a prompt, a message or a value.

use std::collections::HashMap;

use rusqlite::params;
use serde::Serialize;

use super::store::Store;
use super::work_spend::{CardTokens, AFTER_RELEASE};
use super::work_waste::TaskWaste;
use super::StoreError;

/// The sum of a ledger row's six counters.
const ROW_TOTAL: &str = "uncached_input + cache_read + cache_write_5m + cache_write_1h + output + reasoning";
/// Rows a breakdown names before the rest are left out.
const TOP: usize = 6;

/// What one stage, cause, or agent and model took.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Part {
    pub name: String,
    pub total: u64,
    pub calls: u64,
}

/// A task's tally, split every way the ledger keeps it.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct TokenDetail {
    pub tokens: CardTokens,
    /// Largest first; the spend after release is not among them (`tokens.after_release`).
    pub stages: Vec<Part>,
    pub causes: Vec<Part>,
    /// An agent and its model, as `agent model`.
    pub agents: Vec<Part>,
    pub waste: TaskWaste,
}

impl Store {
    /// The detail of `work_id`'s tally, or None when the task is not on the board.
    pub fn work_tokens_detail(&self, work_id: &str) -> Result<Option<TokenDetail>, StoreError> {
        let Some(task) = self.work_board_get(work_id)? else { return Ok(None) };
        let id = task.item.id.clone();
        let tokens = task.card.tokens.clone().unwrap_or_default();
        let waste = self.work_waste_of(&id)?;
        let conn = self.conn().lock().unwrap();
        let parts = |expr: &str| -> Result<Vec<Part>, StoreError> {
            let sql = format!(
                "SELECT {expr}, COALESCE(SUM({ROW_TOTAL}), 0) AS total, COALESCE(SUM(calls), 0) FROM db_work_spend
                  WHERE work_id = ?1 AND stage <> '{AFTER_RELEASE}' GROUP BY 1 ORDER BY total DESC, 1"
            );
            let mut stmt = conn.prepare(&sql)?;
            let rows = stmt.query_map(params![id], |r| Ok(Part { name: r.get(0)?, total: r.get::<_, i64>(1)?.max(0) as u64, calls: r.get::<_, i64>(2)?.max(0) as u64 }))?;
            Ok(rows.collect::<Result<Vec<_>, _>>()?)
        };
        Ok(Some(TokenDetail {
            tokens,
            stages: parts("stage")?,
            causes: parts("CASE WHEN cause = '' THEN 'unknown' ELSE cause END")?,
            agents: parts("agent || ' ' || CASE WHEN model = '' THEN 'unknown model' ELSE model END")?,
            waste,
        }))
    }
}

/// Whether srv counts the tokens of an agent of this provider. Claude is read from its transcript wherever it runs (a
/// container, a model route); Codex from its own session files, which only a native agent has on this machine.
/// Any other provider reports no usage srv reads, so its tokens are not counted, which is not the same as none.
pub fn is_measured(provider: &str, agent_type: &str) -> bool {
    match crate::backend::providers::resolve_provider_alias(provider) {
        "claude" => true,
        "codex" => !crate::backend::runtime_adapter::RuntimeKind::of_agent_type(agent_type).is_container(),
        _ => false,
    }
}

impl Store {
    /// The agents that held each of `work_ids`, by the name the board's history gives them (an agent that claimed
    /// the task, or that the board started on it or tracked), in the order they took it. A task whose history is gone
    /// (kept 30 days after it finishes) has none.
    pub fn work_holders(&self, work_ids: &[String]) -> Result<HashMap<String, Vec<String>>, StoreError> {
        let conn = self.conn().lock().unwrap();
        let mut out: HashMap<String, Vec<String>> = HashMap::new();
        for chunk in work_ids.chunks(500) {
            let marks = vec!["?"; chunk.len()].join(",");
            let sql = format!(
                "SELECT work_id, kind, actor, body FROM db_work_events
                  WHERE kind IN ('claimed', 'started', 'tracked') AND work_id IN ({marks}) ORDER BY at, id"
            );
            let mut stmt = conn.prepare(&sql)?;
            let rows = stmt.query_map(rusqlite::params_from_iter(chunk.iter()), |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?, r.get::<_, String>(3)?)))?;
            for row in rows {
                let (id, kind, actor, body) = row?;
                let name = match kind.as_str() {
                    "claimed" => actor,
                    "started" => body.strip_prefix("on ").unwrap_or_default().to_string(),
                    _ => body.strip_suffix("'s work").unwrap_or_default().to_string(),
                };
                let held = out.entry(id).or_default();
                if !name.is_empty() && !held.iter().any(|h| h.eq_ignore_ascii_case(&name)) {
                    held.push(name);
                }
            }
        }
        Ok(out)
    }
}

/// A count as a person reads it: `950`, `12k`, `1.2M`.
pub fn short(n: u64) -> String {
    match n {
        0..=999 => n.to_string(),
        1_000..=9_999 => format!("{:.1}k", n as f64 / 1e3),
        10_000..=999_499 => format!("{}k", (n as f64 / 1e3).round() as u64),
        _ => format!("{:.1}M", n as f64 / 1e6),
    }
}

fn percent(part: u64, whole: u64) -> u64 {
    if whole == 0 {
        0
    } else {
        ((part as f64 / whole as f64) * 100.0).round() as u64
    }
}

impl TokenDetail {
    /// What the Kanban's task answer carries beside the card's `tokens` (`tokens_detail`): the splits and the waste
    /// counts, never the card's own figure again.
    pub fn for_card(&self) -> serde_json::Value {
        serde_json::json!({ "stages": self.stages, "causes": self.causes, "agents": self.agents, "waste": self.waste })
    }

    /// The one line `Tasks get` shows.
    pub fn line(&self) -> String {
        let t = &self.tokens;
        if t.calls == 0 && t.after_release.is_none() {
            // The rounds are recorded apart from the spend: a task can have rework before its first counted call.
            return if self.waste.rework_rounds > 0 { format!("tokens: none counted yet, rework {}", self.waste.rework_rounds) } else { "tokens: none counted yet".to_string() };
        }
        let mut out = format!(
            "tokens: {} total (fresh {}, cache read {}, cache write {}, output {}",
            short(t.total),
            short(t.fresh_input),
            short(t.cache_read),
            short(t.cache_write),
            short(t.output)
        );
        if let Some(thinking) = t.thinking {
            out.push_str(&format!(", thinking {}", short(thinking)));
        }
        out.push(')');
        for stage in self.stages.iter().take(2).filter(|s| t.total > 0 && percent(s.total, t.total) > 0) {
            out.push_str(&format!(", {} {}%", stage.name, percent(stage.total, t.total)));
        }
        if let Some(hit) = t.cache_hit {
            out.push_str(&format!(", cache hit {}%", (hit * 100.0).round() as u64));
        }
        if self.waste.rework_rounds > 0 {
            out.push_str(&format!(", rework {}", self.waste.rework_rounds));
        }
        if let Some(late) = t.after_release {
            let when = t.closed_as.as_deref().map_or("release".to_string(), |how| format!("it was {how}"));
            out.push_str(&format!(", +{} after {when}", short(late)));
        }
        out
    }

    /// The lines of the waste signals: the growth after each tool, the counts, and the rounds of review the bot and
    /// Codex made, whose tokens are not counted.
    fn waste_lines(&self) -> Vec<String> {
        let w = &self.waste;
        let mut out = Vec::new();
        if !w.tools.is_empty() {
            let shown: Vec<String> = w.tools.iter().take(TOP).map(|x| format!("{} {} answers, {} in all, largest {}", x.tool, x.calls, short(x.total), short(x.largest))).collect();
            out.push(format!("Prompt growth after each tool: {}", shown.join("; ")));
        }
        let mut waste = vec![format!("rework rounds {}", w.rework_rounds), format!("CI rounds {}", w.ci_rounds), format!("repeated reads {}", w.repeated_reads), format!("compactions {}", w.compactions)];
        if w.rebuilt_calls > 0 {
            waste.push(format!("rebuild after compaction {} calls, {} tokens ({}% of the total)", w.rebuilt_calls, short(w.rebuilt_tokens), percent(w.rebuilt_tokens, w.total_tokens)));
        }
        out.push(format!("Waste signals: {}", waste.join(", ")));
        if w.outside_review_rounds > 0 {
            out.push(format!("Outside review: {} rounds, tokens not counted (the review bot and Codex report no usage)", w.outside_review_rounds));
        }
        out
    }

    /// What `Tasks tokens` answers: the whole tally and where it went, in lines an agent can read at a glance.
    pub fn text(&self, name: &str) -> String {
        let t = &self.tokens;
        let mut out = vec![format!("{name}: {} tokens ({}), {} calls", short(t.total), match (t.is_final, t.closed_as.as_deref()) { (true, Some(how)) => format!("final, {how}"), (true, None) => "final, released".to_string(), _ => "so far".to_string() }, t.calls)];
        if t.calls == 0 && t.after_release.is_none() {
            out.push("Nothing counted for this task yet. AgentMux counts tokens for you: do not count or report your own.".to_string());
            // Rounds are counted apart from the spend, so they can be there before the first counted call.
            if self.waste.has_counts() {
                out.extend(self.waste_lines());
            }
            return out.join("\n");
        }
        let mut buckets = format!("  fresh input {}, cache read {}, cache write {}, output {}", short(t.fresh_input), short(t.cache_read), short(t.cache_write), short(t.output));
        if let Some(thinking) = t.thinking {
            buckets.push_str(&format!(", thinking {}", short(thinking)));
        }
        if let Some(hit) = t.cache_hit {
            buckets.push_str(&format!("; cache hit {}%", (hit * 100.0).round() as u64));
        }
        out.push(buckets);
        let list = |label: &str, parts: &[Part]| {
            let shown: Vec<String> = parts.iter().take(TOP).map(|p| format!("{} {} ({}%)", p.name, short(p.total), percent(p.total, t.total))).collect();
            (!shown.is_empty()).then(|| format!("{label}: {}", shown.join(", ")))
        };
        out.extend(list("By stage", &self.stages));
        out.extend(list("By cause", &self.causes));
        out.extend(list("By agent and model", &self.agents));
        out.extend(self.waste_lines());
        if let Some(late) = t.after_release {
            let after = t.closed_as.as_deref().map_or("release".to_string(), |how| format!("the task was {how}"));
            out.push(format!("After {after}: +{} tokens, not part of the final figure", short(late)));
        }
        out.join("\n")
    }
}

#[cfg(test)]
#[path = "work_tokens_tests.rs"]
mod tests;
