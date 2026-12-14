// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The picture a sign-in step leaves in the Vault's history (docs/specs/SPEC_AGENT_SIGN_IN_AUTONOMY_2026_12_12.md §4.4):
//! one masked screenshot of the pane, taken by AgentMux after the step an agent made, kept for the person, and named by
//! its hash in the row's references (`shot:<sha256>`). A capture that cannot be made or checked for secret fields leaves
//! the row without a picture and says why in a `noshot:` reference; the sign-in itself is never held up or failed by it.

use super::screenshot_redact::audit_shot;
use super::AppState;
use crate::backend::vault;

/// What a row's reference starts with when its step has no picture, followed by why.
pub(crate) const NO_SHOT: &str = "noshot:";

/// The references of a row for a step on `pane`: its picture, or the reason there is none.
pub(crate) async fn refs_for(state: &AppState, pane: &str) -> Vec<String> {
    match audit_shot::take(state, pane).await {
        Ok(shot) => shot.refs(),
        Err(why) => vec![format!("{NO_SHOT}{why}")],
    }
}

/// [`vault::record_line`] for a step an agent made on `pane`, with the pane's picture.
pub(crate) async fn record_with_shot(state: &AppState, pane: &str, line: vault::Line<'_>) {
    let refs = refs_for(state, pane).await;
    vault::record_line_with_refs(&state.identity_store, line, &refs);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_missing_picture_is_a_noshot_reference_with_its_reason() {
        let reference = format!("{NO_SHOT}{}", "no picture of the pane: the host returned no image");
        assert!(reference.starts_with("noshot:no picture"));
        assert_eq!(audit_shot::AuditShot { sha256: "a".repeat(64), file: format!("{}.png", "a".repeat(64)), bytes: 1, at: 1 }.refs(), vec![format!("shot:{}", "a".repeat(64))]);
    }
}
