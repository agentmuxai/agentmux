// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The signed files' shapes and the checks that need nothing but the bytes and the keys.
//!
//! Each file is three parts: the **body**, an **envelope** that names the body by its hash and says which kind of file it
//! is, and **signature** lines over the envelope's exact bytes (`<key id> <base64 Ed25519 signature>`). The envelope is a
//! few hundred bytes however large the body grows. Unknown fields are refused. Formats may still grow while no build
//! trusts a key; after that a new field needs a new format.

use std::collections::{BTreeMap, BTreeSet};

use base64::engine::general_purpose::STANDARD as BASE64;
use base64::Engine;
use ed25519_dalek::{Signature, VerifyingKey};
use serde::{Deserialize, Serialize};

use super::Keys;
use crate::backend::cli_install::is_safe_version_component;
use crate::backend::memory::record::sha256_hex;

const FORMAT: u32 = 1;
const HOUR_MS: i64 = 60 * 60 * 1000;
/// How far ahead of this computer's clock a file may say it was issued: clocks are often wrong by hours.
pub const CLOCK_SLACK_MS: i64 = 48 * HOUR_MS;
/// The longest a file may call itself valid.
pub const LONGEST_VALIDITY_MS: i64 = 90 * 24 * HOUR_MS;

/// What a signed file is. It is inside what is signed, so one kind cannot be passed off as another.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Manifest,
    Status,
    Revocation,
}

impl Kind {
    pub fn name(self) -> &'static str {
        match self {
            Kind::Manifest => "manifest",
            Kind::Status => "status",
            Kind::Revocation => "revocation",
        }
    }
}

/// One signed file as it was fetched. Kept whole, so it is checked again each time it is read.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Signed {
    pub envelope: String,
    pub signatures: String,
    pub body: String,
    /// What a newer build kept beside the three.
    #[serde(flatten)]
    pub more: serde_json::Map<String, serde_json::Value>,
}

impl Signed {
    pub(super) fn same_file(&self, other: &Signed) -> bool {
        (&self.envelope, &self.signatures, &self.body) == (&other.envelope, &other.signatures, &other.body)
    }
}

