// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! `--import-test-account` (or `AGENTMUX_IMPORT_TEST_ACCOUNT=1`): a test build copies the test account's Vault entries, and only
//! those, from `stable` on this computer (SPEC_CHANNELS_FULLY_ISOLATED_2026_12_17.md section 4.3).
//!
//! A test build starts with nothing of the person's. The person who typed the flag gave the consent, so nothing is asked, and
//! the copy is exactly the Vault entries tagged `test-account`: no account, agent, memory or other entry comes with it. It
//! adds what is missing and changes nothing else, so running it on every launch is harmless.

use std::sync::Arc;

use rusqlite::Connection;

use crate::backend::storage::store::Store;
use crate::channel_import::{locate, run, Options, Plan, ProcessSecrets, Stores, VaultFilter};

/// The tag the test account's Vault entries carry.
const TEST_ACCOUNT_TAG: &str = "test-account";

fn requested() -> bool {
    std::env::args().any(|a| a == "--import-test-account")
        || std::env::var("AGENTMUX_IMPORT_TEST_ACCOUNT").is_ok_and(|v| matches!(v.trim(), "1" | "true" | "yes"))
}

/// The person's own AgentMux folder, whatever folder an isolated run was pointed at.
fn real_home() -> Option<std::path::PathBuf> {
    agentmux_common::home::dir().map(|h| h.join(".agentmux"))
}

pub(super) fn run_if_requested(identity_store: &Arc<Store>) {
    if !requested() {
        return;
    }
    let channel = std::env::var("AGENTMUX_CHANNEL").unwrap_or_default();
    if agentmux_common::data_paths::owns_legacy_state(&channel) {
        tracing::warn!("import-test-account: this channel is stable's own data; nothing to copy into it");
        return;
    }
    let Some(home) = real_home() else { return };
    let source = match locate::locate_source(&home, "stable") {
        Ok(s) => s,
        Err(e) => {
            tracing::warn!(error = %e, "import-test-account: cannot find stable's data");
            return;
        }
    };
    let flags = rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX;
    let Some(src_identity) = source.identity.as_ref().and_then(|p| Connection::open_with_flags(p, flags).ok()) else {
        tracing::warn!("import-test-account: stable has no Vault to read");
        return;
    };
    let guard = match identity_store.conn().lock() {
        Ok(c) => c,
        Err(e) => e.into_inner(),
    };
    // The Vault's own rule for a key made at start: none while the destination Vault holds an entry or sealed data exists,
    // none where the keychain could ask a person, none on a build that must not make it. Otherwise the import has no key to
    // seal with and stops here.
    let entries: i64 = guard.query_row("SELECT COUNT(*) FROM db_vault_entries", [], |r| r.get(0)).unwrap_or(0);
    if let Err(why) = crate::backend::vault::seal::prime_for_sync(entries) {
        tracing::warn!(why = %why, "import-test-account: no Vault key to seal the copy with yet; skipped");
        return;
    }
    let plan = Plan {
        from: "stable",
        src: Stores { store: None, identity: Some(&src_identity), objects: None },
        dst: Stores { store: None, identity: Some(&*guard), objects: None },
        dst_identities_dir: None,
        now_ms: agentmux_common::time::now_ms(),
    };
    let secrets = ProcessSecrets { source_channel: "stable".to_string(), source_secrets_dir: source.secrets_dir.clone() };
    let opts = Options { vault: Some(VaultFilter::Tag(TEST_ACCOUNT_TAG.to_string())), ..Options::default() };
    let report = run(&plan, &secrets, &opts);
    tracing::info!(copied = report.vault_copied.len(), already_here = report.vault_present, unreadable = report.vault_unreadable.len(), "import-test-account: done");
    for note in report.vault_unreadable.iter().chain(report.notes.iter()) {
        tracing::warn!(note = %note, "import-test-account");
    }
}
