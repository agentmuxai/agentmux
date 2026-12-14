// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What Dreams passes cost, summed for the caps of `memory::dream_budget` (SPEC_DREAMS_V2 §7.2).

use rusqlite::params;

use super::store::Store;
use super::StoreError;

impl Store {
    /// What the dreams that ran at or after `since_ms` cost, in millionths of a dollar: those of `agent_id`, or of every agent
    /// when `None`. A dream is dated by when it started to run, and by when it was queued if it never did: one that waited
    /// days for a budget is spent when it runs, not when it was queued. A pass counts for the calls whose price is known:
    /// `cost_usd` adds only priced calls, so a pass on a person's plan adds nothing (it is limited by tokens, not by this), and
    /// a pass whose proposer ran on a plan and whose checker ran on the private route counts for the checker. A pass that was
    /// held or failed after a call counts for what it cost.
    pub fn dream_spent_micro_usd(&self, agent_id: Option<&str>, since_ms: i64) -> Result<u64, StoreError> {
        let conn = self.conn.lock().unwrap();
        let micro: i64 = conn.query_row(
            "SELECT CAST(ROUND(COALESCE(SUM(cost_usd), 0) * 1000000) AS INTEGER) FROM db_dreams
             WHERE COALESCE(started_at_ms, created_at_ms) >= ?1 AND (?2 IS NULL OR agent_id = ?2)",
            params![since_ms, agent_id],
            |r| r.get(0),
        )?;
        Ok(micro.max(0) as u64)
    }
}

#[cfg(test)]
mod tests {
    use crate::backend::storage::dreams::{memory_kind, trigger, Dream, DreamResult};
    use crate::backend::storage::store::Store;

    const NOW: i64 = 1_800_000_000_000;

    fn store(dir: &tempfile::TempDir) -> Store {
        Store::open_identity_store(&dir.path().join("identity-store.db")).unwrap()
    }

    /// A dream of `agent` created at `at` that cost `cost` (`None`: no price known).
    fn spent(s: &Store, id: &str, agent: &str, at: i64, cost: Option<f64>) {
        s.dream_insert(&Dream::queued(id, memory_kind::PERSONAL, agent, trigger::NIGHTLY, at)).unwrap();
        let result = DreamResult {
            model: "m".into(),
            account_id: "a".into(),
            read_set: "[]".into(),
            caps_hit: "[]".into(),
            input_tokens: 10,
            output_tokens: 5,
            cost,
        };
        assert!(s.dream_set_result(id, &result).unwrap());
    }

    #[test]
    fn the_spend_of_an_agent_and_of_all_in_a_window_counts_only_known_prices() {
        let dir = tempfile::tempdir().unwrap();
        let s = store(&dir);
        spent(&s, "a1", "agent-a", NOW, Some(0.13));
        spent(&s, "a2", "agent-a", NOW + 1_000, Some(0.02));
        spent(&s, "b1", "agent-b", NOW + 2_000, Some(0.05));
        spent(&s, "a-old", "agent-a", NOW - 1, Some(9.0));
        spent(&s, "a-plan", "agent-a", NOW + 3_000, None);
        // The proposer ran on a plan (no price) and the checker on the private route: the checker's price counts.
        spent(&s, "a-mixed", "agent-a", NOW + 3_500, None);
        assert!(s.dream_add_usage("a-mixed", 10, 5, Some(0.04)).unwrap());
        // Queued two days before the window and held for its budget, it ran inside it: it is spent now.
        spent(&s, "a-late", "agent-a", NOW - 2 * 24 * 60 * 60 * 1000, Some(0.07));
        assert!(s.dream_move("a-late", "queued", "running", "", "", NOW + 4_000).unwrap());
        assert_eq!(s.dream_spent_micro_usd(Some("agent-a"), NOW).unwrap(), 260_000, "the earlier pass is outside the window, the plan pass has no price, the late one and the mixed one count");
        assert_eq!(s.dream_spent_micro_usd(Some("agent-b"), NOW).unwrap(), 50_000);
        assert_eq!(s.dream_spent_micro_usd(None, NOW).unwrap(), 310_000);
        assert_eq!(s.dream_spent_micro_usd(Some("nobody"), NOW).unwrap(), 0);
        assert_eq!(s.dream_spent_micro_usd(None, NOW + 10_000).unwrap(), 0);
    }
}
