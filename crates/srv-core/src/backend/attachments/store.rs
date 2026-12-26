// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The on-disk attachment store: content-addressed originals, derived files,
//! and the retention sweep. SPEC_AGENT_PANE_IMAGE_ATTACHMENTS_2026_09_26.md §6.3.
//!
//! ```text
//! <root>/blobs/ab/<sha256>.<ext>       original bytes
//! <root>/derived/ab/<sha256>.<fp>.thumb.<ext>
//! <root>/derived/ab/<sha256>.<fp>.send.<ext>
//! <root>/derived/ab/<sha256>.<fp>.json   StoredMeta
//! <root>/derived/ab/<sha256>.sent        marker: sent to an agent at least once
//! <root>/incoming/<uuid>.part          in-flight copy / upload
//! <root>/sessions/<sha256(key)>.json     base64 inlined into one Claude session
//! <root>/derived/ab/<sha256>.<fp>.text.txt  text version of a document
//! <root>/named/<sha256>/<file name>     per-delivery copy of the original
//! ```
//!
//! `<fp>` is the transform fingerprint ([`fingerprint`]): derived bytes
//! depend on the send edge and the pipeline, not only on the original, so
//! a settings change re-derives instead of reusing stale files.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::extract;
use super::kind::{self, FileKind};
use super::process::{self, Derived};
use crate::backend::rpc_types::AttachmentInfo;

/// Bump when the derive pipeline's output changes, so existing derived
/// files stop being reused.
pub const DERIVE_VERSION: u32 = 1;

/// The key derived files are stored under for a given send edge.
pub fn fingerprint(send_max_edge: u32) -> String {
    format!("v{DERIVE_VERSION}-e{send_max_edge}")
}

/// `incoming/` files older than this are leftovers from a crash or a
/// cancelled copy.
const INCOMING_MAX_AGE: Duration = Duration::from_secs(60 * 60);

/// The shortest a file is kept, whatever the retention setting: the hold's 24 h and an hour's margin.
pub const HELD_FILES_FLOOR: Duration = Duration::from_secs(25 * 60 * 60);

/// Attachments never sent to an agent (drafts, abandoned or lost on restart)
/// are kept at most this long, instead of the full retention window.
pub const UNSENT_MAX_AGE: Duration = Duration::from_secs(7 * 24 * 60 * 60);

/// Hex SHA-256, lowercase. Every public entry point that turns an id into a
/// path validates it with this first, so an id can never carry a separator.
pub fn is_valid_id(id: &str) -> bool {
    id.len() == 64
        && id
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// What `derived/<id>.json` records about an attachment.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct StoredMeta {
    pub v: u32,
    pub mime: String,
    pub ext: String,
    pub bytes: u64,
    pub width: u32,
    pub height: u32,
    pub send_mime: String,
    pub send_ext: String,
    pub send_bytes: u64,
    pub send_width: u32,
    pub send_height: u32,
    pub thumb_mime: String,
    pub thumb_ext: String,
    #[serde(default)]
    pub first_frame_only: bool,
    // ── Any-file attachments (SPEC_AGENT_PANE_FILE_ATTACHMENTS_2026_09_26.md) ──
    // Absent in metadata written before files existed: those are images.
    /// `FileKind::as_str`: image, svg, text, pdf, word, excel, …
    #[serde(default = "default_kind")]
    pub kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub page_count: Option<u32>,
    /// Extension of the derived text version (`text.<ext>`), if one exists.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text_ext: Option<String>,
    #[serde(default)]
    pub text_bytes: u64,
    /// Why there is no text version, when one was expected.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text_note: Option<String>,
    #[serde(default)]
    pub macros: bool,
}

fn default_kind() -> String {
    "image".to_string()
}

impl StoredMeta {
    pub fn is_image(&self) -> bool {
        self.kind == "image"
    }

    pub fn to_info(&self, id: &str, name: &str) -> AttachmentInfo {
        AttachmentInfo {
            id: id.to_string(),
            name: name.to_string(),
            mime: self.mime.clone(),
            bytes: self.bytes,
            width: self.width,
            height: self.height,
            send_mime: self.send_mime.clone(),
            send_bytes: self.send_bytes,
            send_width: self.send_width,
            send_height: self.send_height,
            first_frame_only: self.first_frame_only,
            kind: self.kind.clone(),
            page_count: self.page_count,
            text_bytes: self.text_bytes,
            text_note: self.text_note.clone(),
            macros: self.macros,
        }
    }
}

/// Which stored file to serve.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Original,
    /// The tile's preview: the image thumbnail, a text file's first lines,
    /// or an SVG itself.
    Thumb,
    Send,
    /// The extracted text version of a document.
    Text,
}

impl Kind {
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "original" => Some(Kind::Original),
            "thumb" => Some(Kind::Thumb),
            "send" => Some(Kind::Send),
            "text" => Some(Kind::Text),
            _ => None,
        }
    }
}

#[derive(Debug, Clone)]
pub struct Store {
    root: PathBuf,
}

