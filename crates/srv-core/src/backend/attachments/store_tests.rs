//! Tests of the attachments store.

use super::*;
use image::{DynamicImage, ImageFormat, Rgb, RgbImage};

fn store() -> (tempfile::TempDir, Store) {
    let dir = tempfile::tempdir().unwrap();
    let s = Store::new(dir.path().join("attachments"));
    s.ensure_dirs().unwrap();
    (dir, s)
}

fn png(dir: &Path, name: &str, shade: u8) -> PathBuf {
    let p = dir.join(name);
    DynamicImage::ImageRgb8(RgbImage::from_pixel(40, 30, Rgb([shade, 0, 0])))
        .save_with_format(&p, ImageFormat::Png)
        .unwrap();
    p
}

fn ingest(s: &Store, src: &Path) -> Result<(String, StoredMeta), process::ProcessError> {
    let (tmp, id, _) = s.copy_in(src, |_| true).unwrap();
    s.commit(&tmp, &id, 2000).map(|m| (id, m))
}

#[test]
fn copy_to_workdir_keeps_a_dotfile_name_and_deconflicts() {
    let (dir, s) = store();
    let src = png(dir.path(), "a.png", 10);
    let (id, _) = ingest(&s, &src).unwrap();
    let work = dir.path().join("work");
    std::fs::create_dir_all(&work).unwrap();
    let first = s.copy_original_to(&id, &work, ".env").unwrap();
    let second = s.copy_original_to(&id, &work, ".env").unwrap();
    assert_eq!(first.file_name().unwrap(), ".env");
    assert_eq!(second.file_name().unwrap(), ".env_1");
    assert_eq!(
        std::fs::read(&second).unwrap(),
        std::fs::read(&src).unwrap()
    );
    assert!(s
        .copy_original_to(&id, &work.join("missing"), "x.png")
        .is_err());
    assert!(s.copy_original_to("../escape", &work, "x.png").is_err());
}

#[test]
fn an_undecoded_file_is_placed_as_it_came_and_derived_only_when_opened() {
    let (dir, s) = store();
    // A ZIP that names itself a Word document: placing it must not open it.
    let src = dir.path().join("report.docx");
    let bytes = b"PK\x03\x04 not really a zip";
    std::fs::write(&src, bytes).unwrap();
    let (tmp, id, _) = s.copy_in(&src, |_| true).unwrap();
    s.place_undecoded(&tmp, &id, "report.docx").unwrap();
    let fp = fingerprint(2000);
    assert!(
        s.has_blob(&id) && s.blob_len(&id) == Some(bytes.len() as u64),
        "stored, sized from the file system"
    );
    assert!(s.meta(&id, &fp).is_none(), "nothing derived");
    assert!(!tmp.exists(), "the incoming file moved");
    assert!(
        s.is_unread(&id),
        "marked, so passive requests leave it alone"
    );
    assert!(
        s.blob_path(&id, "docx").is_file(),
        "an extension a kind keeps stays"
    );
    // The same bytes again are not stored twice.
    let (tmp2, id2, _) = s.copy_in(&src, |_| true).unwrap();
    s.place_undecoded(&tmp2, &id2, "other.bin").unwrap();
    assert_eq!(id, id2);
    assert!(!tmp2.exists());
    // Opened: derived then.
    let note = dir.path().join("note.txt");
    std::fs::write(&note, b"plain words\n").unwrap();
    let (tmp3, id3, _) = s.copy_in(&note, |_| true).unwrap();
    s.place_undecoded(&tmp3, &id3, "note.txt").unwrap();
    assert!(s.meta(&id3, &fp).is_none());
    assert!(s.ensure_derived(&id3, 2000).is_some());
    assert!(s.meta(&id3, &fp).is_some());
    assert!(!s.is_unread(&id3), "derived: no longer unread");
}

#[test]
fn an_undecoded_file_keeps_only_an_extension_a_kind_would_keep() {
    for (name, ext) in [
        ("a.docx", "docx"),
        ("a.PDF", "pdf"),
        ("a.zip", "zip"),
        ("a.mp4", "mp4"),
        ("a.svg", "svg"),
        ("a.txt", "bin"),
        ("a.png", "bin"),
        ("a.exe", "bin"),
        ("noext", "bin"),
        ("a.not-an-ext", "bin"),
    ] {
        assert_eq!(undecoded_extension(name), ext, "{name}");
    }
}

