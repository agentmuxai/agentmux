// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Reads an agent archive without trusting it. Opening checks everything that can be checked without reading a
//! part: the manifest (kind, format, shape, paths, sizes, caps), that the file holds exactly the parts the manifest
//! names and nothing else, that no entry is a link or a directory, that no part claims a size its compressed form
//! cannot hold, and the signature. Reading a part checks it chunk by chunk **before** any chunk is handed on, so a
//! part that was changed is never used up to the point it was changed.

use std::collections::HashSet;
use std::io::{Read, Seek, Write};

use sha2::{Digest, Sha256};
use zip::ZipArchive;

use super::manifest::{chunk_count, valid_part_path, Manifest, SignatureState, CHUNK_BYTES, FORMAT, KIND, MANIFEST_NAME};
use super::{ArchiveError, Limits};

/// The most a manifest may be, whatever the number of parts.
const MAX_MANIFEST_BYTES: u64 = 16 << 20;
/// A part may not claim to be more than this many times its compressed size once it is over a megabyte: text
/// compresses well, a bomb a great deal more.
const MAX_RATIO: u64 = 1000;

pub struct ArchiveReader<R: Read + Seek> {
    zip: ZipArchive<R>,
    manifest: Manifest,
    signature: SignatureState,
}

impl<R: Read + Seek> ArchiveReader<R> {
    pub fn open(input: R, limits: Limits) -> Result<Self, ArchiveError> {
        let mut zip = ZipArchive::new(input).map_err(|e| ArchiveError::NotAnArchive(e.to_string()))?;
        let manifest = read_manifest(&mut zip)?;
        check_manifest(&manifest, &limits)?;
        check_entries(&mut zip, &manifest)?;
        let signature = check_signature(&manifest);
        Ok(Self { zip, manifest, signature })
    }

    pub fn manifest(&self) -> &Manifest {
        &self.manifest
    }

    pub fn signature(&self) -> &SignatureState {
        &self.signature
    }

    /// Streams the part `path` into `sink`, each chunk verified against the manifest before it is written, and the
    /// whole part's hash and size at the end. On an error the sink has only chunks that verified.
    pub fn read_part(&mut self, path: &str, sink: &mut dyn Write) -> Result<(), ArchiveError> {
        let part = self.manifest.part(path).ok_or_else(|| ArchiveError::NoSuchPart(path.to_string()))?.clone();
        let entry = self.zip.by_name(path).map_err(|e| ArchiveError::Io(e.to_string()))?;
        // One byte more than declared: a part longer than its manifest says is caught, not cut short.
        let mut source = entry.take(part.size + 1);
        let mut whole = Sha256::new();
        let mut buf = vec![0u8; CHUNK_BYTES as usize];
        let mut at = 0u64;
        let mut index = 0usize;
        loop {
            let n = fill(&mut source, &mut buf).map_err(|e| ArchiveError::Io(e.to_string()))?;
            if n == 0 {
                break;
            }
            at += n as u64;
            if at > part.size {
                return Err(ArchiveError::PartChanged(path.to_string(), "longer than the manifest says".to_string()));
            }
            let want = part.chunks.get(index).ok_or_else(|| ArchiveError::PartChanged(path.to_string(), "more chunks than the manifest lists".to_string()))?;
            if &hex::encode(Sha256::digest(&buf[..n])) != want {
                return Err(ArchiveError::PartChanged(path.to_string(), format!("chunk {index} does not match its hash")));
            }
            whole.update(&buf[..n]);
            sink.write_all(&buf[..n]).map_err(|e| ArchiveError::Io(e.to_string()))?;
            index += 1;
            if (n as u64) < CHUNK_BYTES {
                break;
            }
        }
        if at != part.size || index as u64 != chunk_count(part.size) {
            return Err(ArchiveError::PartChanged(path.to_string(), "shorter than the manifest says".to_string()));
        }
        if hex::encode(whole.finalize()) != part.sha256 {
            return Err(ArchiveError::PartChanged(path.to_string(), "the whole part does not match its hash".to_string()));
        }
        Ok(())
    }

    /// The part `path` as bytes, refused when it is larger than `max`.
    pub fn read_part_bytes(&mut self, path: &str, max: u64) -> Result<Vec<u8>, ArchiveError> {
        let size = self.manifest.part(path).ok_or_else(|| ArchiveError::NoSuchPart(path.to_string()))?.size;
        if size > max {
            return Err(ArchiveError::PartTooBig(path.to_string(), max));
        }
        let mut out = Vec::with_capacity(size as usize);
        self.read_part(path, &mut out)?;
        Ok(out)
    }

    /// Reads every part to its end and checks it, writing nothing: for a dry run, and before anything is placed.
    pub fn verify_all(&mut self) -> Result<(), ArchiveError> {
        let paths: Vec<String> = self.manifest.parts.iter().map(|p| p.path.clone()).collect();
        for path in paths {
            self.read_part(&path, &mut std::io::sink())?;
        }
        Ok(())
    }
}