impl Store {
    pub fn new(root: PathBuf) -> Self {
        Self { root }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Create the directory tree, owner-only.
    pub fn ensure_dirs(&self) -> std::io::Result<()> {
        std::fs::create_dir_all(&self.root)?;
        let _ = agentmux_common::data_paths::ensure_owner_only_dir(&self.root);
        for sub in ["blobs", "derived", "incoming", "sessions"] {
            std::fs::create_dir_all(self.root.join(sub))?;
        }
        Ok(())
    }

    fn session_path(&self, key: &str) -> PathBuf {
        let hashed = hex::encode(Sha256::digest(key.as_bytes()));
        self.root.join("sessions").join(format!("{hashed}.json"))
    }

    /// Base64 bytes already inlined into the Claude session `key`. Kept on
    /// disk so a restart doesn't reset it: Claude Code stores every inline
    /// image in its own session transcript, and this is what bounds that.
    pub fn session_inline_bytes(&self, key: &str) -> u64 {
        std::fs::read_to_string(self.session_path(key))
            .ok()
            .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
            .and_then(|v| v.get("bytes").and_then(|b| b.as_u64()))
            .unwrap_or(0)
    }

    /// Fold the counter kept under `from` into `to` and remove `from`. A new
    /// Claude session has no id on its first turn, so that turn is counted
    /// under a per-block key; once the id is known it belongs to the session.
    pub fn adopt_session_inline_bytes(&self, from: &str, to: &str) {
        let carried = self.session_inline_bytes(from);
        if carried == 0 {
            return;
        }
        self.add_session_inline_bytes(to, carried);
        let _ = std::fs::remove_file(self.session_path(from));
    }

    /// Take back bytes counted for a message that wasn't delivered.
    pub fn refund_session_inline_bytes(&self, key: &str, bytes: u64) {
        let now = self.session_inline_bytes(key);
        if bytes == 0 || now == 0 {
            return;
        }
        let _ = write_atomic(
            &self.session_path(key),
            serde_json::json!({ "bytes": now.saturating_sub(bytes) }).to_string().as_bytes(),
        );
    }

    pub fn add_session_inline_bytes(&self, key: &str, bytes: u64) {
        if bytes == 0 {
            return;
        }
        let total = self.session_inline_bytes(key).saturating_add(bytes);
        let path = self.session_path(key);
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let _ = write_atomic(
            &path,
            serde_json::json!({ "bytes": total }).to_string().as_bytes(),
        );
    }

    fn shard(id: &str) -> &str {
        &id[..2]
    }

    pub fn blob_path(&self, id: &str, ext: &str) -> PathBuf {
        self.root
            .join("blobs")
            .join(Self::shard(id))
            .join(format!("{id}.{ext}"))
    }

    fn derived_path(&self, id: &str, fp: &str, suffix: &str) -> PathBuf {
        self.root
            .join("derived")
            .join(Self::shard(id))
            .join(format!("{id}.{fp}.{suffix}"))
    }

    fn meta_path(&self, id: &str, fp: &str) -> PathBuf {
        self.derived_path(id, fp, "json")
    }

    /// The stored original for `id` and what kind of file it is.
    pub fn find_blob(&self, id: &str) -> Option<(PathBuf, FileKind)> {
        if !is_valid_id(id) {
            return None;
        }
        let path = self.existing_blob(id)?;
        // The blob's own name carries the extension it was stored with.
        let name = path.file_name()?.to_string_lossy().into_owned();
        let kind = kind::classify(&path, &name).ok()?;
        Some((path, kind))
    }

    /// Copy the original of `id` into `dir` as `name`, with the same copy a
    /// drop makes (`agentmux_common::copy_into_dir`): the name kept valid,
    /// dotfiles included, and de-conflicted exclusively. For container panes,
    /// whose agents can't see the store
    /// (SPEC_AGENT_PANE_FILE_ATTACHMENTS_2026_09_26.md §7).
    pub fn copy_original_to(&self, id: &str, dir: &Path, name: &str) -> std::io::Result<PathBuf> {
        if !is_valid_id(id) {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "invalid attachment id",
            ));
        }
        let blob = self.existing_blob(id).ok_or_else(|| {
            std::io::Error::new(std::io::ErrorKind::NotFound, "attachment not found")
        })?;
        if !dir.is_dir() {
            return Err(std::io::Error::new(
                std::io::ErrorKind::NotFound,
                "working folder not found",
            ));
        }
        use agentmux_common::copy_into_dir::{copy_into_dir, CopyControl};
        copy_into_dir(&blob, dir, name, &CopyControl::default())
    }

    /// The stored original and its MIME type, whatever kind it is.
    pub fn original(&self, id: &str) -> Option<(PathBuf, String)> {
        let (path, kind) = self.find_blob(id)?;
        let mime = match kind {
            FileKind::Image(f) => process::mime_of(f).to_string(),
            _ => mime_for(kind, &blob_ext(&path)),
        };
        Some((path, mime))
    }

    /// An existing original for `id`, whatever extension it was stored with.
    fn existing_blob(&self, id: &str) -> Option<PathBuf> {
        let dir = self.root.join("blobs").join(Self::shard(id));
        let prefix = format!("{id}.");
        std::fs::read_dir(dir)
            .ok()?
            .filter_map(Result::ok)
            .map(|e| e.path())
            .find(|p| {
                p.file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| n.starts_with(&prefix))
            })
    }

    fn named_path(&self, id: &str, name: &str) -> PathBuf {
        self.root.join("named").join(id).join(safe_file_name(name))
    }

    /// A copy of the original named as the user's file, for delivery
    /// (agents recognise files by extension, and the real name reads
    /// better than a hash). A real copy, never a hard link: an agent that
    /// edits the file it was given must not change the content-addressed
    /// original. Re-copied on every delivery, so an earlier edit never
    /// reaches the next message.
    pub fn named_link(&self, id: &str, name: &str) -> Option<PathBuf> {
        if !is_valid_id(id) {
            return None;
        }
        let target = self.existing_blob(id)?;
        let link = self.named_path(id, name);
        std::fs::create_dir_all(link.parent()?).ok()?;
        // A short name of its own: the link's name can leave no room for a suffix.
        let tmp = link.with_file_name(format!(".part-{}", uuid::Uuid::new_v4()));
        if let Err(e) = std::fs::copy(&target, &tmp) {
            tracing::warn!(id, error = %e, "attachment: can't make its named copy");
            let _ = std::fs::remove_file(&tmp);
            return link.is_file().then_some(link);
        }
        // Some systems give a copy the date of what it was copied from; it was made now.
        let _ = set_mtime(&tmp, filetime_now());
        if std::fs::rename(&tmp, &link).is_err() {
            let _ = std::fs::remove_file(&tmp);
            // The old copy may be open in an agent's editor (Windows keeps it
            // locked); it still holds the right name, so keep serving it.
            return link.is_file().then_some(link);
        }
        Some(link)
    }

    pub fn new_incoming_path(&self) -> PathBuf {
        self.root
            .join("incoming")
            .join(format!("{}.part", uuid::Uuid::new_v4()))
    }

    /// Stored metadata for fingerprint `fp`, or `None` when the id is
    /// invalid, not in the store, or not yet derived for `fp`.
    pub fn meta(&self, id: &str, fp: &str) -> Option<StoredMeta> {
        if !is_valid_id(id) {
            return None;
        }
        let text = std::fs::read_to_string(self.meta_path(id, fp)).ok()?;
        let meta: StoredMeta = serde_json::from_str(&text).ok()?;
        // Every file it names must still exist; the sweep can race a lookup.
        let complete = self.blob_path(id, &meta.ext).is_file()
            && self.meta_files(id, fp, &meta).iter().all(|p| p.is_file());
        complete.then_some(meta)
    }

    /// The derived files `meta` says exist (not the original).
    fn meta_files(&self, id: &str, fp: &str, meta: &StoredMeta) -> Vec<PathBuf> {
        let mut out = Vec::new();
        if meta.is_image() {
            out.push(self.derived_path(id, fp, &format!("send.{}", meta.send_ext)));
        }
        if !meta.thumb_ext.is_empty() {
            out.push(self.derived_path(id, fp, &format!("thumb.{}", meta.thumb_ext)));
        }
        if let Some(ext) = &meta.text_ext {
            out.push(self.derived_path(id, fp, &format!("text.{ext}")));
        }
        out
    }

    /// Path and MIME type of one stored file. Non-images have no separate
    /// send-copy (the original is sent) and, except text, no thumbnail file
    /// (an SVG is its own thumbnail).
    pub fn file(&self, id: &str, fp: &str, kind: Kind) -> Option<(PathBuf, String)> {
        let meta = self.meta(id, fp)?;
        let original = (self.blob_path(id, &meta.ext), meta.mime.clone());
        Some(match kind {
            Kind::Original => original,
            Kind::Send if !meta.is_image() => original,
            Kind::Send => (
                self.derived_path(id, fp, &format!("send.{}", meta.send_ext)),
                meta.send_mime,
            ),
            Kind::Thumb if meta.kind == "svg" => original,
            Kind::Thumb if meta.thumb_ext.is_empty() => return None,
            Kind::Thumb => (
                self.derived_path(id, fp, &format!("thumb.{}", meta.thumb_ext)),
                meta.thumb_mime,
            ),
            Kind::Text => (
                self.derived_path(id, fp, &format!("text.{}", meta.text_ext.as_deref()?)),
                "text/plain; charset=utf-8".to_string(),
            ),
        })
    }

    /// Mark an attachment as used now, so the retention sweep keeps it.
    pub fn touch(&self, id: &str, fp: &str) {
        let Some(meta) = self.meta(id, fp) else {
            return;
        };
        let now = filetime_now();
        let mut files = vec![
            self.blob_path(id, &meta.ext),
            self.meta_path(id, fp),
            self.sent_marker(id),
        ];
        files.extend(self.meta_files(id, fp, &meta));
        for p in files {
            let _ = set_mtime(&p, now);
        }
    }

    fn sent_marker(&self, id: &str) -> PathBuf {
        self.root
            .join("derived")
            .join(Self::shard(id))
            .join(format!("{id}.sent"))
    }

    /// Record that an attachment went to an agent, which moves it from the
    /// 7-day unsent window to the full retention window.
    pub fn mark_sent(&self, id: &str) {
        if !is_valid_id(id) {
            return;
        }
        let marker = self.sent_marker(id);
        if let Some(dir) = marker.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let _ = std::fs::write(&marker, b"");
        // Sending it again is a use of it, and writing nothing over nothing may not date the file.
        let _ = set_mtime(&marker, filetime_now());
    }

    fn is_sent(&self, id: &str) -> bool {
        self.sent_marker(id).is_file()
    }

    /// Remove the original of an attachment that has no metadata under any
    /// fingerprint, i.e. one whose processing failed after [`Self::place`]
    /// stored it. Without this, a file that sniffs as an image but won't
    /// decode would sit in `blobs/` until the retention sweep. A sent one stays,
    /// and so does one stored unopened, which may still be waiting to be delivered.
    pub fn discard_if_unprocessed(&self, id: &str) {
        if !is_valid_id(id) {
            return;
        }
        let prefix = format!("{id}.");
        let names = |sub: &str| -> Vec<PathBuf> {
            std::fs::read_dir(self.root.join(sub).join(Self::shard(id)))
                .map(|rd| {
                    rd.filter_map(Result::ok)
                        .map(|e| e.path())
                        .filter(|p| {
                            p.file_name()
                                .and_then(|n| n.to_str())
                                .is_some_and(|n| n.starts_with(&prefix))
                        })
                        .collect()
                })
                .unwrap_or_default()
        };
        if self.has_metadata(id) || self.is_sent(id) || self.is_unread(id) {
            return;
        }
        for blob in names("blobs") {
            let _ = std::fs::remove_file(blob);
        }
    }

    /// Whether `id` has metadata under any fingerprint.
    fn has_metadata(&self, id: &str) -> bool {
        let prefix = format!("{id}.");
        std::fs::read_dir(self.root.join("derived").join(Self::shard(id))).is_ok_and(|rd| {
            rd.filter_map(Result::ok).any(|e| {
                let name = e.file_name();
                let name = name.to_string_lossy();
                name.starts_with(&prefix) && name.ends_with(".json")
            })
        })
    }

    /// Copy `src` into `incoming/`, hashing as it goes. `on_progress` is
    /// called with the bytes copied so far; returning `false` cancels.
    /// Returns the incoming path and the hex SHA-256.
    pub fn copy_in(
        &self,
        src: &Path,
        mut on_progress: impl FnMut(u64) -> bool,
    ) -> std::io::Result<(PathBuf, String, u64)> {
        let mut input = std::fs::File::open(src)?;
        let tmp = self.new_incoming_path();
        let result = (|| {
            let mut out = std::io::BufWriter::new(std::fs::File::create(&tmp)?);
            let mut hasher = Sha256::new();
            let mut buf = vec![0u8; 1024 * 1024];
            let mut done = 0u64;
            loop {
                let n = input.read(&mut buf)?;
                if n == 0 {
                    break;
                }
                hasher.update(&buf[..n]);
                out.write_all(&buf[..n])?;
                done += n as u64;
                if !on_progress(done) {
                    return Err(std::io::Error::new(
                        std::io::ErrorKind::Interrupted,
                        "cancelled",
                    ));
                }
            }
            out.flush()?;
            Ok((hex::encode(hasher.finalize()), done))
        })();
        match result {
            Ok((id, n)) => Ok((tmp, id, n)),
            Err(e) => {
                let _ = std::fs::remove_file(&tmp);
                Err(e)
            }
        }
    }

    /// Move a hashed file from `incoming/` into `blobs/`, or drop it when the
    /// same bytes are already stored (under whatever extension they were
    /// stored with). `name` is the user's file name, used only to classify.
    /// Returns the blob path and what kind of file it is.
    pub fn place(
        &self,
        incoming: &Path,
        id: &str,
        name: &str,
    ) -> Result<(PathBuf, FileKind), process::ProcessError> {
        let cleanup = || {
            let _ = std::fs::remove_file(incoming);
        };
        if let Some(existing) = self.existing_blob(id) {
            cleanup();
            let _ = set_mtime(&existing, filetime_now());
            let stored_name = existing
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            let kind = kind::classify(&existing, &stored_name).map_err(io_error)?;
            return Ok((existing, kind));
        }
        let kind = kind::classify(incoming, name).map_err(|e| {
            cleanup();
            io_error(e)
        })?;
        let blob = self.blob_path(id, &stored_extension(kind, name));
        let placed = (|| {
            std::fs::create_dir_all(blob.parent().unwrap())?;
            std::fs::rename(incoming, &blob)
        })();
        placed.map_err(|e| {
            cleanup();
            io_error(e)
        })?;
        Ok((blob, kind))
    }

    /// [`Self::place`] without reading the file: no classification (which opens
    /// a ZIP's directory) and no derivation. The blob keeps the user's
    /// extension only when it is one a kind would keep, else `bin`; what it is
    /// is found when something opens it (`find_blob`).
    pub fn place_undecoded(&self, incoming: &Path, id: &str, name: &str) -> Result<(), process::ProcessError> {
        let cleanup = || {
            let _ = std::fs::remove_file(incoming);
        };
        if let Some(existing) = self.existing_blob(id) {
            cleanup();
            let _ = set_mtime(&existing, filetime_now());
            // Stored by a job that may still fail and discard it: claim it as unopened.
            if !self.has_metadata(id) {
                self.mark_unread(id);
            }
            // The marker lives as long as the file does.
            let _ = set_mtime(&self.unread_path(id), filetime_now());
            return Ok(());
        }
        let blob = self.blob_path(id, &undecoded_extension(name));
        let placed = (|| {
            std::fs::create_dir_all(blob.parent().unwrap())?;
            std::fs::rename(incoming, &blob)
        })();
        placed.map_err(|e| {
            cleanup();
            io_error(e)
        })?;
        self.mark_unread(id);
        Ok(())
    }

    fn unread_path(&self, id: &str) -> PathBuf {
        self.root.join("unread").join(id)
    }

    /// Record that nothing has been derived from the original of `id` and
    /// that passive requests (a pane drawing its tile) must not derive it.
    fn mark_unread(&self, id: &str) {
        let path = self.unread_path(id);
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let _ = std::fs::write(path, b"");
    }

    /// Whether `id` was stored without anything read from it and not opened since.
    pub fn is_unread(&self, id: &str) -> bool {
        is_valid_id(id) && self.unread_path(id).is_file()
    }

    fn clear_unread(&self, id: &str) {
        let _ = std::fs::remove_file(self.unread_path(id));
    }

    /// The size of the stored original of `id`, if there is one. Reads nothing from it.
    pub fn blob_len(&self, id: &str) -> Option<u64> {
        if !is_valid_id(id) {
            return None;
        }
        std::fs::metadata(self.existing_blob(id)?).ok().map(|m| m.len())
    }

    /// Whether the original of `id` is stored. Reads nothing from it.
    pub fn has_blob(&self, id: &str) -> bool {
        is_valid_id(id) && self.existing_blob(id).is_some()
    }

    /// Derive whatever `kind` needs and write the metadata. Images go through
    /// the image pipeline (decode, thumbnail, send-copy); other files get a
    /// text preview, a text version or PDF facts.
    pub fn derive_and_save(
        &self,
        id: &str,
        blob: &Path,
        kind: FileKind,
        name: &str,
        send_max_edge: u32,
    ) -> Result<StoredMeta, process::ProcessError> {
        let meta = match kind {
            FileKind::Image(format) => self.derive_image(id, blob, format, send_max_edge),
            _ => self.derive_file(id, blob, kind, name, send_max_edge),
        }?;
        self.clear_unread(id);
        Ok(meta)
    }

    /// Decode a stored image and write its thumbnail, send-copy and
    /// metadata under fingerprint `fingerprint(send_max_edge)`.
    fn derive_image(
        &self,
        id: &str,
        blob: &Path,
        format: image::ImageFormat,
        send_max_edge: u32,
    ) -> Result<StoredMeta, process::ProcessError> {
        let fp = fingerprint(send_max_edge);
        let derived: Derived = process::derive(blob, format, send_max_edge)?;
        let bytes = std::fs::metadata(blob).map(|m| m.len()).map_err(io_error)?;
        let meta = StoredMeta {
            v: DERIVE_VERSION,
            mime: process::mime_of(format).to_string(),
            ext: blob_ext(blob),
            bytes,
            width: derived.width,
            height: derived.height,
            send_mime: process::mime_of(derived.send.format).to_string(),
            send_ext: process::ext_of(derived.send.format).to_string(),
            send_bytes: derived.send.bytes.len() as u64,
            send_width: derived.send.width,
            send_height: derived.send.height,
            thumb_mime: process::mime_of(derived.thumb.format).to_string(),
            thumb_ext: process::ext_of(derived.thumb.format).to_string(),
            first_frame_only: derived.first_frame_only,
            kind: default_kind(),
            page_count: None,
            text_ext: None,
            text_bytes: 0,
            text_note: None,
            macros: false,
        };
        let write_all = || -> std::io::Result<()> {
            let meta_path = self.meta_path(id, &fp);
            std::fs::create_dir_all(meta_path.parent().unwrap())?;
            write_atomic(
                &self.derived_path(id, &fp, &format!("send.{}", meta.send_ext)),
                &derived.send.bytes,
            )?;
            write_atomic(
                &self.derived_path(id, &fp, &format!("thumb.{}", meta.thumb_ext)),
                &derived.thumb.bytes,
            )?;
            // Metadata last: its presence is what makes the attachment visible.
            write_atomic(&meta_path, serde_json::to_string(&meta).unwrap().as_bytes())
        };
        write_all().map_err(io_error)?;
        Ok(meta)
    }

    /// Metadata and derived files for a non-image attachment: a preview for
    /// text, a text version for Office documents and PDFs, a page count and
    /// macro flag where they apply. Failures to extract never fail the
    /// attachment; it is still sent by path, with a note.
    fn derive_file(
        &self,
        id: &str,
        blob: &Path,
        kind: FileKind,
        name: &str,
        send_max_edge: u32,
    ) -> Result<StoredMeta, process::ProcessError> {
        let fp = fingerprint(send_max_edge);
        let bytes = std::fs::metadata(blob).map(|m| m.len()).map_err(io_error)?;
        let ext = blob_ext(blob);
        let mime = mime_for(kind, &ext);
        let mut meta = StoredMeta {
            v: DERIVE_VERSION,
            mime: mime.clone(),
            ext: ext.clone(),
            bytes,
            width: 0,
            height: 0,
            send_mime: mime,
            send_ext: ext,
            send_bytes: bytes,
            send_width: 0,
            send_height: 0,
            thumb_mime: String::new(),
            thumb_ext: String::new(),
            first_frame_only: false,
            kind: kind.as_str().to_string(),
            page_count: None,
            text_ext: None,
            text_bytes: 0,
            text_note: None,
            macros: false,
        };
        let mut thumb: Option<String> = None;
        let mut text: Option<String> = None;
        match kind {
            FileKind::Text => thumb = extract::text_preview(blob).ok(),
            FileKind::Pdf => {
                let facts = extract::pdf_facts_isolated(blob, name);
                meta.page_count = facts.pages;
                if facts.text.is_none() {
                    meta.text_note = Some(
                        "no text could be read from this PDF (it may be scanned or protected)"
                            .into(),
                    );
                }
                text = facts.text;
            }
            FileKind::Word | FileKind::Excel | FileKind::PowerPoint => {
                meta.macros = extract::has_macros(blob);
                match extract::document_text_isolated(blob, kind, name) {
                    Ok(Some(t)) => text = Some(t),
                    Ok(None) => {
                        meta.text_note = Some(match meta.ext.as_str() {
                            "doc" => "no text version; save it as .docx".to_string(),
                            "ppt" => "no text version; save it as .pptx".to_string(),
                            _ => "no text version for this format".to_string(),
                        })
                    }
                    Err(e) => meta.text_note = Some(format!("no text version: {e}")),
                }
            }
            _ => {}
        }
        let write_all = |meta: &mut StoredMeta| -> std::io::Result<()> {
            let meta_path = self.meta_path(id, &fp);
            std::fs::create_dir_all(meta_path.parent().unwrap())?;
            if let Some(t) = &thumb {
                meta.thumb_ext = "txt".into();
                meta.thumb_mime = "text/plain; charset=utf-8".into();
                write_atomic(&self.derived_path(id, &fp, "thumb.txt"), t.as_bytes())?;
            }
            if let Some(t) = &text {
                meta.text_ext = Some("txt".into());
                meta.text_bytes = t.len() as u64;
                write_atomic(&self.derived_path(id, &fp, "text.txt"), t.as_bytes())?;
            }
            write_atomic(
                &meta_path,
                serde_json::to_string(&*meta).unwrap().as_bytes(),
            )
        };
        write_all(&mut meta).map_err(io_error)?;
        Ok(meta)
    }

    /// [`Self::place`] then derive, reusing derived files when they exist.
    /// Test convenience: the service calls the two steps separately so it
    /// can reserve decode memory in between.
    #[cfg(test)]
    pub fn commit(
        &self,
        incoming: &Path,
        id: &str,
        send_max_edge: u32,
    ) -> Result<StoredMeta, process::ProcessError> {
        self.commit_named(incoming, id, "file.png", send_max_edge)
    }

    /// [`Self::commit`] with the user's file name (tests).
    #[cfg(test)]
    pub fn commit_named(
        &self,
        incoming: &Path,
        id: &str,
        name: &str,
        send_max_edge: u32,
    ) -> Result<StoredMeta, process::ProcessError> {
        let (blob, kind) = self.place(incoming, id, name)?;
        let fp = fingerprint(send_max_edge);
        if let Some(meta) = self.meta(id, &fp) {
            self.touch(id, &fp);
            return Ok(meta);
        }
        self.derive_and_save(id, &blob, kind, name, send_max_edge)
    }

    /// Metadata for `id` under the current send edge, re-deriving from the
    /// stored original when the fingerprint changed since it was processed.
    /// Test helper: production code goes through `Service::ensure_derived`,
    /// which applies the CPU and memory limits.
    #[cfg(test)]
    pub fn ensure_derived(&self, id: &str, send_max_edge: u32) -> Option<StoredMeta> {
        let fp = fingerprint(send_max_edge);
        if let Some(meta) = self.meta(id, &fp) {
            return Some(meta);
        }
        let (blob, kind) = self.find_blob(id)?;
        let name = blob.file_name()?.to_string_lossy().into_owned();
        self.derive_and_save(id, &blob, kind, &name, send_max_edge)
            .ok()
    }

    /// Delete the extracted-text cache of each attachment in `ids`, under every fingerprint (`<id>.<fp>.text.<ext>`).
    /// The original and the other derived files stay: the next send finds the metadata incomplete and extracts the
    /// text again ([`Self::meta`]). An id that is not an id names nothing. Returns how many files were removed.
    pub fn remove_text_caches(&self, ids: &[String]) -> usize {
        let mut removed = 0;
        for id in ids.iter().filter(|id| is_valid_id(id)) {
            let Ok(entries) = std::fs::read_dir(self.root.join("derived").join(Self::shard(id))) else { continue };
            for e in entries.flatten() {
                let name = e.file_name();
                let is_cache = name.to_str().and_then(|n| n.strip_prefix(id.as_str())).and_then(|rest| rest.strip_prefix('.')).is_some_and(|rest| rest.split_once(".text.").is_some_and(|(fp, ext)| !fp.is_empty() && !fp.contains('.') && !ext.is_empty() && !ext.contains('.')));
                if is_cache && e.file_type().is_ok_and(|t| t.is_file()) && std::fs::remove_file(e.path()).is_ok() {
                    removed += 1;
                }
            }
        }
        removed
    }

    /// Delete attachment files that were never sent and are older than
    /// [`UNSENT_MAX_AGE`], session counters unused for `retention`, and
    /// `incoming/` leftovers older than an hour. Returns how many files were
    /// removed. A sent attachment is never removed: see [`Self::sweep_counted`].
    pub fn sweep(&self, retention: Duration) -> usize {
        self.sweep_counted(retention).0
    }

    /// [`Self::sweep`], with the number of files of sent attachments it left alone.
    ///
    /// Every send to an agent, a Chat message or a held message marks its attachment sent, and conversation
    /// history names a sent file by its hash for as long as the history exists, so a sent attachment's blob,
    /// derived files, named links and marker are kept whatever their age. That is the sweep turned off for sent
    /// files: one that nothing names any more goes when a person asks for it (`attachments::cleanup`);
    /// only a file never sent (a draft, 7 days) and the housekeeping files are removed by age.
    pub fn sweep_counted(&self, retention: Duration) -> (usize, usize) {
        let now = SystemTime::now();
        // Never before a message holding a file could expire (`jekt_windows::HELD_TTL_MS`): a file sent with
        // a message held for an agent that can't work is delivered with it, up to a day later.
        let retention = retention.max(HELD_FILES_FLOOR);
        let unsent = UNSENT_MAX_AGE.min(retention);
        let mut sent_cache: std::collections::HashMap<String, bool> =
            std::collections::HashMap::new();
        let (mut removed, mut kept_sent) = (0, 0);
        for sub in ["blobs", "derived", "incoming", "sessions", "named", "unread"] {
            let dir = self.root.join(sub);
            let Ok(entries) = walk_files(&dir) else {
                continue;
            };
            for path in entries {
                let id = owner_of(sub, &path);
                // A named link is made when the file is sent, so one that exists is a sent file's.
                let sent = id.as_ref().is_some_and(|id| sub == "named" || *sent_cache.entry(id.clone()).or_insert_with(|| self.is_sent(id)));
                if sent {
                    // History names this file by its hash: never by age.
                    kept_sent += 1;
                    continue;
                }
                let max_age = if sub == "incoming" {
                    INCOMING_MAX_AGE
                } else if sub == "sessions" || id.is_none() {
                    // Session counters are named by a hash, and a file with no id has nothing to wait for.
                    retention
                } else {
                    unsent
                };
                let old = std::fs::metadata(&path)
                    .and_then(|m| m.modified())
                    .ok()
                    .and_then(|t| now.duration_since(t).ok())
                    .map(|age| age > max_age)
                    .unwrap_or(false);
                if old && std::fs::remove_file(&path).is_ok() {
                    removed += 1;
                    if sub == "named" {
                        // Drop the per-id folder once its last link is gone.
                        if let Some(dir) = path.parent() {
                            let _ = std::fs::remove_dir(dir);
                        }
                    }
                }
            }
        }
        (removed, kept_sent)
    }
}

