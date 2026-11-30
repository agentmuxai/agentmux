// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Writes an agent archive as a stream: each part is read from its source and written to the file as it goes,
//! hashed per chunk on the way, so a history of any size never sits in memory (and never goes through base64).
//! The manifest is written last, because it holds what the parts turned out to be.

use std::collections::HashSet;
use std::io::{Read, Seek, Write};

use sha2::{Digest, Sha256};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

use super::manifest::{valid_part_path, AgentInfo, Manifest, Part, Signature, Source, CHUNK_BYTES, FORMAT, KIND, MANIFEST_NAME};
use super::{ArchiveError, Limits};

/// Signs the manifest's bytes: returns the signer's public key and the signature, or `None` when this computer
/// cannot sign (the archive is then written unsigned).
pub type Signer<'a> = &'a dyn Fn(&[u8]) -> Option<([u8; 32], [u8; 64])>;

pub struct ArchiveWriter<W: Write + Seek> {
    zip: ZipWriter<W>,
    parts: Vec<Part>,
    names: HashSet<String>,
    total: u64,
    limits: Limits,
}

impl<W: Write + Seek> ArchiveWriter<W> {
    pub fn new(out: W, limits: Limits) -> Self {
        Self { zip: ZipWriter::new(out), parts: Vec::new(), names: HashSet::new(), total: 0, limits }
    }

    /// Adds the part `path`, reading `source` to its end. Refused when the name is not a plain relative one, is
    /// there already, or the part or the whole archive would pass its cap; the file is then unusable and is to be
    /// discarded.
    pub fn add_part(&mut self, path: &str, source: &mut dyn Read) -> Result<&Part, ArchiveError> {
        if !valid_part_path(path) {
            return Err(ArchiveError::BadPath(path.to_string()));
        }
        if self.parts.len() >= self.limits.max_parts {
            return Err(ArchiveError::TooManyParts(self.limits.max_parts));
        }
        if !self.names.insert(path.to_string()) {
            return Err(ArchiveError::DuplicatePart(path.to_string()));
        }
        let options = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated).large_file(true);
        self.zip.start_file(path, options).map_err(|e| ArchiveError::Io(e.to_string()))?;

        let room = self.limits.max_total_bytes.saturating_sub(self.total).min(self.limits.max_part_bytes);
        let mut whole = Sha256::new();
        let mut chunks = Vec::new();
        let mut size = 0u64;
        let mut buf = vec![0u8; CHUNK_BYTES as usize];
        loop {
            let n = fill(source, &mut buf).map_err(|e| ArchiveError::Io(e.to_string()))?;
            if n == 0 {
                break;
            }
            size += n as u64;
            if size > room {
                return Err(if size > self.limits.max_part_bytes { ArchiveError::PartTooBig(path.to_string(), self.limits.max_part_bytes) } else { ArchiveError::TooBig(self.limits.max_total_bytes) });
            }
            whole.update(&buf[..n]);
            chunks.push(hex::encode(Sha256::digest(&buf[..n])));
            self.zip.write_all(&buf[..n]).map_err(|e| ArchiveError::Io(e.to_string()))?;
            if (n as u64) < CHUNK_BYTES {
                break;
            }
        }
        self.total += size;
        self.parts.push(Part { path: path.to_string(), size, sha256: hex::encode(whole.finalize()), chunks });
        Ok(self.parts.last().expect("just pushed"))
    }

    pub fn add_bytes(&mut self, path: &str, bytes: &[u8]) -> Result<&Part, ArchiveError> {
        self.add_part(path, &mut &*bytes)
    }

    /// The bytes added so far.
    pub fn total_bytes(&self) -> u64 {
        self.total
    }

    /// Writes the manifest and closes the file. Returns the manifest and the file's writer.
    pub fn finish(mut self, agent: AgentInfo, source: Source, created_at: i64, signer: Option<Signer<'_>>) -> Result<(Manifest, W), ArchiveError> {
        let mut manifest = Manifest { kind: KIND.to_string(), format: FORMAT, created_at, agent, source, parts: self.parts, signature: None };
        if let Some(sign) = signer {
            if let Some((public_key, signature)) = sign(&manifest.signed_bytes()) {
                use base64::Engine;
                let b64 = base64::engine::general_purpose::STANDARD;
                manifest.signature = Some(Signature { alg: "ed25519".to_string(), public_key: b64.encode(public_key), value: b64.encode(signature) });
            }
        }
        let json = serde_json::to_vec_pretty(&manifest).map_err(|e| ArchiveError::Io(e.to_string()))?;
        let options = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
        self.zip.start_file(MANIFEST_NAME, options).map_err(|e| ArchiveError::Io(e.to_string()))?;
        self.zip.write_all(&json).map_err(|e| ArchiveError::Io(e.to_string()))?;
        let out = self.zip.finish().map_err(|e| ArchiveError::Io(e.to_string()))?;
        Ok((manifest, out))
    }
}

/// Reads until `buf` is full or the source ends.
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
