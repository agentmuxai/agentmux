// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Which provider CLI versions exist between AgentMux releases
//! (`docs/specs/SPEC_TOOLCHAIN_UPDATES_WITHOUT_A_RELEASE_2026_12_21.md`).
//!
//! Three kinds of signed file, each trusted only from its own kind of key:
//!
//! - the **manifest**: the versions, which of them is current or withdrawn, and until when they may be offered;
//! - the **status** file: it keeps a manifest the build already holds offerable for longer, and withdraws versions. It
//!   can add nothing: no version, package, address or script;
//! - a **revocation**: it names keys that are no longer trusted, for good.
//!
//! A build trusts the keys in [`KEYS`]. While that list is empty nothing is fetched, and the build behaves as the
//! baseline it shipped with (`baseline.json`). Nothing here starts, stops or holds up an agent: a file that is refused
//! leaves the last good one in force.

mod fetch;
mod state;
mod verify;

#[cfg(test)]
mod tests;

pub use fetch::spawn;
pub use state::{Cache, View};
pub use verify::{Kind, Manifest, Provider, Refused, Signed, Version, VersionStatus};

/// A public key, with the id signature lines name it by.
#[derive(Debug, Clone, Copy)]
pub struct Key {
    pub id: &'static str,
    pub public: [u8; 32],
}

/// The keys a build trusts, by what each may sign. An id is used once across the three.
#[derive(Debug, Clone, Copy)]
pub struct Keys<'a> {
    pub signing: &'a [Key],
    pub status: &'a [Key],
    pub recovery: &'a [Key],
}

impl Keys<'_> {
    fn for_kind(&self, kind: Kind) -> &[Key] {
        match kind {
            Kind::Manifest => self.signing,
            Kind::Status => self.status,
            Kind::Revocation => self.recovery,
        }
    }

    /// Whether there is nothing to verify a manifest with, so there is nothing to fetch.
    pub fn trusts_no_manifest(&self) -> bool {
        self.signing.is_empty()
    }
}

/// This build's keys. Empty until the publishing keys exist.
pub const KEYS: Keys<'static> = Keys { signing: &[], status: &[], recovery: &[] };

/// Where the files are served.
pub const BASE_URL: &str = "https://agentmuxai.github.io/toolchain/";
