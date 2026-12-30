// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The manifest of an agent archive: what is in it, with a hash per part and per chunk, and the signature of the
//! computer that wrote it (SPEC_MOVE_AN_AGENT_TO_ANOTHER_COMPUTER section 4).
//!
//! The manifest is the only thing a reader trusts before it has read a part: it names every part, its size and the
//! SHA-256 of each 256 KiB chunk of it, so a part is checked chunk by chunk as it is read and a chunk can be
//! checked alone when the archive travels in chunks. It holds no map, only structs and lists, so serializing it
//! twice gives the same bytes: that is what the signature covers.

use serde::{Deserialize, Serialize};

/// The `kind` of an agent archive. A bundle archive has a different one and neither importer takes the other.
pub const KIND: &str = "agent";
/// The format this build writes and the newest it reads.
pub const FORMAT: u32 = 1;
/// The size of one chunk of a part (the last one may be shorter).
pub const CHUNK_BYTES: u64 = 256 * 1024;
/// The name of the manifest inside the archive file. No part may have it.
pub const MANIFEST_NAME: &str = "manifest.json";
/// The part a hand-over writes: the agent was stopped where the file was made and marked as on its way, so the file is the
/// agent itself arriving and not a copy of one that still runs there. It is a part, so the signature and the chunk hashes
/// cover it; a reader that does not know it ignores it, as it ignores any part it does not place.
pub const HANDOVER_PART: &str = "handover.json";
/// What the signature covers besides the manifest, so a signature made here cannot be read as one made for
/// anything else the same key signs.
pub const SIGN_DOMAIN: &[u8] = b"amx-agent-archive-v1\0";

/// One file of the archive.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Part {
    pub path: String,
    pub size: u64,
    /// SHA-256 of the whole part, lowercase hex.
    pub sha256: String,
    /// SHA-256 of each chunk, in order, lowercase hex.
    pub chunks: Vec<String>,
}

/// The agent the archive is of.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentInfo {
    pub uid: String,
    pub name: String,
    pub slug: String,
}

/// The computer that wrote it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Source {
    pub instance_id: String,
    pub host_hint: String,
    /// The version of AgentMux that wrote it.
    pub app_version: String,
    /// `windows`, `linux` or `macos`: the paths in the conversation refer to it.
    pub os: String,
}

/// The signature of the manifest by the writing computer's instance key.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Signature {
    pub alg: String,
    /// The signer's public key, standard base64. A reader says who signed; whether it trusts that key is its own
    /// decision (a pinned computer, or not).
    pub public_key: String,
    /// The signature, standard base64.
    pub value: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    pub kind: String,
    pub format: u32,
    /// Milliseconds since the epoch.
    pub created_at: i64,
    pub agent: AgentInfo,
    pub source: Source,
    pub parts: Vec<Part>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signature: Option<Signature>,
}

impl Manifest {
    /// The bytes the signature covers: the domain tag and the manifest as it is without its signature.
    pub fn signed_bytes(&self) -> Vec<u8> {
        let mut bare = self.clone();
        bare.signature = None;
        let mut out = SIGN_DOMAIN.to_vec();
        out.extend(serde_json::to_vec(&bare).unwrap_or_default());
        out
    }

    /// Whether the file was written by a hand-over: the agent it holds does not run where the file was made.
    pub fn was_handed_over(&self) -> bool {
        self.part(HANDOVER_PART).is_some()
    }

    /// The part at `path`.
    pub fn part(&self, path: &str) -> Option<&Part> {
        self.parts.iter().find(|p| p.path == path)
    }

    /// The bytes of all parts, as the manifest declares them.
    pub fn total_bytes(&self) -> u64 {
        self.parts.iter().map(|p| p.size).sum()
    }
}

/// Whether the manifest's signature verified.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SignatureState {
    /// No signature: the archive is from a computer that did not sign it, or was unsigned on purpose.
    Unsigned,
    /// A signature that verifies under the key it names. Whether that key is one the reader trusts is for the caller.
    Valid { public_key: [u8; 32] },
    /// A signature that does not verify, or is malformed. Never trusted.
    Invalid,
}

/// The number of chunks a part of `size` bytes has.
pub fn chunk_count(size: u64) -> u64 {
    size.div_ceil(CHUNK_BYTES)
}

/// Whether `path` is a name a part may have: relative, `/`-separated, plain components, nothing a file system
/// reads as something else (a parent, a drive, a device name, a trailing dot or space).
pub fn valid_part_path(path: &str) -> bool {
    if path.is_empty() || path.len() > 240 || path == MANIFEST_NAME {
        return false;
    }
    if path.chars().any(|c| c.is_control() || matches!(c, '\\' | ':' | '<' | '>' | '"' | '|' | '?' | '*')) {
        return false;
    }
    path.split('/').all(|part| {
        if part.is_empty() || part == "." || part == ".." || part.ends_with('.') || part.ends_with(' ') || part.starts_with(' ') {
            return false;
        }
        let stem = part.split('.').next().unwrap_or("").to_ascii_uppercase();
        !matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL" | "CLOCK$")
            && !(stem.len() == 4 && (stem.starts_with("COM") || stem.starts_with("LPT")) && stem.as_bytes()[3].is_ascii_digit())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn part_paths_are_plain_relative_names() {
        for ok in ["agent.json", "memory/notes.md", "history/archive-1700.jsonl", "a/b/c.txt"] {
            assert!(valid_part_path(ok), "{ok}");
        }
        for bad in [
            "", "/abs", "../x", "a/../b", "a//b", "./a", "a\\b", "C:/x", "c:x", "a/", "con", "memory/NUL.txt", "lpt1", "a.", "a /b", "manifest.json", "x\u{0}y",
            "a?b",
        ] {
            assert!(!valid_part_path(bad), "{bad:?}");
        }
    }

    #[test]
    fn a_part_of_one_byte_over_a_chunk_has_two_chunks() {
        assert_eq!(chunk_count(0), 0);
        assert_eq!(chunk_count(1), 1);
        assert_eq!(chunk_count(CHUNK_BYTES), 1);
        assert_eq!(chunk_count(CHUNK_BYTES + 1), 2);
    }
}