/// The extension a new original is stored under. It follows the content
/// where the content decides it (image formats, PDF, SVG, RTF), and
/// otherwise the user's extension if it fits the kind (docx vs odt vs doc,
/// mp3 vs wav, …). Text and unknown files are `bin`: the same bytes can
/// arrive as notes.txt and script.py, and agents get a correctly named
/// link per delivery instead (`named_link`).
fn stored_extension(kind: FileKind, name: &str) -> String {
    let user = kind::extension_of(name);
    let pick = |allowed: &[&str], default: &str| -> String {
        user.as_deref()
            .filter(|e| allowed.contains(e))
            .unwrap_or(default)
            .to_string()
    };
    match kind {
        FileKind::Image(f) => process::ext_of(f).to_string(),
        FileKind::Svg => "svg".into(),
        FileKind::Pdf => "pdf".into(),
        FileKind::Word => pick(&["docx", "docm", "dotx", "odt", "doc", "rtf"], "docx"),
        FileKind::Excel => pick(&["xlsx", "xlsm", "xlsb", "xls", "ods"], "xlsx"),
        FileKind::PowerPoint => pick(&["pptx", "pptm", "ppsx", "odp", "ppt"], "pptx"),
        FileKind::Archive => pick(
            &["zip", "gz", "tgz", "tar", "7z", "rar", "bz2", "xz", "zst"],
            "bin",
        ),
        FileKind::Audio => pick(
            &[
                "mp3", "wav", "flac", "m4a", "aac", "ogg", "oga", "opus", "wma", "aiff", "aif",
            ],
            "bin",
        ),
        FileKind::Video => pick(
            &[
                "mp4", "m4v", "mov", "webm", "mkv", "avi", "wmv", "flv", "mpg", "mpeg",
            ],
            "bin",
        ),
        FileKind::ImageFile => pick(&["heic", "heif", "avif"], "bin"),
        FileKind::Text | FileKind::Other => "bin".into(),
    }
}