#[test]
fn id_validation_rejects_anything_path_like() {
    assert!(is_valid_id(&"a".repeat(64)));
    assert!(!is_valid_id(&"A".repeat(64)));
    assert!(!is_valid_id("../../etc/passwd"));
    assert!(!is_valid_id(&format!("{}/", "a".repeat(63))));
    assert!(!is_valid_id(""));
}

#[test]
fn ingest_stores_original_thumb_send_and_meta() {
    let (dir, s) = store();
    let src = png(dir.path(), "a.png", 10);
    let (id, meta) = ingest(&s, &src).unwrap();
    let fp = fingerprint(2000);
    assert!(is_valid_id(&id));
    assert_eq!(meta.mime, "image/png");
    assert_eq!((meta.width, meta.height), (40, 30));
    assert_eq!(s.meta(&id, &fp), Some(meta));
    for kind in [Kind::Original, Kind::Thumb, Kind::Send] {
        assert!(s.file(&id, &fp, kind).unwrap().0.is_file());
    }
    // incoming/ is empty again.
    assert_eq!(
        std::fs::read_dir(s.root().join("incoming"))
            .unwrap()
            .count(),
        0
    );
}

#[test]
fn same_bytes_are_stored_once() {
    let (dir, s) = store();
    let a = png(dir.path(), "a.png", 10);
    let b = dir.path().join("copy-of-a.png");
    std::fs::copy(&a, &b).unwrap();
    let (id1, _) = ingest(&s, &a).unwrap();
    let (id2, _) = ingest(&s, &b).unwrap();
    assert_eq!(id1, id2);
    assert_eq!(walk_files(&s.root().join("blobs")).unwrap().len(), 1);
}

#[test]
fn text_file_is_stored_with_a_preview() {
    let (dir, s) = store();
    let src = dir.path().join("notes.txt");
    std::fs::write(&src, "hello").unwrap();
    let (tmp, id, _) = s.copy_in(&src, |_| true).unwrap();
    let meta = s.commit_named(&tmp, &id, "notes.txt", 2000).unwrap();
    assert_eq!(meta.kind, "text");
    assert!(!meta.is_image());
    let (thumb, _) = s.file(&id, &fingerprint(2000), Kind::Thumb).unwrap();
    assert_eq!(std::fs::read_to_string(thumb).unwrap(), "hello");
    let (send, _) = s.file(&id, &fingerprint(2000), Kind::Send).unwrap();
    assert_eq!(std::fs::read_to_string(send).unwrap(), "hello");
}

#[test]
fn cancelled_copy_leaves_nothing_behind() {
    let (dir, s) = store();
    let src = png(dir.path(), "a.png", 10);
    assert!(s.copy_in(&src, |_| false).is_err());
    assert!(walk_files(&s.root()).unwrap().is_empty());
}

#[test]
fn a_failed_decode_is_discarded_but_a_processed_one_is_kept() {
    let (dir, s) = store();
    let bad = png(dir.path(), "bad.png", 1);
    let bytes = std::fs::read(&bad).unwrap();
    std::fs::write(&bad, &bytes[..bytes.len() / 3]).unwrap();
    let (tmp, id, _) = s.copy_in(&bad, |_| true).unwrap();
    let (blob, kind) = s.place(&tmp, &id, "bad.png").unwrap();
    assert!(s
        .derive_and_save(&id, &blob, kind, "bad.png", 2000)
        .is_err());
    s.discard_if_unprocessed(&id);
    assert!(walk_files(&s.root().join("blobs")).unwrap().is_empty());

    s.place_undecoded(&s.copy_in(&bad, |_| true).unwrap().0, &id, "bad.png").unwrap();
    s.mark_sent(&id);
    s.discard_if_unprocessed(&id); // an agent has received it: kept, with nothing derived
    assert_eq!(walk_files(&s.root().join("blobs")).unwrap().len(), 1);

    let (good, _) = ingest(&s, &png(dir.path(), "good.png", 2)).unwrap();
    s.discard_if_unprocessed(&good);
    assert!(s.meta(&good, &fingerprint(2000)).is_some());
}

