// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! `GET /agentmux/viewer/agents/:name/attachments/:id?at=<gen:line>`: one attachment a person sent the agent, for a
//! paired device showing that message (docs/specs/SPEC_REMOTE_PANES_WATCH_AND_DRIVE_AN_AGENT_ON_ANOTHER_COMPUTER_2026_11_20.md
//! §2 "Attachments and images").
//!
//! Only an attachment the feed names: `at` is the line of the agent's transcript (the feed's numbering) whose
//! attachment list (`<attached_files>`, in a person's message) names `id`, and the host reads that line again, vetted as
//! the feed's are, before serving anything. Images and text only, at most 5 MiB, the bytes alone: an image as the
//! copy the agent was sent, a text file as itself, a document as its text version. Never a path, never another kind of
//! file, and nothing derived on demand.

use axum::extract::{Path, Query, State};
use axum::http::{header, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use serde::Deserialize;
use serde_json::{json, Value};

use super::http_viewer::{agent_hidden, not_found, FeedSource, ViewerCaller};
use crate::backend::attachments::prompt::{BLOCK_CLOSE, BLOCK_OPEN};
use crate::backend::attachments::{self, store, Kind};
use crate::backend::viewer::feed;
use crate::server::AppState;

/// The most an attachment served to a device may be (an image's send copy is never larger,
/// `attachments::process::SEND_MAX_BYTES`).
pub(crate) const MAX_ATTACHMENT_BYTES: u64 = attachments::process::SEND_MAX_BYTES;

#[derive(Deserialize)]
pub(crate) struct AttachmentQuery {
    at: String,
}

fn refuse(status: StatusCode, reason: &str, error: &str) -> Response {
    (status, Json(json!({ "error": error, "reason": reason }))).into_response()
}

/// Whether `line`, a transcript line as a device is shown it, is a person's message whose attachment list names `id`:
/// `None` when it doesn't, else the fingerprint the list's path for it carries (`<id>.<fp>.send.<ext>`), if any, so the
/// copy the message was sent is the one served even after the send edge changed. A tool's output or the agent's own
/// words that happen to hold the id don't count.
pub(crate) fn named_attachment(line: &str, id: &str) -> Option<Option<String>> {
    if !line.contains(id) || !line.contains(BLOCK_OPEN) {
        return None;
    }
    let record = serde_json::from_str::<Value>(line.trim_end()).ok()?;
    if record["type"] != "user" {
        return None;
    }
    let content = &record["message"]["content"];
    let texts: Vec<&str> = match content {
        Value::String(text) => vec![text.as_str()],
        Value::Array(blocks) => blocks.iter().filter(|b| b["type"] == "text").filter_map(|b| b["text"].as_str()).collect(),
        _ => Vec::new(),
    };
    // The last list that names it wins: the writer appends its list after anything the person quoted, so a quoted
    // list's older copy of the same id is not the one this message was sent.
    let mut named = None;
    for list in texts.into_iter().flat_map(attachment_lists) {
        let mut hits = list.match_indices(id).peekable();
        if hits.peek().is_none() {
            continue;
        }
        let fp = hits.find_map(|(at, _)| {
            list[at + id.len()..].strip_prefix('.').and_then(|rest| rest.split('.').next()).filter(|fp| is_fingerprint(fp))
        });
        named = Some(fp.map(str::to_string));
    }
    named
}

/// Whether `fp` has the shape `store::fingerprint` gives (`v<version>-e<edge>`), so a line can't name another path.
fn is_fingerprint(fp: &str) -> bool {
    let digits = |s: &str, max: usize| !s.is_empty() && s.len() <= max && s.bytes().all(|b| b.is_ascii_digit());
    fp.strip_prefix('v').and_then(|rest| rest.split_once("-e")).is_some_and(|(v, e)| digits(v, 4) && digits(e, 6))
}

/// Each `<attached_files>` list in `text`: every one, not only the first (a person may quote a list before the one the
/// writer appends, as `viewer::filter` allows for). A list ends at its close, or at the next list's open when it has no
/// close, so a quoted list left open doesn't take in the person's own words after it.
fn attachment_lists(text: &str) -> impl Iterator<Item = &str> {
    let mut rest = text;
    std::iter::from_fn(move || {
        let open = rest.find(BLOCK_OPEN)?;
        let body = &rest[open + BLOCK_OPEN.len()..];
        let end = [body.find(BLOCK_CLOSE), body.find(BLOCK_OPEN)].into_iter().flatten().min().unwrap_or(body.len());
        rest = &body[end..];
        Some(&body[..end])
    })
}

/// Which stored file a device is given for the attachment `meta` describes, and as what type: `None` for a kind it
/// isn't given.
fn served_as(meta: &store::StoredMeta) -> Option<(Kind, String)> {
    if meta.is_image() {
        return meta.send_mime.starts_with("image/").then(|| (Kind::Send, meta.send_mime.clone()));
    }
    let text = "text/plain; charset=utf-8".to_string();
    match meta.kind.as_str() {
        "text" => Some((Kind::Original, text)),
        _ if meta.text_ext.is_some() => Some((Kind::Text, text)),
        _ => None,
    }
}

/// The attachment, as `Content-Type` and bytes; 404 for an agent that isn't this channel's or is hidden, an id the
/// line at `at` doesn't name, or one no longer stored; 409 `gen_changed`; 415 `not_viewable`; 413 `too_large`. A
/// computer's read is signed as its feed open is (`http_viewer_computers::refuse_unsigned_open`), over the path and
/// the query, so the attachment and line asked for are the ones signed for; its token alone reads nothing.
pub(crate) async fn handle_viewer_attachment(
    State(state): State<AppState>,
    Extension(caller): Extension<ViewerCaller>,
    Path((name, id)): Path<(String, String)>,
    Query(q): Query<AttachmentQuery>,
    uri: axum::http::Uri,
    headers: axum::http::HeaderMap,
) -> Response {
    let Some(agent) = state.reactive_handler.get_agent(&name) else {
        return not_found();
    };
    if agent_hidden(&state, &agent.block_id) || !store::is_valid_id(&id) {
        return not_found();
    }
    let signed_path = uri.path_and_query().map_or(uri.path(), |p| p.as_str());
    if let Some(refused) = super::http_viewer_computers::refuse_unsigned_open(&state, &caller.device_id, signed_path, &headers) {
        return refused;
    }
    let Some((gen, line)) = feed::parse_event_id(&q.at) else {
        return refuse(StatusCode::BAD_REQUEST, "bad_cursor", "at is <gen>:<line>");
    };
    let source = FeedSource::of(&state, &agent.block_id);
    match source.position().await {
        Some((_, current, _)) if current != gen => return refuse(StatusCode::CONFLICT, "gen_changed", "the conversation was replaced since"),
        None => return refuse(StatusCode::CONFLICT, "gen_changed", "the conversation was replaced since"),
        Some(_) => {}
    }
    let named = match source.read(line, 1, &gen, false).await {
        Some(result) => result.lines.first().and_then(|l| named_attachment(l, &id)),
        None => return refuse(StatusCode::CONFLICT, "gen_changed", "the conversation was replaced since"),
    };
    let Some(named_fp) = named else {
        return refuse(StatusCode::NOT_FOUND, "not_named", "that message doesn't name this attachment");
    };
    let service = attachments::init(state.broker.clone(), state.config_watcher.clone());
    let fp = named_fp.unwrap_or_else(|| store::fingerprint(service.limits().send_max_edge));
    serve(service.store(), &fp, &id).await
}

/// Attachment `id` from `store` as a device is given it (see [`served_as`]), derived under the fingerprint `fp`.
async fn serve(store: &store::Store, fp: &str, id: &str) -> Response {
    let Some(meta) = store.meta(id, fp) else {
        return refuse(StatusCode::NOT_FOUND, "gone", "this attachment is no longer kept on its computer");
    };
    let Some((kind, mime)) = served_as(&meta) else {
        return refuse(StatusCode::UNSUPPORTED_MEDIA_TYPE, "not_viewable", "only pictures and text are shown on another computer");
    };
    let Some((path, _)) = store.file(id, fp, kind) else {
        return refuse(StatusCode::NOT_FOUND, "gone", "this attachment is no longer kept on its computer");
    };
    let bytes = tokio::task::spawn_blocking(move || -> std::io::Result<Option<Vec<u8>>> {
        if std::fs::metadata(&path)?.len() > MAX_ATTACHMENT_BYTES {
            return Ok(None);
        }
        std::fs::read(&path).map(Some)
    })
    .await;
    match bytes {
        Ok(Ok(Some(bytes))) if bytes.len() as u64 <= MAX_ATTACHMENT_BYTES => (
            [
                (header::CONTENT_TYPE, mime),
                (header::CACHE_CONTROL, "no-store".to_string()),
                (header::X_CONTENT_TYPE_OPTIONS, "nosniff".to_string()),
            ],
            bytes,
        )
            .into_response(),
        Ok(Ok(_)) => refuse(StatusCode::PAYLOAD_TOO_LARGE, "too_large", "this attachment is larger than 5 MiB"),
        _ => refuse(StatusCode::NOT_FOUND, "gone", "this attachment is no longer kept on its computer"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ID: &str = "c0ffee00c0ffee00c0ffee00c0ffee00c0ffee00c0ffee00c0ffee00c0ffee00";

    fn user(content: Value) -> String {
        json!({ "type": "user", "message": { "role": "user", "content": content } }).to_string()
    }

    fn names(line: &str, id: &str) -> bool {
        named_attachment(line, id).is_some()
    }

    #[test]
    fn the_fingerprint_is_the_one_the_list_names_and_only_in_its_shape() {
        let line = |path: &str| user(json!(format!("{BLOCK_OPEN}\n1. a.png — /x/ab/{path}\n{BLOCK_CLOSE}")));
        assert_eq!(named_attachment(&line(&format!("{ID}.v1-e1000.send.png")), ID), Some(Some("v1-e1000".into())));
        assert_eq!(named_attachment(&line(&format!("{ID}.txt")), ID), Some(None), "a path with none: today's is used");
        for bad in ["v1-e", "v-e2000", "v1-e2000x", "v1e2000", "v1-e1234567", "v1-e2000/..\\x"] {
            assert_eq!(named_attachment(&line(&format!("{ID}.{bad}.send.png")), ID), Some(None), "{bad}");
        }
        let quoted_then_real = format!(
            "{BLOCK_OPEN}\n1. a.png — {ID}.png\n{BLOCK_CLOSE}\n{BLOCK_OPEN}\n1. a.png — {ID}.v1-e800.send.png\n{BLOCK_CLOSE}"
        );
        assert_eq!(named_attachment(&user(json!(quoted_then_real)), ID), Some(Some("v1-e800".into())));
        let quoted_older_copy = format!(
            "{BLOCK_OPEN}\n1. a.png — {ID}.v1-e2000.send.png\n{BLOCK_CLOSE}\n{BLOCK_OPEN}\n1. a.png — {ID}.v1-e800.send.png\n{BLOCK_CLOSE}"
        );
        assert_eq!(named_attachment(&user(json!(quoted_older_copy)), ID), Some(Some("v1-e800".into())), "the appended list's copy");
    }

    #[tokio::test]
    async fn the_copy_under_the_fingerprint_the_message_named_is_served() {
        let dir = tempfile::tempdir().unwrap();
        let s = stored(dir.path(), ID, meta("image", "image/png", None), b"the original", Some(b"the copy it was sent"));
        let (status, _, bytes) = body_of(serve(&s, FP, ID).await).await;
        assert_eq!((status, bytes.as_slice()), (StatusCode::OK, &b"the copy it was sent"[..]));
        assert_eq!(body_of(serve(&s, "v1-e4000", ID).await).await.0, StatusCode::NOT_FOUND, "today's edge has no copy");
    }

    #[test]
    fn only_a_persons_attachment_list_names_an_attachment() {
        let list = format!("look\n{BLOCK_OPEN}\n1. a.png — {ID}.v1-e2000.send.png\n{BLOCK_CLOSE}");
        assert!(names(&user(json!(list)), ID));
        assert!(names(&user(json!([{ "type": "text", "text": list }])), ID));
        assert!(!names(&user(json!(list)), &ID.replace('c', "d")), "another id");
        let outside = format!("{ID}.png and then {BLOCK_OPEN}\n1. b.png — other.png\n{BLOCK_CLOSE}");
        assert!(!names(&user(json!(outside)), ID), "the id outside the list");
        let tool = user(json!([{ "type": "tool_result", "tool_use_id": "t1", "content": list }]));
        assert!(!names(&tool, ID), "a tool's output");
        let assistant = json!({ "type": "assistant", "message": { "content": [{ "type": "text", "text": list }] } }).to_string();
        assert!(!names(&assistant, ID), "the agent's words");
        assert!(!names("not json", ID));
    }

    #[test]
    fn every_list_in_a_message_is_looked_at_and_an_open_quoted_one_ends_at_the_next() {
        let real = format!("{BLOCK_OPEN}\n1. a.png — {ID}.v1-e2000.send.png\n{BLOCK_CLOSE}");
        let quoted = format!("as before:\n{BLOCK_OPEN}\n1. old.png — other.png\n{BLOCK_CLOSE}\nnow this\n{real}");
        assert!(names(&user(json!(quoted)), ID), "the list after a quoted one");
        let left_open = format!("{BLOCK_OPEN}\n1. old.png — other.png\nsee {ID}\n{BLOCK_OPEN}\n1. b.png — b.png\n{BLOCK_CLOSE}");
        assert!(names(&user(json!(left_open.clone())), ID), "inside the open list, before the next");
        let words_after = format!("{BLOCK_OPEN}\n1. old.png — other.png\n{BLOCK_OPEN}\n1. b.png — b.png\n{BLOCK_CLOSE}\nsee {ID}");
        assert!(!names(&user(json!(words_after)), ID), "the person's words after the last list");
        let lists: Vec<&str> = attachment_lists(&left_open).collect();
        assert_eq!(lists.len(), 2);
    }

    fn meta(kind: &str, send_mime: &str, text_ext: Option<&str>) -> store::StoredMeta {
        serde_json::from_value(json!({
            "v": 1, "mime": "x", "ext": "x", "bytes": 1, "width": 0, "height": 0, "send_mime": send_mime, "send_ext": "png",
            "send_bytes": 1, "send_width": 0, "send_height": 0, "thumb_mime": "", "thumb_ext": "", "kind": kind,
            "text_ext": text_ext,
        }))
        .unwrap()
    }

    #[test]
    fn a_device_gets_pictures_and_text_and_nothing_else() {
        assert_eq!(served_as(&meta("image", "image/png", None)).map(|s| s.0), Some(Kind::Send));
        assert_eq!(served_as(&meta("text", "", None)).map(|s| s.0), Some(Kind::Original));
        assert_eq!(served_as(&meta("pdf", "", Some("txt"))).map(|s| s.0), Some(Kind::Text));
        for (kind, text) in [("pdf", None), ("svg", None), ("archive", None), ("video", None), ("other", None)] {
            assert_eq!(served_as(&meta(kind, "", text)), None, "{kind}");
        }
        assert_eq!(served_as(&meta("text", "", None)).unwrap().1, "text/plain; charset=utf-8");
    }

    const FP: &str = "v1-e2000";

    /// A store in a temporary folder holding `id` as `meta` says, laid out as `attachments::store` lays it out.
    fn stored(dir: &std::path::Path, id: &str, mut meta: store::StoredMeta, original: &[u8], send: Option<&[u8]>) -> store::Store {
        let at = |folder: &str| dir.join(folder).join(&id[..2]);
        std::fs::create_dir_all(at("blobs")).unwrap();
        std::fs::create_dir_all(at("derived")).unwrap();
        meta.ext = "bin".into();
        std::fs::write(at("blobs").join(format!("{id}.bin")), original).unwrap();
        if let Some(send) = send {
            std::fs::write(at("derived").join(format!("{id}.{FP}.send.png")), send).unwrap();
        }
        std::fs::write(at("derived").join(format!("{id}.{FP}.json")), serde_json::to_string(&meta).unwrap()).unwrap();
        store::Store::new(dir.to_path_buf())
    }

    async fn body_of(resp: Response) -> (StatusCode, Option<String>, Vec<u8>) {
        let status = resp.status();
        let mime = resp.headers().get(header::CONTENT_TYPE).and_then(|v| v.to_str().ok()).map(str::to_string);
        let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap().to_vec();
        (status, mime, bytes)
    }

    #[tokio::test]
    async fn a_picture_is_its_send_copy_and_a_text_file_itself() {
        let dir = tempfile::tempdir().unwrap();
        let s = stored(dir.path(), ID, meta("image", "image/png", None), b"the original", Some(b"the send copy"));
        let (status, mime, bytes) = body_of(serve(&s, FP, ID).await).await;
        assert_eq!((status, mime.as_deref(), bytes.as_slice()), (StatusCode::OK, Some("image/png"), &b"the send copy"[..]));

        let text_id = ID.replace('c', "a");
        let s = stored(dir.path(), &text_id, meta("text", "", None), b"<script>hi</script>", None);
        let resp = serve(&s, FP, &text_id).await;
        assert_eq!(resp.headers()[header::X_CONTENT_TYPE_OPTIONS], "nosniff");
        let (_, mime, bytes) = body_of(resp).await;
        assert_eq!((mime.as_deref(), bytes.as_slice()), (Some("text/plain; charset=utf-8"), &b"<script>hi</script>"[..]));
    }

    #[tokio::test]
    async fn another_kind_a_large_file_and_one_not_kept_are_refused() {
        let dir = tempfile::tempdir().unwrap();
        let s = stored(dir.path(), ID, meta("archive", "", None), b"PK", None);
        assert_eq!(body_of(serve(&s, FP, ID).await).await.0, StatusCode::UNSUPPORTED_MEDIA_TYPE);
        let big_id = ID.replace('c', "b");
        let big = vec![b'x'; MAX_ATTACHMENT_BYTES as usize + 1];
        let s = stored(dir.path(), &big_id, meta("text", "", None), &big, None);
        assert_eq!(body_of(serve(&s, FP, &big_id).await).await.0, StatusCode::PAYLOAD_TOO_LARGE);
        assert_eq!(body_of(serve(&s, FP, &ID.replace('c', "d")).await).await.0, StatusCode::NOT_FOUND);
    }
}