/// The extension an original is stored under when nothing was read from it:
/// the user's own when [`stored_extension`] would keep it for some kind
/// (documents, PDF, SVG, archives, audio, video), else `bin`.
fn undecoded_extension(name: &str) -> String {
    let Some(user) = kind::extension_of(name) else {
        return "bin".into();
    };
    let kept = [
        FileKind::Svg,
        FileKind::Pdf,
        FileKind::Word,
        FileKind::Excel,
        FileKind::PowerPoint,
        FileKind::Archive,
        FileKind::Audio,
        FileKind::Video,
        FileKind::ImageFile,
    ]
    .into_iter()
    .any(|k| stored_extension(k, name) == user);
    if kept { user } else { "bin".into() }
}

/// The extension part of a stored blob's file name.
fn blob_ext(blob: &Path) -> String {
    blob.extension()
        .map(|e| e.to_string_lossy().into_owned())
        .unwrap_or_else(|| "bin".into())
}

/// MIME type of a non-image original.
fn mime_for(kind: FileKind, ext: &str) -> String {
    match (kind, ext) {
        (FileKind::Svg, _) => "image/svg+xml",
        (FileKind::Pdf, _) => "application/pdf",
        (FileKind::Text, _) => "text/plain; charset=utf-8",
        (_, "docx") => "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
        (_, "xlsx") => "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        (_, "pptx") => "application/vnd.openxmlformats-officedocument.presentationml.presentation",
        (_, "odt") => "application/vnd.oasis.opendocument.text",
        (_, "ods") => "application/vnd.oasis.opendocument.spreadsheet",
        (_, "odp") => "application/vnd.oasis.opendocument.presentation",
        (_, "doc") => "application/msword",
        (_, "xls") => "application/vnd.ms-excel",
        (_, "ppt") => "application/vnd.ms-powerpoint",
        (_, "rtf") => "application/rtf",
        (_, "zip") => "application/zip",
        (FileKind::Audio, e) => return format!("audio/{e}"),
        (FileKind::Video, e) => return format!("video/{e}"),
        _ => "application/octet-stream",
    }
    .to_string()
}

