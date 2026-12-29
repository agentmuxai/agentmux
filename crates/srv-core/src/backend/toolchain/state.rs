// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The last good files, what has been seen and what is withdrawn, kept on disk.
//!
//! The rules that need memory live here: a sequence never goes back, a withdrawn version stays withdrawn, and a revoked
//! key's files stop counting, including what they withdrew and the sequences they claimed (so a stolen key cannot shut out
//! later honest files).

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::verify::{self, Kind, Manifest, Refused, Signed};
use super::Keys;

/// The highest sequence taken from one key, and the content it came with.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Seen {
    sequence: u64,
    sha256: String,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct Stored {
    manifest: Option<Signed>,
    status: Option<Signed>,
    #[serde(default)]
    revocations: Vec<Signed>,
    /// By key id.
    #[serde(default)]
    manifest_seen: BTreeMap<String, Seen>,
    #[serde(default)]
    status_seen: BTreeMap<String, Seen>,
    /// Withdrawn versions by provider, by the key that withdrew them.
    #[serde(default)]
    withdrawn: BTreeMap<String, BTreeMap<String, BTreeSet<String>>>,
}

/// The manifest in force.
#[derive(Debug, Clone)]
pub struct View {
    pub manifest: Manifest,
    /// Whether anything new may be offered or installed from it: its own dates, or a status file's, have not run out.
    pub live: bool,
}

pub struct Cache {
    path: PathBuf,
    stored: Stored,
    /// The file is there and could not be read, so it is not written over: it may hold withdrawals and revocations.
    unread: bool,
}

impl Cache {
    /// What `path` holds. A file that is missing, unreadable or not this shape is an empty cache: the build's baseline.
    pub fn load(path: &Path) -> Cache {
        Cache::from_read(path, std::fs::read(path))
    }

    pub(super) fn from_read(path: &Path, read: std::io::Result<Vec<u8>>) -> Cache {
        let unread = read.as_ref().is_err_and(|e| e.kind() != std::io::ErrorKind::NotFound);
        let stored = read.ok().and_then(|bytes| serde_json::from_slice(&bytes).ok()).unwrap_or_default();
        Cache { path: path.to_path_buf(), stored, unread }
    }

    pub fn save(&self) -> std::io::Result<()> {
        if self.unread {
            return Err(std::io::Error::other("the file could not be read, so it is left as it is"));
        }
        if let Some(dir) = self.path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let bytes = serde_json::to_vec(&self.stored).map_err(std::io::Error::other)?;
        agentmux_common::settings_file::write_atomic(&self.path, &bytes)
    }

    /// The keys revoked by a revocation a recovery key signed. A recovery key cannot be revoked.
    fn revoked(&self, keys: &Keys<'_>) -> BTreeSet<String> {
        let none = BTreeSet::new();
        self.stored
            .revocations
            .iter()
            .filter(|signed| verify::signer(signed, Kind::Revocation, keys, &none).is_ok())
            .filter_map(|signed| verify::revocation(&signed.body).ok())
            .flat_map(|r| r.revoked)
            .filter(|id| !keys.recovery.iter().any(|k| k.id == id))
            .collect()
    }

    /// Takes a revocation and drops what the keys it names had said.
    pub fn take_revocation(&mut self, signed: Signed, keys: &Keys<'_>) -> Result<(), Refused> {
        verify::signer(&signed, Kind::Revocation, keys, &BTreeSet::new())?;
        verify::revocation(&signed.body)?;
        if !self.stored.revocations.contains(&signed) {
            self.stored.revocations.push(signed);
        }
        let revoked = self.revoked(keys);
        let stored = &mut self.stored;
        stored.manifest_seen.retain(|id, _| !revoked.contains(id));
        stored.status_seen.retain(|id, _| !revoked.contains(id));
        stored.withdrawn.retain(|id, _| !revoked.contains(id));
        for (held, kind) in [(&mut stored.manifest, Kind::Manifest), (&mut stored.status, Kind::Status)] {
            if held.as_ref().is_some_and(|s| verify::signer(s, kind, keys, &revoked).is_err()) {
                *held = None;
            }
        }
        Ok(())
    }

