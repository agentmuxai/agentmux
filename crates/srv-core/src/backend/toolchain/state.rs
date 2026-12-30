// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The last good files, what has been seen and what is withdrawn, kept on disk.
//!
//! The rules that need memory live here: a sequence never goes back, a withdrawn version stays withdrawn, and a revoked
//! key's files stop counting, including what they withdrew and the sequences they claimed (so a stolen key cannot shut out
//! later honest files).
//!
//! One file serves every AgentMux version and channel on the computer, so what it remembers outlives an upgrade. Several
//! can run at once, older ones included: every write goes through [`Cache::update`], and a build keeps what it does not
//! know.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use super::verify::{self, Kind, Manifest, Refused, Signed};
use super::{Key, Keys};

/// The highest sequence taken from one key, and the content it came with.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Seen {
    sequence: u64,
    sha256: String,
    /// What a newer build kept here.
    #[serde(flatten)]
    more: Map<String, Value>,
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
    /// What a newer build kept here.
    #[serde(flatten)]
    more: Map<String, Value>,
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
    /// The file is there and could not be read, or is not a shape this build reads, so it is not written over: it may
    /// hold withdrawals and revocations.
    unread: bool,
}

impl Cache {
    /// What `path` holds. A file that is missing, unreadable or not this shape is an empty cache: the build's baseline.
    /// Only a missing one is ever written.
    pub fn load(path: &Path) -> Cache {
        Cache::from_read(path, std::fs::read(path))
    }

    pub(super) fn from_read(path: &Path, read: std::io::Result<Vec<u8>>) -> Cache {
        let (stored, unread) = match read {
            Ok(bytes) => match serde_json::from_slice(&bytes) {
                Ok(stored) => (stored, false),
                Err(_) => (Stored::default(), true),
            },
            Err(e) => (Stored::default(), e.kind() != std::io::ErrorKind::NotFound),
        };
        Cache { path: path.to_path_buf(), stored, unread }
    }