/// A file stored unopened may not be delivered (and marked sent) yet, so another
/// job's failure on the same bytes must not take it.
#[test]
fn a_file_stored_unopened_survives_a_failed_job_for_the_same_bytes() {
    let (dir, s) = store();
    let bad = png(dir.path(), "bad.png", 1);
    let bytes = std::fs::read(&bad).unwrap();
    std::fs::write(&bad, &bytes[..bytes.len() / 3]).unwrap();
    let copy = || s.copy_in(&bad, |_| true).unwrap();

    for unopened_first in [true, false] {
        let (mut upload, id, _) = copy();
        if unopened_first {
            s.place_undecoded(&upload, &id, "bad.png").unwrap();
            upload = copy().0;
        }
        let (blob, kind) = s.place(&upload, &id, "bad.png").unwrap();
        if !unopened_first {
            s.place_undecoded(&copy().0, &id, "bad.png").unwrap();
        }
        assert!(s.derive_and_save(&id, &blob, kind, "bad.png", 2000).is_err());
        s.discard_if_unprocessed(&id);
        assert!(s.has_blob(&id), "unopened_first: {unopened_first}");
        std::fs::remove_file(blob).unwrap();
        std::fs::remove_file(s.root().join("unread").join(&id)).unwrap();
    }
}

/// A jekt that wasn't delivered gives back what it was charged, never
/// below zero (SPEC_JEKT_FILE_TRANSFER_2026_10_05.md §6.4).
#[test]
fn session_inline_bytes_can_be_refunded() {
    let (_dir, s) = store();
    s.add_session_inline_bytes("sess-r", 1500);
    s.refund_session_inline_bytes("sess-r", 1000);
    assert_eq!(s.session_inline_bytes("sess-r"), 500);
    s.refund_session_inline_bytes("sess-r", 9999);
    assert_eq!(s.session_inline_bytes("sess-r"), 0);
    s.refund_session_inline_bytes("sess-none", 10);
    assert_eq!(s.session_inline_bytes("sess-none"), 0);
}

#[test]
fn session_inline_bytes_accumulate_and_persist() {
    let (_dir, s) = store();
    assert_eq!(s.session_inline_bytes("sess-1"), 0);
    s.add_session_inline_bytes("sess-1", 1000);
    s.add_session_inline_bytes("sess-1", 500);
    assert_eq!(s.session_inline_bytes("sess-1"), 1500);
    assert_eq!(s.session_inline_bytes("sess-2"), 0);
    // A fresh Store over the same root sees it (a restart).
    let again = Store::new(s.root().to_path_buf());
    assert_eq!(again.session_inline_bytes("sess-1"), 1500);
    // A first turn counted before the session had an id carries over.
    s.add_session_inline_bytes("block:b1:new", 700);
    s.adopt_session_inline_bytes("block:b1:new", "sess-1");
    assert_eq!(s.session_inline_bytes("sess-1"), 2200);
    assert_eq!(
        s.session_inline_bytes("block:b1:new"),
        0,
        "moved, not copied"
    );
    s.adopt_session_inline_bytes("block:b1:new", "sess-1");
    assert_eq!(
        s.session_inline_bytes("sess-1"),
        2200,
        "adopting twice adds nothing"
    );
    // Kept for the full retention window, not the 7-day unsent one.
    let then = SystemTime::now() - Duration::from_secs(8 * 24 * 3600);
    for p in walk_files(&s.root().join("sessions")).unwrap() {
        set_mtime(&p, then).unwrap();
    }
    assert_eq!(s.sweep(Duration::from_secs(30 * 24 * 3600)), 0);
    assert_eq!(s.session_inline_bytes("sess-1"), 2200);
}

fn age_all(s: &Store, id: &str, days: u64) {
    let then = SystemTime::now() - Duration::from_secs(days * 24 * 3600);
    for p in walk_files(s.root()).unwrap() {
        if p.to_string_lossy().contains(id) {
            set_mtime(&p, then).unwrap();
        }
    }
}