/// Why a file was not taken.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refused {
    /// No signature by a key trusted for this kind of file.
    Unsigned,
    Malformed(String),
    WrongKind,
    /// The body is not the one the envelope names.
    BodyHash,
    /// Issued further ahead of this computer's clock than [`CLOCK_SLACK_MS`].
    FromTheFuture,
    /// Valid for no time, or for longer than [`LONGEST_VALIDITY_MS`].
    Validity,
    /// A lower sequence than one already seen, or the same one with other content.
    Older,
    /// A status file for a manifest this computer does not hold.
    OtherManifest,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Envelope {
    format: u32,
    kind: Kind,
    sha256: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    pub format: u32,
    pub sequence: u64,
    /// Unix milliseconds, as `valid_until`.
    pub issued_at: i64,
    pub valid_until: i64,
    pub providers: BTreeMap<String, Provider>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Provider {
    #[serde(default)]
    pub versions: Vec<Version>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Version {
    pub version: String,
    pub status: VersionStatus,
    /// The lowest AgentMux that reads this version's output.
    #[serde(default)]
    pub requires_agentmux: Option<String>,
    /// Where it passed the checks.
    pub platforms: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum VersionStatus {
    Current,
    Offered,
    Withdrawn,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Status {
    pub format: u32,
    pub sequence: u64,
    pub issued_at: i64,
    pub valid_until: i64,
    /// The manifest this is about, by the hash of its body.
    pub manifest_sha256: String,
    /// Versions to withdraw, by provider.
    #[serde(default)]
    pub withdrawn: BTreeMap<String, BTreeSet<String>>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Revocation {
    pub format: u32,
    pub revoked: BTreeSet<String>,
}

/// The ids of the keys of `keys` for `kind`, not in `revoked`, that signed `signed` as that kind: never empty. A file
/// signed by two keys (one being rotated in) counts for both.
pub(super) fn signers(
    signed: &Signed,
    kind: Kind,
    keys: &Keys<'_>,
    revoked: &BTreeSet<String>,
) -> Result<BTreeSet<&'static str>, Refused> {
    let signed_by = |line: &str| {
        let mut parts = line.split_whitespace();
        let (Some(id), Some(sig), None) = (parts.next(), parts.next(), parts.next()) else { return None };
        let key = keys.for_kind(kind).iter().find(|k| k.id == id && !revoked.contains(k.id))?;
        let verifying = VerifyingKey::from_bytes(&key.public).ok()?;
        let sig: [u8; 64] = BASE64.decode(sig).ok()?.try_into().ok()?;
        verifying.verify_strict(signed.envelope.as_bytes(), &Signature::from_bytes(&sig)).ok().map(|()| key.id)
    };
    let by: BTreeSet<&'static str> = signed.signatures.lines().filter_map(signed_by).collect();
    if by.is_empty() {
        return Err(Refused::Unsigned);
    }
    let envelope: Envelope = parse(&signed.envelope)?;
    if envelope.format != FORMAT {
        return Err(Refused::Malformed(format!("envelope format {}", envelope.format)));
    }
    if envelope.kind != kind {
        return Err(Refused::WrongKind);
    }
    if envelope.sha256 != body_hash(signed) {
        return Err(Refused::BodyHash);
    }
    Ok(by)
}

pub(super) fn body_hash(signed: &Signed) -> String {
    sha256_hex(signed.body.as_bytes())
}

fn parse<T: for<'de> Deserialize<'de>>(text: &str) -> Result<T, Refused> {
    serde_json::from_str(text).map_err(|e| Refused::Malformed(e.to_string()))
}

fn check_format(format: u32) -> Result<(), Refused> {
    if format == FORMAT {
        Ok(())
    } else {
        Err(Refused::Malformed(format!("format {format}")))
    }
}

/// The dates a fetched file must have, on a computer that says it is `now`. Being past `valid_until` is not refused here:
/// it decides what may be offered ([`super::View::live`]).
fn check_dates(issued_at: i64, valid_until: i64, now: i64) -> Result<(), Refused> {
    if issued_at > now.saturating_add(CLOCK_SLACK_MS) {
        return Err(Refused::FromTheFuture);
    }
    if valid_until <= issued_at || valid_until.saturating_sub(issued_at) > LONGEST_VALIDITY_MS {
        return Err(Refused::Validity);
    }
    Ok(())
}

fn check_versions<'a>(mut versions: impl Iterator<Item = &'a String>) -> Result<(), Refused> {
    match versions.find(|v| !is_safe_version_component(v)) {
        Some(bad) => Err(Refused::Malformed(format!("version {bad:?}"))),
        None => Ok(()),
    }
}

/// The manifest in `body`, checked for a computer that says it is `now` (`None`: one already taken).
pub(super) fn manifest(body: &str, now: Option<i64>) -> Result<Manifest, Refused> {
    let manifest: Manifest = parse(body)?;
    check_format(manifest.format)?;
    if let Some(now) = now {
        check_dates(manifest.issued_at, manifest.valid_until, now)?;
    }
    check_versions(manifest.providers.values().flat_map(|p| p.versions.iter().map(|v| &v.version)))?;
    Ok(manifest)
}

pub(super) fn status(body: &str, now: Option<i64>) -> Result<Status, Refused> {
    let status: Status = parse(body)?;
    check_format(status.format)?;
    if let Some(now) = now {
        check_dates(status.issued_at, status.valid_until, now)?;
    }
    check_versions(status.withdrawn.values().flatten())?;
    Ok(status)
}

pub(super) fn revocation(body: &str) -> Result<Revocation, Refused> {
    let revocation: Revocation = parse(body)?;
    check_format(revocation.format)?;
    Ok(revocation)
}