fn read_manifest<R: Read + Seek>(zip: &mut ZipArchive<R>) -> Result<Manifest, ArchiveError> {
    let entry = zip.by_name(MANIFEST_NAME).map_err(|_| ArchiveError::NoManifest)?;
    if entry.size() > MAX_MANIFEST_BYTES {
        return Err(ArchiveError::Malformed("the manifest is too large".to_string()));
    }
    let mut bytes = Vec::new();
    entry.take(MAX_MANIFEST_BYTES + 1).read_to_end(&mut bytes).map_err(|e| ArchiveError::Io(e.to_string()))?;
    if bytes.len() as u64 > MAX_MANIFEST_BYTES {
        return Err(ArchiveError::Malformed("the manifest is too large".to_string()));
    }
    // The kind and format first, from a looser read, so a newer archive is refused as newer rather than as malformed.
    let loose: serde_json::Value = serde_json::from_slice(&bytes).map_err(|e| ArchiveError::Malformed(e.to_string()))?;
    if loose.get("kind").and_then(|k| k.as_str()) != Some(KIND) {
        return Err(ArchiveError::WrongKind(loose.get("kind").and_then(|k| k.as_str()).unwrap_or("none").to_string()));
    }
    let format = loose.get("format").and_then(|f| f.as_u64()).unwrap_or(0);
    if format > u64::from(FORMAT) {
        return Err(ArchiveError::TooNew { archive: format as u32, supported: FORMAT });
    }
    serde_json::from_slice(&bytes).map_err(|e| ArchiveError::Malformed(e.to_string()))
}

fn check_manifest(m: &Manifest, limits: &Limits) -> Result<(), ArchiveError> {
    if m.format == 0 {
        return Err(ArchiveError::Malformed("format 0".to_string()));
    }
    if m.parts.len() > limits.max_parts {
        return Err(ArchiveError::TooManyParts(limits.max_parts));
    }
    let mut seen = HashSet::new();
    let mut total = 0u64;
    for p in &m.parts {
        if !valid_part_path(&p.path) {
            return Err(ArchiveError::BadPath(p.path.clone()));
        }
        if !seen.insert(p.path.as_str()) {
            return Err(ArchiveError::DuplicatePart(p.path.clone()));
        }
        if p.size > limits.max_part_bytes {
            return Err(ArchiveError::PartTooBig(p.path.clone(), limits.max_part_bytes));
        }
        total = total.saturating_add(p.size);
        if total > limits.max_total_bytes {
            return Err(ArchiveError::TooBig(limits.max_total_bytes));
        }
        if p.chunks.len() as u64 != chunk_count(p.size) {
            return Err(ArchiveError::Malformed(format!("{}: {} chunk hashes for {} bytes", p.path, p.chunks.len(), p.size)));
        }
        if !is_hex(&p.sha256) || p.chunks.iter().any(|c| !is_hex(c)) {
            return Err(ArchiveError::Malformed(format!("{}: a hash is not 64 hex digits", p.path)));
        }
    }
    Ok(())
}

fn is_hex(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// The file holds exactly the manifest and the parts it names: no extra entry, no missing one, no link, no
/// directory, and no part that claims more than its compressed size can hold.
fn check_entries<R: Read + Seek>(zip: &mut ZipArchive<R>, m: &Manifest) -> Result<(), ArchiveError> {
    let mut names: HashSet<String> = m.parts.iter().map(|p| p.path.clone()).collect();
    names.insert(MANIFEST_NAME.to_string());
    let mut found = HashSet::new();
    for i in 0..zip.len() {
        let entry = zip.by_index_raw(i).map_err(|e| ArchiveError::Io(e.to_string()))?;
        let name = entry.name().to_string();
        if entry.is_dir() || entry.is_symlink() || entry.unix_mode().is_some_and(|mode| mode & 0o170000 != 0 && mode & 0o170000 != 0o100000) {
            return Err(ArchiveError::NotPlainFile(name));
        }
        if !names.contains(&name) {
            return Err(ArchiveError::UnlistedEntry(name));
        }
        if !found.insert(name.clone()) {
            return Err(ArchiveError::DuplicatePart(name));
        }
        if name != MANIFEST_NAME {
            let part = m.part(&name).ok_or_else(|| ArchiveError::UnlistedEntry(name.clone()))?;
            if entry.size() != part.size {
                return Err(ArchiveError::PartChanged(name, "the file's own size differs from the manifest".to_string()));
            }
            if entry.size() > 1 << 20 && entry.size() / entry.compressed_size().max(1) > MAX_RATIO {
                return Err(ArchiveError::Bomb(name));
            }
        }
    }
    if let Some(missing) = names.iter().find(|n| !found.contains(*n)) {
        return Err(ArchiveError::MissingEntry(missing.clone()));
    }
    Ok(())
}

fn check_signature(m: &Manifest) -> SignatureState {
    use base64::Engine;
    let Some(sig) = &m.signature else { return SignatureState::Unsigned };
    let b64 = base64::engine::general_purpose::STANDARD;
    let (Ok(key), Ok(value)) = (b64.decode(&sig.public_key), b64.decode(&sig.value)) else { return SignatureState::Invalid };
    let (Ok(key), Ok(value)) = (<[u8; 32]>::try_from(key.as_slice()), <[u8; 64]>::try_from(value.as_slice())) else { return SignatureState::Invalid };
    if sig.alg != "ed25519" {
        return SignatureState::Invalid;
    }
    let Ok(verifying) = ed25519_dalek::VerifyingKey::from_bytes(&key) else { return SignatureState::Invalid };
    let signature = ed25519_dalek::Signature::from_bytes(&value);
    match ed25519_dalek::Verifier::verify(&verifying, &m.signed_bytes(), &signature) {
        Ok(()) => SignatureState::Valid { public_key: key },
        Err(_) => SignatureState::Invalid,
    }
}

fn fill(source: &mut dyn Read, buf: &mut [u8]) -> std::io::Result<usize> {
    let mut at = 0;
    while at < buf.len() {
        match source.read(&mut buf[at..]) {
            Ok(0) => break,
            Ok(n) => at += n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    Ok(at)
}
