// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The portable agent: one archive file holding what an agent is (its definition, Personal Memory and conversation),
//! written as a stream and read without trusting it. Spec: SPEC_MOVE_AN_AGENT_TO_ANOTHER_COMPUTER_2026_11_24.md
//! section 4. This module is the format only: the writer, the reader, the manifest and the definition allowlist. What
//! goes into an archive, and what is done with one that came in, is the caller's.

pub mod build;
pub mod definition;
pub mod manifest;
pub mod reader;
pub mod transcript_md;
pub mod writer;

#[cfg(test)]
mod build_tests;
#[cfg(test)]
mod tests;

pub use manifest::{Manifest, Part, SignatureState};
pub use reader::ArchiveReader;
pub use writer::ArchiveWriter;

/// The caps on one archive. A writer refuses to pass them; a reader refuses an archive whose manifest does.
#[derive(Debug, Clone, Copy)]
pub struct Limits {
    pub max_parts: usize,
    pub max_part_bytes: u64,
    pub max_total_bytes: u64,
}

impl Default for Limits {
    fn default() -> Self {
        Self { max_parts: 20_000, max_part_bytes: 4 << 30, max_total_bytes: 8 << 30 }
    }
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum ArchiveError {
    #[error("this is not an agent archive: {0}")]
    NotAnArchive(String),
    #[error("the archive has no manifest")]
    NoManifest,
    #[error("the archive's manifest is malformed: {0}")]
    Malformed(String),
    #[error("this is a {0:?} archive, not an agent archive")]
    WrongKind(String),
    #[error("this archive is format {archive}; this AgentMux reads up to format {supported}. Upgrade it, then import.")]
    TooNew { archive: u32, supported: u32 },
    #[error("the name {0:?} is not a plain relative name")]
    BadPath(String),
    #[error("the part {0:?} is in the archive twice")]
    DuplicatePart(String),
    #[error("the archive has more than {0} parts")]
    TooManyParts(usize),
    #[error("the part {0:?} is larger than the {1} bytes an archive may hold in one part")]
    PartTooBig(String, u64),
    #[error("the archive holds more than the {0} bytes an archive may")]
    TooBig(u64),
    #[error("{0:?} is a link or a directory, not a file")]
    NotPlainFile(String),
    #[error("the archive holds {0:?}, which its manifest does not list")]
    UnlistedEntry(String),
    #[error("the archive is missing {0:?}, which its manifest lists")]
    MissingEntry(String),
    #[error("{0:?} claims to be much larger than the file that holds it")]
    Bomb(String),
    #[error("the part {0:?} has been changed: {1}")]
    PartChanged(String, String),
    #[error("the archive has no part {0:?}")]
    NoSuchPart(String),
    #[error("{0}")]
    Io(String),
}
