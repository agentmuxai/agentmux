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

use super::browser_signin_code::Ask;
use super::AppState;
use crate::backend::vault::{self, totp};

/// A note older than this is dropped: a click long after the code step is not the submit of that step.
const KEEP_MS: i64 = 12 * 60 * 1000;

/// What the code step typed in a pane, keyed by the pane, and who asked: what the checks made again before a fresh code need.
struct Typed {
    entry: String,
    label: String,
    origin: String,
    agent: String,
    agent_id: String,
    pane: Option<String>,
    agent_pane: String,
    profile: String,
    incognito: bool,
    reason: String,
    created: i64,
    updated: i64,
    step: u64,
    at_ms: i64,
    /// The page's address when the code was typed: a click on any other page is not the submit of that code.
    url: String,
}

static TYPED: LazyLock<Mutex<HashMap<String, Typed>>> = LazyLock::new(|| Mutex::new(HashMap::new()));

/// The code step typed a code for `step` into `block_id`'s page. Notes older than [`KEEP_MS`] are dropped here, so a pane that
/// never has a click approved leaves nothing behind. A page whose address can't be read leaves no note.
pub(super) async fn remember(state: &AppState, a: &Ask<'_>, entry: &str, label: &str, origin: &str, versions: (i64, i64), step: u64) {
    let Ok(url) = super::browser_bypass_routes::page_url(state, a.block_id).await else { return };
    let (created, updated) = versions;
    let at_ms = agentmux_common::time::now_ms();
    let typed = Typed {
        entry: entry.into(),
        label: label.into(),
        origin: origin.into(),
        agent: a.agent.into(),
        agent_id: a.agent_id.into(),
        pane: a.pane.map(str::to_string),
        agent_pane: a.agent_pane.clone(),
        profile: a.profile.into(),
        incognito: a.incognito,
        reason: a.reason.into(),
        created,
        updated,
        step,
        at_ms,
        url,
    };
    let mut notes = TYPED.lock();
    notes.retain(|_, n| at_ms - n.at_ms < KEEP_MS);
    notes.insert(a.block_id.to_string(), typed);
}

/// Whether a note of `step` made at `at_ms` still stands at `now_ms` with the login's step now `current`: only a note that is
/// recent and whose step has passed asks for a fresh code.
fn wants_fresh(step: u64, current: u64, at_ms: i64, now_ms: i64) -> bool {
    now_ms - at_ms < KEEP_MS && current > step
}

/// Called right before an approved click is made in `block_id`: types a fresh code if the one typed there has expired. It
/// is best effort, and the click is made whatever happens here. Only the first approved click after a code was typed counts,
/// and only on the page the code was typed into; the login must still be one this agent may use in this pane, and one the
/// person does not hold back behind a question (those ask for every code).
pub(crate) async fn refresh_before_click(state: &AppState, block_id: &str) {
    let Some(typed) = TYPED.lock().remove(block_id) else { return };
    if agentmux_common::time::now_ms() - typed.at_ms >= KEEP_MS {
        return;
    }
    if super::browser_bypass_routes::page_url(state, block_id).await.ok().as_deref() != Some(typed.url.as_str()) {
        return;
    }
    let ask = Ask {
        block_id,
        agent: &typed.agent,
        agent_id: &typed.agent_id,
        pane: typed.pane.as_deref(),
        agent_pane: typed.agent_pane.clone(),
        profile: &typed.profile,
        incognito: typed.incognito,
        entry: Some(&typed.entry),
        reason: &typed.reason,
    };
    if !super::browser_signin_code::still_usable(state, &ask, (&typed.origin, typed.created, typed.updated)).await {
        return;
    }
    let (store, entry, created) = (state.identity_store.clone(), typed.entry.clone(), typed.created);
    let key = (block_id.to_string(), typed.entry.clone());
    let made = tokio::task::spawn_blocking(move || {
        let seed = totp::Totp::parse(&vault::value_for_fill(&store, &entry, created, "totp")?)?;
        let now_ms = agentmux_common::time::now_ms();
        let now = now_ms as u64 / 1000;
        let current = now / seed.period();
        if !wants_fresh(typed.step, current, typed.at_ms, now_ms) {
            return Ok(None);
        }
        // As the code step does: the same step is never typed twice in a pane, and that is checked before a code is counted.
        if super::browser_signin_code::LAST.lock().get(&key) == Some(&current) {
            return Ok(None);
        }
        vault::code_pace::code_pace().admit(&entry, now_ms)?;
        if super::browser_signin_code::LAST.lock().insert(key, current) == Some(current) {
            vault::code_pace::code_pace().refund(&entry, now_ms);
            return Ok(None);
        }
        Ok::<_, String>(Some((seed.code_at(now)?, typed)))
    })
    .await;
    let Ok(Ok(Some((code, typed)))) = made else { return };
    let body = json!({ "block_id": block_id, "origin": typed.origin, "code": code.as_str() });
    let sent = super::ui_handlers::proxy_value(state, "totp_fill", body, Duration::from_secs(30)).await;
    drop(code);
    // A page that had the code and refused it is a failure, as it is in the code step.
    let kept = sent.as_ref().ok().is_some_and(|v| v.get("filled").and_then(|f| f.as_bool()) != Some(false));
    let outcome = if kept { "retyped" } else { "failed" };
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