/// The attachments whose extracted text `text` names: a message tells the agent where the text version is
/// (`.../derived/<xx>/<id>.<fp>.text.<ext>`), so the session that was told holds that path. Ids only, each once, in
/// order of appearance; what it names is removed from this store only ([`Store::remove_text_caches`]).
pub fn text_cache_ids(text: &str) -> Vec<String> {
    static ID: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    let re = ID.get_or_init(|| regex::Regex::new(r"derived[/\\]+[0-9a-f]{2}[/\\]+([0-9a-f]{64})\.[A-Za-z0-9-]+\.text\.[A-Za-z0-9]+").expect("a fixed pattern"));
    let mut out: Vec<String> = Vec::new();
    for c in re.captures_iter(text) {
        let id = c[1].to_string();
        if !out.contains(&id) {
            out.push(id);
        }
    }
    out
}

/// A name's most characters, and most bytes: Linux and macOS allow 255 bytes, which a name in a non-Latin
/// script reaches long before 255 characters.
const NAME_CHARS: usize = 120;
const NAME_BYTES: usize = 200;

/// `name` within [`NAME_CHARS`] and [`NAME_BYTES`], cut before its extension.
fn cap_name(name: &str) -> String {
    let dot = name.rfind('.').filter(|&at| at > 0 && name.len() - at <= 17);
    let (stem, extension) = name.split_at(dot.unwrap_or(name.len()));
    let mut short = String::new();
    for c in stem.chars().take(NAME_CHARS.saturating_sub(extension.chars().count())) {
        if short.len() + c.len_utf8() + extension.len() > NAME_BYTES {
            break;
        }
        short.push(c);
    }
    short.push_str(extension);
    // A cut can leave what Windows won't take at the end.
    short.trim_end_matches(['.', ' ']).to_string()
}

