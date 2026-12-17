// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What a login's tags and sites say about how it may be used (docs/specs/SPEC_VAULT_AGENTS_USE_SECRETS_WITHOUT_APPROVAL_RECORDED_2026_12_14.md):
//! a `master` login is the person's step for every use, a `test-account` login is a throwaway one, and a login is used only on
//! the origins it is saved for.

use std::collections::BTreeMap;

use super::signins;
use crate::backend::storage::vault::VaultRow;

/// The tag the person puts on a login that is a throwaway or dedicated test account.
pub const TEST_TAG: &str = "test-account";
/// The flag that keeps a login's every use the person's step.
pub const MASTER_TAG: &str = "master";

/// An entry's tags.
pub(super) fn tags_of(row: &VaultRow) -> Vec<String> {
    serde_json::from_str(&row.tags).unwrap_or_default()
}

/// Whether `tags` holds `tag`, however it is written.
pub(super) fn has_tag(tags: &[String], tag: &str) -> bool {
    tags.iter().any(|t| t.trim().eq_ignore_ascii_case(tag))
}

/// Whether the person tagged `row` a throwaway test account: a passkey is registered on it with no card.
pub fn is_test_account(row: &VaultRow) -> bool {
    has_tag(&tags_of(row), TEST_TAG)
}

/// Whether `row` is not a login an agent's key may be added to: an entry that is not a login, or a login flagged master.
pub fn is_person_only_login(row: &VaultRow) -> bool {
    row.kind != "login" || has_tag(&tags_of(row), MASTER_TAG)
}

/// The origins a use of `row` may name: the login's own site and the origins it also lists, each as an exact origin.
pub fn own_origins(row: &VaultRow) -> Vec<String> {
    let fields: BTreeMap<String, String> = signins::fields_of(row);
    let mut out: Vec<String> = Vec::new();
    // A site may be a login page's address (`https://example.com/login`): the use is for its origin.
    let site = fields.get(signins::SITE).and_then(|s| agentmux_common::allowed_origins::target_origin(s));
    for origin in site.into_iter().chain(signins::also_of(&fields)) {
        if !out.contains(&origin) {
            out.push(origin);
        }
    }
    out
}
