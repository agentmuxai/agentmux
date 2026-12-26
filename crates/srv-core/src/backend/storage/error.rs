// Copyright 2025, Command Line Inc.
// Copyright 2025-2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Error types for the storage layer.


#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error("not found")]
    NotFound,

    #[error("already exists")]
    #[allow(dead_code)]
    AlreadyExists,

    #[error("empty OID")]
    EmptyOID,

    #[error("version mismatch: expected {expected}, got {actual}")]
    #[allow(dead_code)]
    VersionMismatch { expected: i64, actual: i64 },

    #[error("sqlite error: {0}")]
    Sqlite(#[from] rusqlite::Error),

    #[error("json error: {0}")]
    Json(#[from] serde_json::Error),

    /// The on-disk database was written by a NEWER AgentMux binary
    /// than the one running now. Refusing to open it is the
    /// channels-design safety lock from
    /// `SPEC_DATA_CHANNELS_2026_05_24.md` §3.3 — a forward-compat
    /// guard that prevents a downgrade from silently corrupting
    /// state the newer schema added. The user must upgrade the
    /// binary or switch channels (e.g.
    /// `AGENTMUX_CHANNEL=experiment` for an empty side dir) to
    /// recover.
    #[error(
        "{db}: this AgentMux is too old to open this data — schema v{found} \
         on disk, this binary speaks v{expected}. Upgrade AgentMux, or set \
         AGENTMUX_CHANNEL=<other> to use a fresh channel."
    )]
    SchemaTooNew {
        db: String,
        found: i64,
        expected: i64,
    },

    /// A conditional write whose base no longer matches the stored row — the
    /// `base_sha256` check on Memory → Global's save
    /// (SPEC_MEMORY_FOLLOWS_THE_AGENT_2026_09_24.md §2.4). The `conflict:`
    /// prefix is load-bearing: the frontend keys its "changed since you
    /// started editing" banner on it.
    #[error("conflict: {0}")]
    Conflict(String),

    /// A save over an entry that was deleted meanwhile, in words for the person. Only a restore, or a newer write from
    /// another machine, brings a deleted entry back; saved over, it would come back without anyone asking for it.
    #[error("This entry was deleted, so your change was not saved. Restore it in Memory, or save your text as a new entry.")]
    Deleted,

    /// A stored private key is sealed with the Vault key and cannot be opened here (the key is missing, or the
    /// value was sealed with another one). Callers must not treat this as "no key": minting a fresh key over it
    /// changes the machine's identity, which every peer pins. Distinct from a table that cannot be reached.
    #[error("a sealed private key cannot be opened: {0}")]
    SealedKeyUnopenable(String),

    #[error("{0}")]
    Other(String),
}
