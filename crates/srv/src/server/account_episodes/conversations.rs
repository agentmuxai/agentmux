// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A pane's conversation across a change of account. Some providers keep conversations in the account's own folder, so one
//! account's conversation can't be resumed from another's: a change keeps the pane's conversation id under the account it
//! leaves and takes up the new account's own, or starts a new session.

use serde_json::{json, Value};

use crate::backend::blockcontroller::core::META_SESSION_ID;
use crate::backend::obj::{self, Block};
use crate::server::AppState;

/// The conversation id a pane had on each account it ran on, by account id.
pub(super) const META_SESSIONS_BY_ACCOUNT: &str = "agent:sessions_by_account";

/// What a change of account did to a pane's conversation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Moved {
    /// Nothing: the provider's conversation goes with the agent, or there was none to leave.
    Unchanged,
    /// The next turn starts a new session.
    Fresh,
    /// The next turn resumes the conversation the pane had on this account before.
    Resumed,
}

/// Claude is not one of them: its conversation is copied to the new account's folder.
fn kept_by_the_account(provider: &str) -> bool {
    matches!(provider, "agy" | "codex" | "copilot" | "grok" | "gemini")
}

/// The account of `provider` the agent runs on now, its template's link included: where its conversation is.
pub(super) fn account_in_effect(state: &AppState, def_id: &str, provider: &str) -> Option<String> {
    let def = state.mstore.agent_def_list().ok()?.into_iter().find(|d| d.id == def_id)?;
    let links = crate::identity::resolver::effective_identity_links(&state.mstore, &state.identity_store, &def).ok()?;
    links.into_iter().find(|l| super::key_account::is_link_of(provider, &l.provider)).map(|l| l.account_id)
}

/// Move `block`'s conversation from account `from` to account `to`, before the pane restarts. Returns what that did and the
/// pane as it is now, which is what the restart must read.
pub(super) fn follow(state: &AppState, block: &Block, provider: &str, from: Option<&str>, to: &str) -> (Moved, Block) {
    let now = state.mstore.get::<Block>(&block.oid).ok().flatten().unwrap_or_else(|| block.clone());
    let Some(from) = from.filter(|from| *from != to && kept_by_the_account(provider)) else { return (Moved::Unchanged, now) };
    let current = obj::meta_get_string(&now.meta, META_SESSION_ID, "");
    let mut kept = now.meta.get(META_SESSIONS_BY_ACCOUNT).and_then(Value::as_object).cloned().unwrap_or_default();
    if !current.is_empty() {
        kept.insert(from.to_string(), json!(current));
    }
    let next = kept.get(to).and_then(Value::as_str).unwrap_or("").to_string();
    let moved = match (next.is_empty(), current.is_empty()) {
        (false, _) => Moved::Resumed,
        (true, false) => Moved::Fresh,
        (true, true) => return (Moved::Unchanged, now),
    };
    crate::server::prep::set_block_meta(state, &[block.oid.as_str()], &[(META_SESSION_ID, json!(next)), (META_SESSIONS_BY_ACCOUNT, Value::Object(kept))]);
    let after = state.mstore.get::<Block>(&block.oid).ok().flatten().unwrap_or(now);
    (moved, after)
}

/// The one line a restarted pane gets about it, which is also what tells the agent.
pub(super) fn say(block_id: &str, moved: Moved, label: &str) {
    let to = crate::backend::reactive::sanitize::quote_in_system_note(label);
    let text = match moved {
        Moved::Unchanged => return,
        Moved::Fresh => format!("[AgentMux] Your account changed to {to}, so this is a new session: the earlier conversation stays with the previous account. The pane still shows it. Read your history and your Personal Memory before you go on."),
        Moved::Resumed => format!("[AgentMux] Your account changed to {to}: you are back in the conversation you had on it before. What you did since is in your history, not in this conversation."),
    };
    crate::backend::blockcontroller::system_note_into_turn_or_hold(block_id, "account:conversation", &text);
}