    /// Loads what `path` holds, lets `change` at it and writes it back while other AgentMux processes wait, so none
    /// writes back a copy read before another's write.
    pub fn update(path: &Path, change: impl FnOnce(&mut Cache)) -> std::io::Result<()> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let mut options = std::fs::OpenOptions::new();
        let lock = options.read(true).write(true).create(true).truncate(false).open(path.with_extension("lock"))?;
        crate::registry::lock_exclusive(&lock)?;
        let mut cache = Cache::load(path);
        change(&mut cache);
        cache.save()
    }

    pub(super) fn save(&self) -> std::io::Result<()> {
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
            .filter(|signed| verify::signers(signed, Kind::Revocation, keys, &none).is_ok())
            .filter_map(|signed| verify::revocation(&signed.body).ok())
            .flat_map(|r| r.revoked)
            .filter(|id| !keys.recovery.iter().any(|k| k.id == id))
            .collect()
    }

    /// Takes a revocation and drops what the keys it names had said.
    pub fn take_revocation(&mut self, signed: Signed, keys: &Keys<'_>) -> Result<(), Refused> {
        verify::signers(&signed, Kind::Revocation, keys, &BTreeSet::new())?;
        verify::revocation(&signed.body)?;
        if !self.stored.revocations.iter().any(|held| held.same_file(&signed)) {
            self.stored.revocations.push(signed);
        }
        let revoked = self.revoked(keys);
        let stored = &mut self.stored;
        stored.manifest_seen.retain(|id, _| !revoked.contains(id));
        stored.status_seen.retain(|id, _| !revoked.contains(id));
        stored.withdrawn.retain(|id, _| !revoked.contains(id));
        // A file signed by a key this build does not know is a newer build's: only a revoked key's goes.
        let none = BTreeSet::new();
        for (held, kind) in [(&mut stored.manifest, Kind::Manifest), (&mut stored.status, Kind::Status)] {
            let by_a_revoked_key = |s: &Signed| {
                verify::signers(s, kind, keys, &none).is_ok() && verify::signers(s, kind, keys, &revoked).is_err()
            };
            if held.as_ref().is_some_and(by_a_revoked_key) {
                *held = None;
            }
        }
        Ok(())
    }

    /// Takes a fetched manifest on a computer that says it is `now`.
    pub fn take_manifest(&mut self, signed: Signed, keys: &Keys<'_>, now: i64) -> Result<(), Refused> {
        let revoked = self.revoked(keys);
        let by = verify::signers(&signed, Kind::Manifest, keys, &revoked)?;
        let manifest = verify::manifest(&signed.body, Some(now))?;
        let sha256 = verify::body_hash(&signed);
        advance(&mut self.stored.manifest_seen, keys.signing, &revoked, &by, manifest.sequence, sha256)?;
        for (provider, entry) in &manifest.providers {
            let gone = entry.versions.iter().filter(|v| v.status == verify::VersionStatus::Withdrawn);
            for id in &by {
                self.withdraw(id, provider, gone.clone().map(|v| v.version.clone()));
            }
        }
        hold(&mut self.stored.manifest, signed);
        Ok(())
    }

    /// Takes a fetched status file for the manifest held.
    pub fn take_status(&mut self, signed: Signed, keys: &Keys<'_>, now: i64) -> Result<(), Refused> {
        let revoked = self.revoked(keys);
        let by = verify::signers(&signed, Kind::Status, keys, &revoked)?;
        let status = verify::status(&signed.body, Some(now))?;
        if self.stored.manifest.as_ref().map(verify::body_hash) != Some(status.manifest_sha256) {
            return Err(Refused::OtherManifest);
        }
        let sha256 = verify::body_hash(&signed);
        advance(&mut self.stored.status_seen, keys.status, &revoked, &by, status.sequence, sha256)?;
        for (provider, versions) in status.withdrawn {
            for id in &by {
                self.withdraw(id, &provider, versions.iter().cloned());
            }
        }
        hold(&mut self.stored.status, signed);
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
        verify::signers(held, Kind::Manifest, keys, &revoked).ok()?;
        let manifest = verify::manifest(&held.body, None).ok()?;
        let renewed = self
            .stored
            .status
            .as_ref()
            .filter(|s| verify::signers(s, Kind::Status, keys, &revoked).is_ok())
            .and_then(|s| verify::status(&s.body, None).ok())
            .filter(|s| s.manifest_sha256 == verify::body_hash(held))
            .map(|s| s.valid_until);
        let live = now < renewed.unwrap_or(i64::MIN).max(manifest.valid_until);
        Some(View { manifest, live })
    }
}

/// Keeps `signed` in `held`, unless it is there already, with whatever a newer build kept beside it.
fn hold(held: &mut Option<Signed>, signed: Signed) {
    if !held.as_ref().is_some_and(|h| h.same_file(&signed)) {
        *held = Some(signed);
    }
}

/// Records `sequence` for each key in `by`, refusing one that goes back. The floor is the highest reached by any key this
/// build lists and has not revoked, so the files of a key being rotated out cannot bring an older list back, and a key
/// no longer listed cannot shut honest files out.
fn advance(
    seen: &mut BTreeMap<String, Seen>,
    listed: &[Key],
    revoked: &BTreeSet<String>,
    by: &BTreeSet<&str>,
    sequence: u64,
    sha256: String,
) -> Result<(), Refused> {
    let counted = seen.iter().filter(|(id, _)| !revoked.contains(*id) && listed.iter().any(|k| k.id == id.as_str()));
    if let Some((_, highest)) = counted.max_by_key(|(_, s)| s.sequence) {
        let same_file = sequence == highest.sequence && sha256 == highest.sha256;
        if sequence < highest.sequence || (sequence == highest.sequence && !same_file) {
            return Err(Refused::Older);
        }
    }
    for id in by {
        match seen.get_mut(*id) {
            Some(own) => (own.sequence, own.sha256) = (sequence, sha256.clone()),
            None => {
                seen.insert(id.to_string(), Seen { sequence, sha256: sha256.clone(), more: Map::new() });
            }
        }
    }
    Ok(())
}