#[test]
fn never_sent_attachments_go_after_seven_days_sent_ones_never() {
    let (dir, s) = store();
    let (draft, _) = ingest(&s, &png(dir.path(), "draft.png", 1)).unwrap();
    let (sent, _) = ingest(&s, &png(dir.path(), "sent.png", 2)).unwrap();
    s.mark_sent(&sent);
    age_all(&s, &draft, 8);
    age_all(&s, &sent, 8);
    let thirty = Duration::from_secs(30 * 24 * 3600);
    assert_eq!(s.sweep(thirty), 4, "the draft's four files go");
    let fp = fingerprint(2000);
    assert!(s.meta(&draft, &fp).is_none());
    assert!(s.meta(&sent, &fp).is_some());
    // History names a sent file by its hash for as long as the history exists: no age takes it.
    age_all(&s, &sent, 400);
    assert_eq!(
        s.sweep_counted(thirty),
        (0, 5),
        "four files and the marker are kept, and counted"
    );
    assert!(
        s.meta(&sent, &fp).is_some(),
        "a year untouched, it still opens"
    );
    assert!(s
        .file(&sent, &fp, Kind::Original)
        .is_some_and(|(p, _)| p.is_file()));
}

/// Linux allows 255 bytes for a name, and a name of a few dozen characters can be longer than that.
#[test]
fn a_long_non_latin_name_still_gets_a_named_link() {
    let (dir, s) = store();
    let (id, _) = ingest(&s, &png(dir.path(), "a.png", 5)).unwrap();
    for characters in [80, 120, 300] {
        let name = format!("{}.pdf", "日".repeat(characters));
        let link = s
            .named_link(&id, &name)
            .unwrap_or_else(|| panic!("{characters} characters"));
        assert!(link.is_file());
        let file = link.file_name().unwrap().to_str().unwrap();
        assert!(file.ends_with(".pdf") && file.len() <= 200, "{file}");
    }
}

#[test]
fn a_named_link_and_an_unread_file_of_a_sent_attachment_are_never_swept() {
    let (dir, s) = store();
    let (id, _) = ingest(&s, &png(dir.path(), "kept.png", 3)).unwrap();
    s.mark_sent(&id);
    let link = s.root().join("named").join(&id).join("report.pdf");
    std::fs::create_dir_all(link.parent().unwrap()).unwrap();
    std::fs::write(&link, b"x").unwrap();
    // A named link of an id with no marker is still a sent file's: the link is made at send time.
    let other = "c".repeat(64);
    let other_link = s.root().join("named").join(&other).join("a.txt");
    std::fs::create_dir_all(other_link.parent().unwrap()).unwrap();
    std::fs::write(&other_link, b"x").unwrap();
    age_all(&s, &id, 400);
    age_all(&s, &other, 400);
    assert_eq!(s.sweep(Duration::from_secs(30 * 24 * 3600)), 0);
    assert!(link.is_file() && other_link.is_file());
}

#[test]
fn sweep_removes_stale_files_and_keeps_recent_ones() {
    let (dir, s) = store();
    let (old_id, _) = ingest(&s, &png(dir.path(), "old.png", 1)).unwrap();
    let (new_id, _) = ingest(&s, &png(dir.path(), "new.png", 2)).unwrap();
    let long_ago = SystemTime::now() - Duration::from_secs(40 * 24 * 3600);
    for p in walk_files(&s.root()).unwrap() {
        if p.to_string_lossy().contains(&old_id) {
            set_mtime(&p, long_ago).unwrap();
        }
    }
    let removed = s.sweep(Duration::from_secs(30 * 24 * 3600));
    assert_eq!(removed, 4);
    let fp = fingerprint(2000);
    assert!(s.meta(&old_id, &fp).is_none());
    assert!(s.meta(&new_id, &fp).is_some());
}

/// A file sent with a message held for an agent that can't work is delivered with it up to a day
/// later, and a sent file is never swept at all: a short retention setting takes nothing of it.
#[test]
fn a_short_retention_never_sweeps_a_sent_file() {
    let (dir, s) = store();
    let (id, _) = ingest(&s, &png(dir.path(), "held.png", 1)).unwrap();
    s.mark_sent(&id);
    let aged = |hours: u64| {
        let then = SystemTime::now() - Duration::from_secs(hours * 3600);
        for p in walk_files(s.root()).unwrap() {
            if p.to_string_lossy().contains(&id) {
                set_mtime(&p, then).unwrap();
            }
        }
    };
    let minute = Duration::from_secs(60);
    aged(23);
    assert_eq!(
        s.sweep(minute),
        0,
        "23 h old: a held message could still be waiting for it"
    );
    aged(26);
    assert_eq!(
        s.sweep(minute),
        0,
        "past the hold, a sent file is still history's"
    );
    assert!(s.meta(&id, &fingerprint(2000)).is_some());
}

