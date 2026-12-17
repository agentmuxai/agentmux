// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A one-time code typed into a page is good for one time step (about 30 seconds). The agent's next move is usually the
//! page's own submit button, which asks the person first, and that answer can take minutes: the code is long dead when the
//! approved click is made and the site refuses it. So the code step leaves a note of what it typed, and the approved click
//! looks at it just before it is made: if the step has moved on, the pane gets a fresh code of the same login, for the same
//! site, first (no new question: the person approved the click, and the use was approved and recorded when the first code
//! was typed). The agent never sees a digit.

use std::collections::HashMap;
use std::sync::LazyLock;
use std::time::Duration;

use parking_lot::Mutex;
use serde_json::json;

use super::AppState;
use crate::backend::vault::{self, totp};

/// A note older than this is dropped: a click long after the code step is not the submit of that step.
const KEEP_MS: i64 = 12 * 60 * 1000;

/// What the code step typed in a pane, keyed by the pane.
struct Typed {
    entry: String,
    label: String,
    origin: String,
    agent: String,
    reason: String,
    created: i64,
    updated: i64,
    step: u64,
    at_ms: i64,
}

static TYPED: LazyLock<Mutex<HashMap<String, Typed>>> = LazyLock::new(|| Mutex::new(HashMap::new()));

/// The code step typed a code for `step` into `block_id`'s page.
pub(super) fn remember(block_id: &str, entry: &str, label: &str, origin: &str, agent: &str, reason: &str, versions: (i64, i64), step: u64) {
    let (created, updated) = versions;
    let typed = Typed { entry: entry.into(), label: label.into(), origin: origin.into(), agent: agent.into(), reason: reason.into(), created, updated, step, at_ms: agentmux_common::time::now_ms() };
    TYPED.lock().insert(block_id.to_string(), typed);
}

/// Whether a note of `step` made at `at_ms` still stands at `now_ms` with the login's step now `current`: only a note that is
/// recent and whose step has passed asks for a fresh code.
fn wants_fresh(step: u64, current: u64, at_ms: i64, now_ms: i64) -> bool {
    now_ms - at_ms < KEEP_MS && current > step
}

/// Called right before an approved click is made in `block_id`: types a fresh code if the one typed there has expired. It
/// is best effort, and the click is made whatever happens here.
pub(crate) async fn refresh_before_click(state: &AppState, block_id: &str) {
    let Some(typed) = TYPED.lock().remove(block_id) else { return };
    let (store, entry, created) = (state.identity_store.clone(), typed.entry.clone(), typed.created);
    let made = tokio::task::spawn_blocking(move || {
        let row = store.vault_get(&entry).ok().flatten().ok_or("the login is gone")?;
        if (row.created_at, row.updated_at) != (typed.created, typed.updated) {
            return Err("the login changed since its code was typed".to_string());
        }
        let seed = totp::Totp::parse(&vault::value_for_fill(&store, &entry, created, "totp")?)?;
        let now_ms = agentmux_common::time::now_ms();
        let now = now_ms as u64 / 1000;
        let current = now / seed.period();
        if !wants_fresh(typed.step, current, typed.at_ms, now_ms) {
            return Ok(None);
        }
        vault::code_pace::code_pace().admit(&entry, now_ms)?;
        Ok(Some((seed.code_at(now)?, current)))
    })
    .await;
    let Ok(Ok(Some((code, current)))) = made else { return };
    // The step is taken as the code step takes it: a second code in one step is never typed.
    let key = (block_id.to_string(), typed.entry.clone());
    if super::browser_signin_code::LAST.lock().insert(key, current) == Some(current) {
        return;
    }
    let body = json!({ "block_id": block_id, "origin": typed.origin, "code": code.as_str() });
    let sent = super::ui_handlers::proxy_value(state, "totp_fill", body, Duration::from_secs(30)).await;
    drop(code);
    let outcome = if sent.is_ok() { "retyped" } else { "failed" };
    vault::record_line(&state.identity_store, vault::Line { entry_id: &typed.entry, label: &typed.label, actor: &typed.agent, action: totp::TYPED, target: &typed.origin, outcome, reason: &typed.reason });
}

#[cfg(test)]
mod tests {
    use super::{wants_fresh, KEEP_MS};

    #[test]
    fn a_code_whose_step_has_passed_gets_a_fresh_one() {
        assert!(wants_fresh(10, 11, 0, 60_000));
    }

    #[test]
    fn a_code_still_in_its_step_is_left_alone() {
        assert!(!wants_fresh(10, 10, 0, 5_000));
    }

    #[test]
    fn a_note_from_long_ago_is_not_the_submit_of_that_step() {
        assert!(!wants_fresh(10, 99, 0, KEEP_MS + 1));
    }
}
