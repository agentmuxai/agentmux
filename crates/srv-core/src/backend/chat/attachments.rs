// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
//! What a chat message may carry as attachments (docs/specs/SPEC_CHAT_COLLABORATIVE_PANE_2026_12_07.md 3.3, 4.4).
//!
//! A post names files by the hash of a file already in the attachment store (the window uploaded it there, the same way
//! the agent pane does, or an agent sent it with a jekt). The client's words about the file (its size, its type, whether it
//! is an image) are not believed: this module takes them from what the store says, and holds the file to the jekt file
//! limits for a message that stays on this computer (`agentmux_common::jekt_files`: the count, a clean name, and the size
//! per file and per message). Only a raster image is shown inline; an SVG, a PDF or anything else is a file the reader
//! chooses to save, so no content from another party runs or loads by itself.

use std::collections::HashSet;

use agentmux_common::jekt_files::{self, JektFile};

use super::rules::ChatError;
use super::types::{ChatAttachment, ChatAttachmentKind, ChatAttachmentRef};
use crate::backend::rpc_types::AttachmentInfo;

/// The tier whose limits apply: a conversation kept on this computer.
const TIER: &str = "host";

/// The attachments of a post, checked against what the store knows (`found`, in any order). Returns the refs with clean
/// names, in the post's order and without a hash twice, and each one as it will be stored. A file the store does not
/// have, an empty one, or a set beyond the limits refuses the post.
pub fn resolve(refs: &[ChatAttachmentRef], found: &[AttachmentInfo]) -> Result<(Vec<ChatAttachmentRef>, Vec<ChatAttachment>), ChatError> {
    let mut seen = HashSet::new();
    let mut clean = Vec::new();
    let mut stored = Vec::new();
    let mut manifest = Vec::new();
    for r in refs {
        if !seen.insert(r.hash.clone()) {
            continue;
        }
        let info = found
            .iter()
            .find(|i| i.id == r.hash)
            .ok_or_else(|| ChatError::Invalid("an attachment was not found: it was never uploaded, or it was removed".to_string()))?;
        let name = jekt_files::clean_name(&r.name);
        manifest.push(JektFile { sha256: info.id.clone(), name: name.clone(), size: info.bytes });
        clean.push(ChatAttachmentRef { hash: r.hash.clone(), name: name.clone() });
        stored.push(ChatAttachment {
            hash: r.hash.clone(),
            name,
            mime: info.mime.clone(),
            size: i64::try_from(info.bytes).unwrap_or(i64::MAX),
            kind: kind_of(info),
        });
    }
    if !manifest.is_empty() {
        jekt_files::validate_for_tier(&manifest, TIER).map_err(ChatError::Invalid)?;
    }
    Ok((clean, stored))
}

/// Inline only for a raster image the store decoded. An SVG can carry script and a document or archive is not a picture,
/// so those are files.
fn kind_of(info: &AttachmentInfo) -> ChatAttachmentKind {
    if info.kind == "image" {
        ChatAttachmentKind::Image
    } else {
        ChatAttachmentKind::File
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MIB: u64 = 1024 * 1024;

    fn hash(n: u8) -> String {
        format!("{:02x}", n).repeat(32)
    }

    fn info(n: u8, kind: &str, mime: &str, bytes: u64) -> AttachmentInfo {
        AttachmentInfo {
            id: hash(n),
            name: String::new(),
            mime: mime.to_string(),
            bytes,
            width: 0,
            height: 0,
            send_mime: mime.to_string(),
            send_bytes: bytes,
            send_width: 0,
            send_height: 0,
            first_frame_only: false,
            kind: kind.to_string(),
            page_count: None,
            text_bytes: 0,
            text_note: None,
            macros: false,
        }
    }

    fn r(n: u8, name: &str) -> ChatAttachmentRef {
        ChatAttachmentRef { hash: hash(n), name: name.to_string() }
    }

    #[test]
    fn the_store_decides_the_size_type_and_whether_it_is_an_image() {
        let (clean, stored) = resolve(&[r(1, "shot.png"), r(2, "spec.pdf")], &[info(2, "pdf", "application/pdf", 2 * MIB), info(1, "image", "image/png", 40_000)]).unwrap();
        assert_eq!(clean.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(), ["shot.png", "spec.pdf"], "the post's order");
        assert_eq!((stored[0].kind, stored[0].mime.as_str(), stored[0].size), (ChatAttachmentKind::Image, "image/png", 40_000));
        assert_eq!((stored[1].kind, stored[1].size), (ChatAttachmentKind::File, 2 * MIB as i64));
    }

    #[test]
    fn a_name_that_says_image_does_not_make_an_svg_or_a_script_one() {
        let (_, stored) = resolve(&[r(1, "cute.png"), r(2, "logo.svg")], &[info(1, "svg", "image/svg+xml", 900), info(2, "svg", "image/svg+xml", 900)]).unwrap();
        assert!(stored.iter().all(|a| a.kind == ChatAttachmentKind::File), "an SVG is a file the reader saves, never drawn inline");
        let (_, stored) = resolve(&[r(3, "notes.txt")], &[info(3, "image", "image/png", 10)]).unwrap();
        assert_eq!(stored[0].kind, ChatAttachmentKind::Image, "the content decides, not the name");
    }

    #[test]
    fn a_file_the_store_does_not_have_refuses_the_post() {
        let e = resolve(&[r(1, "a.png"), r(9, "ghost.bin")], &[info(1, "image", "image/png", 5)]).unwrap_err();
        assert!(matches!(e, ChatError::Invalid(m) if m.contains("not found")));
    }

    #[test]
    fn names_are_base_names_and_a_hash_named_twice_is_kept_once() {
        let (clean, stored) = resolve(&[r(1, "..\\..\\evil\\a.png"), r(1, "again.png")], &[info(1, "image", "image/png", 5)]).unwrap();
        assert_eq!(clean, vec![r(1, "a.png")]);
        assert_eq!(stored.len(), 1);
    }

    #[test]
    fn the_limits_for_a_message_on_this_computer_apply() {
        let big = [info(1, "other", "application/octet-stream", 100 * MIB + 1)];
        assert!(resolve(&[r(1, "big.bin")], &big).is_err(), "over 100 MB for one file");
        let many: Vec<AttachmentInfo> = (0..11).map(|n| info(n, "other", "x/y", 5)).collect();
        let refs: Vec<ChatAttachmentRef> = (0..11).map(|n| r(n, "f")).collect();
        assert!(resolve(&refs, &many).is_err(), "more than 10 files");
        let heavy: Vec<AttachmentInfo> = (0..3).map(|n| info(n, "other", "x/y", 90 * MIB)).collect();
        let refs: Vec<ChatAttachmentRef> = (0..3).map(|n| r(n, "f")).collect();
        assert!(resolve(&refs, &heavy).is_err(), "over 200 MB for one message");
        assert!(resolve(&refs[..2], &heavy).is_ok());
    }

    #[test]
    fn an_empty_file_is_refused_and_no_attachments_is_fine() {
        assert!(resolve(&[r(1, "empty.txt")], &[info(1, "text", "text/plain", 0)]).is_err());
        assert_eq!(resolve(&[], &[]).unwrap(), (vec![], vec![]));
    }
}