#[test]
fn touch_rescues_an_attachment_from_the_sweep() {
    let (dir, s) = store();
    let (id, _) = ingest(&s, &png(dir.path(), "a.png", 1)).unwrap();
    let long_ago = SystemTime::now() - Duration::from_secs(40 * 24 * 3600);
    for p in walk_files(&s.root()).unwrap() {
        set_mtime(&p, long_ago).unwrap();
    }
    s.touch(&id, &fingerprint(2000));
    assert_eq!(s.sweep(Duration::from_secs(30 * 24 * 3600)), 0);
    assert!(s.meta(&id, &fingerprint(2000)).is_some());
}

#[test]
fn changing_the_send_edge_rederives_from_the_stored_original() {
    let (dir, s) = store();
    let p = dir.path().join("wide.png");
    DynamicImage::ImageRgb8(RgbImage::from_pixel(1200, 600, Rgb([5, 5, 5])))
        .save_with_format(&p, ImageFormat::Png)
        .unwrap();
    let (id, first) = ingest(&s, &p).unwrap();
    assert_eq!(first.send_width, 1200);
    assert!(s.meta(&id, &fingerprint(800)).is_none());
    let again = s.ensure_derived(&id, 800).unwrap();
    assert_eq!((again.send_width, again.send_height), (800, 400));
    // The original fingerprint is untouched.
    assert_eq!(s.meta(&id, &fingerprint(2000)).unwrap().send_width, 1200);
}

fn derived_file(s: &Store, id: &str, name: &str) -> PathBuf {
    let dir = s.root().join("derived").join(&id[..2]);
    std::fs::create_dir_all(&dir).unwrap();
    let p = dir.join(format!("{id}.{name}"));
    std::fs::write(&p, b"x").unwrap();
    p
}

#[test]
fn a_message_that_names_the_text_version_names_its_attachment() {
    let (a, b) = ("a".repeat(64), "b".repeat(64));
    let note = format!("1. report.pdf [PDF, 2 pages; text version: /home/u/.agentmux/data/attachments/derived/aa/{a}.v1-e1568.text.txt]\n2. memo.docx [text version: C:\\\\Users\\\\u\\\\attachments\\\\derived\\\\bb\\\\{b}.v1-e1568.text.txt] again /derived/aa/{a}.v1-e1568.text.txt");
    assert_eq!(text_cache_ids(&note), vec![a, b]);
    assert!(text_cache_ids("a plain message with no attachment").is_empty());
    let near = format!(
        "derived/aa/{}.v1.thumb.png and derived/aa/{}.v1.json",
        "a".repeat(64),
        "a".repeat(64)
    );
    assert!(
        text_cache_ids(&near).is_empty(),
        "only a text version is a text cache"
    );
}

#[test]
fn removing_the_text_cache_leaves_the_original_and_the_rest_and_the_next_send_extracts_again() {
    let (_dir, s) = store();
    let (a, b) = ("a".repeat(64), "b".repeat(64));
    let (text, text_old, thumb, meta, sent) = (
        derived_file(&s, &a, "v1-e1568.text.txt"),
        derived_file(&s, &a, "v1-e1024.text.md"),
        derived_file(&s, &a, "v1-e1568.thumb.png"),
        derived_file(&s, &a, "v1-e1568.json"),
        derived_file(&s, &a, "sent"),
    );
    let other = derived_file(&s, &b, "v1-e1568.text.txt");
    let blob = s.blob_path(&a, "pdf");
    std::fs::create_dir_all(blob.parent().unwrap()).unwrap();
    std::fs::write(&blob, b"%PDF").unwrap();
    assert_eq!(
        s.remove_text_caches(&[
            a.clone(),
            "../../etc/passwd".to_string(),
            "short".to_string()
        ]),
        2
    );
    assert!(!text.exists() && !text_old.exists());
    assert!(
        thumb.exists() && meta.exists() && sent.exists() && blob.exists(),
        "only the text goes"
    );
    assert!(other.exists(), "another attachment's text stays");
    assert_eq!(
        s.remove_text_caches(&[a]),
        0,
        "a second removal finds nothing"
    );
}