    /// Takes a fetched manifest on a computer that says it is `now`.
    pub fn take_manifest(&mut self, signed: Signed, keys: &Keys<'_>, now: i64) -> Result<(), Refused> {
        let by = verify::signer(&signed, Kind::Manifest, keys, &self.revoked(keys))?;
        let manifest = verify::manifest(&signed.body, Some(now))?;
        let sha256 = verify::body_hash(&signed);
        advance(&mut self.stored.manifest_seen, by, manifest.sequence, sha256)?;
        for (provider, entry) in &manifest.providers {
            let gone = entry.versions.iter().filter(|v| v.status == verify::VersionStatus::Withdrawn);
            self.withdraw(by, provider, gone.map(|v| v.version.clone()));
        }
        self.stored.manifest = Some(signed);
        Ok(())
    }

    /// Takes a fetched status file for the manifest held.
    pub fn take_status(&mut self, signed: Signed, keys: &Keys<'_>, now: i64) -> Result<(), Refused> {
        let by = verify::signer(&signed, Kind::Status, keys, &self.revoked(keys))?;
        let status = verify::status(&signed.body, Some(now))?;
        if self.stored.manifest.as_ref().map(verify::body_hash) != Some(status.manifest_sha256) {
            return Err(Refused::OtherManifest);
        }
        advance(&mut self.stored.status_seen, by, status.sequence, verify::body_hash(&signed))?;
        for (provider, versions) in status.withdrawn {
            self.withdraw(by, &provider, versions.into_iter());
        }
        self.stored.status = Some(signed);
        Ok(())
    }

    fn withdraw(&mut self, by: &str, provider: &str, versions: impl Iterator<Item = String>) {
        let mut versions = versions.peekable();
        if versions.peek().is_some() {
            let said = self.stored.withdrawn.entry(by.to_string()).or_default();
            said.entry(provider.to_string()).or_default().extend(versions);
        }
    }

    /// Every version of `provider` that has been withdrawn. It stays so, whatever becomes of the file that said it.
    pub fn withdrawn(&self, provider: &str) -> BTreeSet<String> {
        self.stored.withdrawn.values().filter_map(|by_provider| by_provider.get(provider)).flatten().cloned().collect()
    }

    /// The manifest held, if this build still trusts it.
    pub fn view(&self, keys: &Keys<'_>, now: i64) -> Option<View> {
        let revoked = self.revoked(keys);
        let held = self.stored.manifest.as_ref()?;
        verify::signer(held, Kind::Manifest, keys, &revoked).ok()?;
        let manifest = verify::manifest(&held.body, None).ok()?;
        let renewed = self
            .stored
            .status
            .as_ref()
            .filter(|s| verify::signer(s, Kind::Status, keys, &revoked).is_ok())
            .and_then(|s| verify::status(&s.body, None).ok())
            .filter(|s| s.manifest_sha256 == verify::body_hash(held))
            .map(|s| s.valid_until);
        let live = now < renewed.unwrap_or(i64::MIN).max(manifest.valid_until);
        Some(View { manifest, live })
    }
}

/// Records `sequence` for the key `by`, refusing one that goes back. The floor is the highest any trusted key has
/// reached, so the files of a key being rotated out cannot bring an older list back.
fn advance(seen: &mut BTreeMap<String, Seen>, by: &str, sequence: u64, sha256: String) -> Result<(), Refused> {
    if let Some(highest) = seen.values().max_by_key(|s| s.sequence) {
        let same_file = sequence == highest.sequence && sha256 == highest.sha256;
        if sequence < highest.sequence || (sequence == highest.sequence && !same_file) {
            return Err(Refused::Older);
        }
    }
    seen.insert(by.to_string(), Seen { sequence, sha256 });
    Ok(())
}