/// A user's file name made safe as a single path component: separators,
/// control characters and Windows-reserved characters replaced, leading
/// dots and trailing dots/spaces trimmed, length bounded.
pub fn safe_file_name(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|c| {
            if c.is_control() || matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') {
                '_'
            } else {
                c
            }
        })
        .collect();
    let trimmed = cleaned
        .trim_start_matches('.')
        .trim_end_matches(['.', ' '])
        .trim();
    let short = cap_name(trimmed);
    if short.is_empty() {
        "file".to_string()
    } else {
        short
    }
}

fn io_error(e: std::io::Error) -> process::ProcessError {
    process::ProcessError {
        code: "io",
        message: e.to_string(),
    }
}

/// The attachment a file under `sub` belongs to: named by its file (blobs, derived, unread), or by its folder (a named
/// link is `named/<id>/<name>`).
pub(super) fn owner_of(sub: &str, path: &Path) -> Option<String> {
    let id = match sub {
        "incoming" | "sessions" => return None,
        "named" => path.parent()?.file_name()?.to_str()?,
        _ => path.file_name()?.to_str()?.get(..64)?,
    };
    is_valid_id(id).then(|| id.to_string())
}

pub(super) fn walk_files(dir: &Path) -> std::io::Result<Vec<PathBuf>> {
    let mut out = Vec::new();
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        let ft = entry.file_type()?;
        if ft.is_dir() {
            if let Ok(mut inner) = walk_files(&entry.path()) {
                out.append(&mut inner);
            }
        } else if ft.is_file() {
            out.push(entry.path());
        }
    }
    Ok(out)
}

fn write_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let tmp = path.with_extension(format!("tmp-{}", uuid::Uuid::new_v4()));
    std::fs::write(&tmp, bytes)?;
    std::fs::rename(&tmp, path).inspect_err(|_| {
        let _ = std::fs::remove_file(&tmp);
    })
}

fn filetime_now() -> SystemTime {
    SystemTime::now()
}

fn set_mtime(path: &Path, t: SystemTime) -> std::io::Result<()> {
    let f = std::fs::OpenOptions::new().write(true).open(path)?;
    f.set_modified(t)
}

#[cfg(test)]
#[path = "store_tests.rs"]
mod tests;
