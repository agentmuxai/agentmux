// Copyright 2025-2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use std::path::PathBuf;

use axum::{
    body::Body,
    extract::{Path as AxumPath, Query, State},
    http::{header, HeaderMap, StatusCode},
    response::{IntoResponse, Json, Response},
};
use serde_json::json;
use tokio::io::{AsyncReadExt, AsyncSeekExt};

use crate::backend::base::expand_home_dir_safe;
use crate::backend::{docsite, schema};

use super::AppState;

#[derive(serde::Deserialize)]
pub(super) struct FileQueryParams {
    zoneid: Option<String>,
    name: Option<String>,
    #[serde(default)]
    offset: i64,
}

#[derive(serde::Deserialize)]
pub(super) struct LocalFileQueryParams {
    path: Option<String>,
    /// The pane asking; a pane confined to a folder is served only files inside it.
    block_id: Option<String>,
}

// Media pane (SPEC_MEDIA_PANE_2026_07_26.md): local video/image files run
// larger than the 10MB text-editor cap `readeditorfile` uses — this
// session's own generated clips ranged 6-28MB for a few seconds of
// 1920x1080 footage. Sized for local video, not copied from the editor's
// text-oriented number.
const STREAM_LOCAL_FILE_MAX_BYTES: u64 = 500_000_000;

pub(super) async fn handle_mux_file(
    State(state): State<AppState>,
    Query(params): Query<FileQueryParams>,
) -> Response {
    let zone_id = match &params.zoneid {
        Some(z) if !z.is_empty() => z.as_str(),
        _ => {
            return (
                StatusCode::BAD_REQUEST,
                Json(json!({"error": "missing zoneid"})),
            )
                .into_response()
        }
    };
    let name = match &params.name {
        Some(n) if !n.is_empty() => n.as_str(),
        _ => {
            return (
                StatusCode::BAD_REQUEST,
                Json(json!({"error": "missing name"})),
            )
                .into_response()
        }
    };

    // Get file metadata
    let file_info = match state.filestore.stat(zone_id, name) {
        Ok(Some(info)) => info,
        // Nothing saved under that name yet (a terminal's output, for a pane just opened): an empty answer, not a 404, which the browser
        // logs as a failed load in its console on every new pane. The web client takes 204 as "no file" (`fetchMuxFile`).
        Ok(None) => return StatusCode::NO_CONTENT.into_response(),
        Err(e) => {
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({"error": e.to_string()})),
            )
                .into_response()
        }
    };

    // Read file data
    let (data_offset, data) = match state.filestore.read_at(zone_id, name, params.offset, 0) {
        Ok(result) => result,
        Err(e) => {
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({"error": e.to_string()})),
            )
                .into_response()
        }
    };

    // Build X-ZoneFileInfo header (base64-encoded JSON metadata)
    let file_info_json = serde_json::to_string(&file_info).unwrap_or_default();
    let file_info_b64 =
        base64::Engine::encode(&base64::engine::general_purpose::STANDARD, &file_info_json);

    Response::builder()
        .status(StatusCode::OK)
        .header("Content-Type", "application/octet-stream")
        .header("X-ZoneFileInfo", file_info_b64)
        // Where the body starts in the file: later than the offset asked for
        // when a circular file has dropped its head.
        .header("X-ZoneFileOffset", data_offset.to_string())
        .body(Body::from(data))
        .unwrap_or_else(|_| {
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                "failed to build response",
            )
                .into_response()
        })
}

pub(super) async fn handle_schema(
    State(state): State<AppState>,
    AxumPath(path): AxumPath<String>,
) -> Response {
    let app_path = if state.app_path.is_empty() {
        return (
            StatusCode::NOT_FOUND,
            Json(json!({"error": "app path not configured"})),
        )
            .into_response();
    } else {
        PathBuf::from(&state.app_path)
    };

    let schema_dir = schema::get_schema_dir(&app_path);
    let name = match schema::normalize_schema_request(&path) {
        Some(n) => n,
        None => {
            return (
                StatusCode::BAD_REQUEST,
                Json(json!({"error": "invalid schema path"})),
            )
                .into_response()
        }
    };

    match schema::resolve_schema_path(&schema_dir, &name) {
        Some(file_path) => match std::fs::read(&file_path) {
            Ok(data) => Response::builder()
                .status(StatusCode::OK)
                .header("Content-Type", schema::SCHEMA_CONTENT_TYPE)
                .body(Body::from(data))
                .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response()),
            Err(_) => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
        },
        None => StatusCode::NOT_FOUND.into_response(),
    }
}

pub(super) async fn handle_docsite(AxumPath(path): AxumPath<String>) -> Response {
    match docsite::resolve_docsite_path(&path) {
        Some(file_path) => {
            let content_type = mime_from_path(&file_path);
            match std::fs::read(&file_path) {
                Ok(data) => Response::builder()
                    .status(StatusCode::OK)
                    .header("Content-Type", content_type)
                    .body(Body::from(data))
                    .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response()),
                Err(_) => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
            }
        }
        None => StatusCode::NOT_FOUND.into_response(),
    }
}

fn mime_from_path(path: &std::path::Path) -> &'static str {
    match path.extension().and_then(|e| e.to_str()).map(|e| e.to_lowercase()).as_deref() {
        Some("html") => "text/html; charset=utf-8",
        Some("css") => "text/css; charset=utf-8",
        Some("js") => "application/javascript; charset=utf-8",
        Some("json") => "application/json; charset=utf-8",
        Some("png") => "image/png",
        Some("jpg") | Some("jpeg") => "image/jpeg",
        Some("svg") => "image/svg+xml",
        Some("gif") => "image/gif",
        Some("webp") => "image/webp",
        Some("webm") => "video/webm",
        Some("mp4") => "video/mp4",
        Some("mov") => "video/quicktime",
        Some("wav") => "audio/wav",
        Some("woff2") => "font/woff2",
        Some("woff") => "font/woff",
        // The Editor's viewers (SPEC_EDITOR_REVAMP_UNIFIED_VIEWERS_2026_10_15.md §4.6).
        Some("avif") => "image/avif",
        Some("apng") => "image/apng",
        Some("bmp") => "image/bmp",
        Some("ico") => "image/x-icon",
        Some("pdf") => "application/pdf",
        Some("mp3") => "audio/mpeg",
        Some("ogg") | Some("oga") | Some("opus") => "audio/ogg",
        Some("flac") => "audio/flac",
        Some("m4a") => "audio/mp4",
        Some("aac") => "audio/aac",
        Some("m4v") => "video/mp4",
        Some("mjs") => "application/javascript; charset=utf-8",
        Some("wasm") => "application/wasm",
        // The rest of what people keep: a browser sniffs none of it from `application/octet-stream`, so the Editor's
        // audio and video viewer needs the type here. `.ts` is left out on purpose (TypeScript far more often than
        // MPEG transport stream); `.m2ts` is the unambiguous one.
        Some("mkv") => "video/x-matroska",
        Some("mka") => "audio/x-matroska",
        Some("avi") => "video/x-msvideo",
        Some("ogv") => "video/ogg",
        Some("mpeg") | Some("mpg") => "video/mpeg",
        Some("m2ts") => "video/mp2t",
        Some("3gp") => "video/3gpp",
        Some("3g2") => "video/3gpp2",
        Some("wmv") => "video/x-ms-wmv",
        Some("flv") => "video/x-flv",
        Some("weba") => "audio/webm",
        Some("wma") => "audio/x-ms-wma",
        Some("aif") | Some("aiff") => "audio/aiff",
        Some("mid") | Some("midi") => "audio/midi",
        Some("amr") => "audio/amr",
        Some("caf") => "audio/x-caf",
        Some("tif") | Some("tiff") => "image/tiff",
        Some("heic") => "image/heic",
        Some("heif") => "image/heif",
        Some("jxl") => "image/jxl",
        _ => "application/octet-stream",
    }
}

/// Revalidate every time (`no-cache`), so a changed file is read at once, but let the browser keep the bytes it has.
const FILE_CACHE_CONTROL: &str = "private, no-cache";

/// A validator for a file as the file system reports it: its length and modification time change together when it is
/// rewritten, which is what a watcher or a re-opened document needs to notice.
fn file_etag(metadata: &std::fs::Metadata) -> String {
    let modified = metadata
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    format!("\"{:x}-{:x}\"", metadata.len(), modified)
}

/// `304 Not Modified` when the request presents `etag` and asked for the whole file (a range needs its bytes).
fn not_modified(headers: &HeaderMap, etag: &str) -> Option<Response> {
    if headers.contains_key(header::RANGE) {
        return None;
    }
    let matches = headers
        .get(header::IF_NONE_MATCH)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.split(',').any(|t| t.trim() == etag));
    if !matches {
        return None;
    }
    Some(
        Response::builder()
            .status(StatusCode::NOT_MODIFIED)
            .header(header::ETAG, etag)
            .header(header::CACHE_CONTROL, FILE_CACHE_CONTROL)
            .body(Body::empty())
            .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response()),
    )
}

/// Streams `file` as the response: all of it, or `range` of it as `206 Partial Content`.
async fn stream_file_response(path: &std::path::Path, mut file: tokio::fs::File, range: ByteRange, total: u64, etag: String) -> Response {
    let builder = Response::builder()
        .header(header::CONTENT_TYPE, mime_from_path(path))
        .header(header::ACCEPT_RANGES, "bytes")
        .header(header::ETAG, etag)
        .header(header::CACHE_CONTROL, FILE_CACHE_CONTROL);
    let response = match range {
        // Only the requested bytes: seek, then cap the streamed read. Lets a
        // <video> poster read a file's first bytes without fetching all of it
        // (SPEC_AGENT_PANE_RICH_OUTPUT_2026_09_27.md §5).
        ByteRange::Partial(start, end) => {
            if let Err(e) = file.seek(std::io::SeekFrom::Start(start)).await {
                return failed(StatusCode::INTERNAL_SERVER_ERROR, e);
            }
            let len = end - start + 1;
            builder
                .status(StatusCode::PARTIAL_CONTENT)
                .header(header::CONTENT_RANGE, format!("bytes {start}-{end}/{total}"))
                .header(header::CONTENT_LENGTH, len.to_string())
                .body(Body::from_stream(tokio_util::io::ReaderStream::new(file.take(len))))
        }
        _ => builder
            .status(StatusCode::OK)
            .header(header::CONTENT_LENGTH, total.to_string())
            .body(Body::from_stream(tokio_util::io::ReaderStream::new(file))),
    };
    response.unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response())
}

/// Media pane (SPEC_MEDIA_PANE_2026_07_26.md): serve an arbitrary local file
/// by absolute path, for `<img>`/`<video>` display. Deliberately matches
/// `readeditorfile`'s existing posture (any absolute path the frontend
/// sends, gated by OS-level permissions rather than an in-app allowlist —
/// see the "root scoping, not a sandbox" note on the macOS `list_drives` in
/// `editor_handlers.rs`) so
/// this route isn't a stricter one-off next to an already-shipped read path
/// with the same shape. One request reads at most
/// `STREAM_LOCAL_FILE_MAX_BYTES`; a part of a larger file is served.
///
/// Honours a single `Range` (`206 Partial Content`), so a `<video>` poster can
/// read just the start of a file.
pub(super) async fn handle_stream_local_file(
    State(state): State<AppState>,
    Query(params): Query<LocalFileQueryParams>,
    headers: HeaderMap,
) -> Response {
    let raw_path = match &params.path {
        Some(p) if !p.is_empty() => p.as_str(),
        _ => {
            return (
                StatusCode::BAD_REQUEST,
                Json(json!({"error": "missing path"})),
            )
                .into_response()
        }
    };

    let (path_buf, opened) = match local_file_source(&state, params.block_id.as_deref(), raw_path).await {
        Ok(source) => source,
        Err(refused) => return refused,
    };
    let path = path_buf.as_path();

    // Async metadata + streamed read, not std::fs::read — the earlier
    // synchronous-read version blocked a shared Tokio worker thread and
    // materialized the whole file in memory for every request, which is a
    // real problem at this route's size ceiling (up to 500MB) and given the
    // Media pane's live-update re-fetch pattern (repeated large reads as
    // watched files change). Flagged in review (ReAgent P1, Codex P2).
    let metadata = match &opened {
        Some(file) => file.metadata(),
        None => tokio::fs::metadata(path).await,
    };
    let metadata = match metadata {
        Ok(m) => m,
        Err(e) => return failed(StatusCode::NOT_FOUND, e),
    };
    if !metadata.is_file() {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({"error": "stream-local-file: not a file"})),
        )
            .into_response();
    }

    let total = metadata.len();
    // A re-opened document or a re-mounted figure asks again; an ETag lets the browser keep the bytes it already has and
    // answer `304` (a document may show a thousand small images).
    let etag = file_etag(&metadata);
    if let Some(response) = not_modified(&headers, &etag) {
        return response;
    }
    let range = headers
        .get(header::RANGE)
        .and_then(|v| v.to_str().ok())
        .map_or(ByteRange::Full, |h| parse_byte_range(h, total));
    // The cap is on what one request reads, not on the file: a part of a
    // larger file is served (the hex viewer reads 64 KB at a time).
    if bytes_asked(&range, total) > STREAM_LOCAL_FILE_MAX_BYTES {
        return too_much_at_once();
    }
    if range == ByteRange::Unsatisfiable {
        return Response::builder()
            .status(StatusCode::RANGE_NOT_SATISFIABLE)
            .header(header::CONTENT_RANGE, format!("bytes */{total}"))
            .header(header::ACCEPT_RANGES, "bytes")
            .body(Body::empty())
            .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response());
    }

    let file = match opened {
        Some(file) => tokio::fs::File::from_std(file),
        None => match tokio::fs::File::open(path).await {
            Ok(f) => f,
            Err(e) => return failed(StatusCode::INTERNAL_SERVER_ERROR, e),
        },
    };
    stream_file_response(path, file, range, total, etag).await
}

fn failed(status: StatusCode, e: impl std::fmt::Display) -> Response {
    (status, Json(json!({"error": format!("stream-local-file: {e}")}))).into_response()
}

/// The file a request names. A container agent's message may name any path: in the agent's own pane it is found in
/// the agent's own folders and opened from there without following a link (`agent_media_files`), and what is served is
/// that open file. A pane with a `files:root` is served the file opened from that root without following a link, too.
/// Any other pane (or none) reads the path as asked.
async fn local_file_source(
    state: &AppState,
    block_id: Option<&str>,
    raw_path: &str,
) -> Result<(PathBuf, Option<std::fs::File>), Response> {
    if let Some(meta) = block_id.and_then(|b| super::agent_media_files::pane_meta(state, b)) {
        let asked = raw_path.to_string();
        return match tokio::task::spawn_blocking(move || super::agent_media_files::open(&meta, &asked)).await {
            Ok(Ok((file, found))) => Ok((found.file, Some(file))),
            Ok(Err(message)) => Err((StatusCode::FORBIDDEN, Json(json!({"error": message}))).into_response()),
            Err(e) => Err(failed(StatusCode::INTERNAL_SERVER_ERROR, e)),
        };
    }
    let Some(root) = block_id.and_then(|b| super::files_root::root_of(state, b)) else {
        return Ok((expand_home_dir_safe(raw_path), None));
    };
    let asked = raw_path.to_string();
    match tokio::task::spawn_blocking(move || super::files_root::open_confined(&root, &asked)).await {
        Ok(Ok((real, file))) => Ok((real, Some(file))),
        Ok(Err(message)) => Err((StatusCode::FORBIDDEN, Json(json!({"error": message}))).into_response()),
        Err(e) => Err(failed(StatusCode::INTERNAL_SERVER_ERROR, e)),
    }
}

/// A request's `Range`, resolved against the file's size.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum ByteRange {
    /// No usable range: serve the whole file (`200`).
    Full,
    /// Inclusive byte offsets, both within the file (`206`).
    Partial(u64, u64),
    /// A valid range that starts past the end (`416`).
    Unsatisfiable,
}

/// The refusal for a request that would read more than the cap.
fn too_much_at_once() -> Response {
    (
        StatusCode::PAYLOAD_TOO_LARGE,
        Json(json!({"error": "stream-local-file: more than 500 MB asked for at once; ask for a part of the file with a Range"})),
    )
        .into_response()
}

/// How many bytes answering `range` reads from a file of `total` bytes.
pub(super) fn bytes_asked(range: &ByteRange, total: u64) -> u64 {
    match range {
        ByteRange::Partial(start, end) => end - start + 1,
        ByteRange::Full => total,
        ByteRange::Unsatisfiable => 0,
    }
}

/// Parses a single `bytes=` range (`a-b`, `a-`, or the suffix form `-n`).
/// Anything this doesn't understand — another unit, several ranges, `b < a`,
/// junk — serves the whole file, which RFC 9110 §14.2 allows a server to do
/// for any `Range` it chooses to ignore.
pub(super) fn parse_byte_range(header: &str, total: u64) -> ByteRange {
    let Some(spec) = header.trim().strip_prefix("bytes=") else {
        return ByteRange::Full;
    };
    if spec.contains(',') {
        return ByteRange::Full;
    }
    let Some((a, b)) = spec.split_once('-') else {
        return ByteRange::Full;
    };
    let (a, b) = (a.trim(), b.trim());
    if a.is_empty() {
        let Ok(n) = b.parse::<u64>() else {
            return ByteRange::Full;
        };
        if n == 0 || total == 0 {
            return ByteRange::Unsatisfiable;
        }
        return ByteRange::Partial(total.saturating_sub(n), total - 1);
    }
    let Ok(start) = a.parse::<u64>() else {
        return ByteRange::Full;
    };
    let end = if b.is_empty() {
        None
    } else {
        match b.parse::<u64>() {
            Ok(e) if e >= start => Some(e),
            _ => return ByteRange::Full,
        }
    };
    if start >= total {
        return ByteRange::Unsatisfiable;
    }
    ByteRange::Partial(start, end.map_or(total - 1, |e| e.min(total - 1)))
}

#[cfg(test)]
mod mime_from_path_tests {
    use super::mime_from_path;
    use std::path::Path;

    #[test]
    fn the_common_media_types_are_named() {
        for (file, mime) in [
            ("clip.mkv", "video/x-matroska"),
            ("CLIP.MKV", "video/x-matroska"),
            ("clip.avi", "video/x-msvideo"),
            ("clip.ogv", "video/ogg"),
            ("clip.mpg", "video/mpeg"),
            ("clip.mpeg", "video/mpeg"),
            ("clip.m2ts", "video/mp2t"),
            ("clip.3gp", "video/3gpp"),
            ("clip.wmv", "video/x-ms-wmv"),
            ("song.weba", "audio/webm"),
            ("song.aiff", "audio/aiff"),
            ("song.mid", "audio/midi"),
            ("photo.tiff", "image/tiff"),
            ("photo.heic", "image/heic"),
            // What was already named stays.
            ("clip.mp4", "video/mp4"),
            ("clip.webm", "video/webm"),
            ("song.mp3", "audio/mpeg"),
        ] {
            assert_eq!(mime_from_path(Path::new(file)), mime, "{file}");
        }
    }

    #[test]
    fn a_typescript_file_is_not_taken_for_a_video() {
        assert_eq!(mime_from_path(Path::new("index.ts")), "application/octet-stream");
        assert_eq!(mime_from_path(Path::new("no-extension")), "application/octet-stream");
    }
}

#[cfg(test)]
mod stream_local_file_range_tests {
    use super::*;
    use axum::http::{header, HeaderMap, HeaderValue};

    // ── parse_byte_range ────────────────────────────────────────────────

    #[test]
    fn a_closed_range_is_partial() {
        assert_eq!(parse_byte_range("bytes=0-99", 1000), ByteRange::Partial(0, 99));
        assert_eq!(parse_byte_range("bytes=100-199", 1000), ByteRange::Partial(100, 199));
    }

    #[test]
    fn an_end_past_the_file_is_clamped() {
        assert_eq!(parse_byte_range("bytes=900-5000", 1000), ByteRange::Partial(900, 999));
    }

    #[test]
    fn an_open_range_runs_to_the_end() {
        assert_eq!(parse_byte_range("bytes=500-", 1000), ByteRange::Partial(500, 999));
    }

    #[test]
    fn a_suffix_range_is_the_last_n_bytes() {
        assert_eq!(parse_byte_range("bytes=-100", 1000), ByteRange::Partial(900, 999));
        assert_eq!(parse_byte_range("bytes=-5000", 1000), ByteRange::Partial(0, 999));
    }

    #[test]
    fn a_start_past_the_end_is_unsatisfiable() {
        assert_eq!(parse_byte_range("bytes=1000-", 1000), ByteRange::Unsatisfiable);
        assert_eq!(parse_byte_range("bytes=0-0", 0), ByteRange::Unsatisfiable);
        assert_eq!(parse_byte_range("bytes=-0", 1000), ByteRange::Unsatisfiable);
    }

    #[test]
    fn anything_else_serves_the_whole_file() {
        for h in ["bytes=5-2", "bytes=abc-", "items=0-1", "bytes=0-1,5-9", "bytes=-", ""] {
            assert_eq!(parse_byte_range(h, 1000), ByteRange::Full, "{h:?}");
        }
    }

    // ── the size cap ────────────────────────────────────────────────────

    /// The cap is on one request's bytes: a part of a file larger than the
    /// cap is served, the whole of it (or a part as large) is not.
    #[test]
    fn the_cap_counts_the_bytes_asked_for_not_the_file() {
        let big = STREAM_LOCAL_FILE_MAX_BYTES * 8;
        assert_eq!(bytes_asked(&parse_byte_range("bytes=0-65535", big), big), 65536);
        assert_eq!(bytes_asked(&parse_byte_range("bytes=-16", big), big), 16);
        assert!(bytes_asked(&ByteRange::Full, big) > STREAM_LOCAL_FILE_MAX_BYTES);
        assert!(bytes_asked(&parse_byte_range("bytes=0-", big), big) > STREAM_LOCAL_FILE_MAX_BYTES);
        assert_eq!(bytes_asked(&ByteRange::Unsatisfiable, big), 0);
        assert_eq!(bytes_asked(&ByteRange::Full, 10), 10);
    }

    // ── handler ─────────────────────────────────────────────────────────

    fn file_with(bytes: &[u8]) -> tempfile::NamedTempFile {
        let f = tempfile::Builder::new().suffix(".webm").tempfile().unwrap();
        std::fs::write(f.path(), bytes).unwrap();
        f
    }

    async fn get(path: &std::path::Path, range: Option<&str>) -> (StatusCode, HeaderMap, Vec<u8>) {
        let mut headers = HeaderMap::new();
        if let Some(r) = range {
            headers.insert(header::RANGE, HeaderValue::from_str(r).unwrap());
        }
        let params = LocalFileQueryParams { path: Some(path.to_string_lossy().into_owned()), block_id: None };
        let resp = handle_stream_local_file(State(crate::server::tests::test_state()), Query(params), headers).await;
        let status = resp.status();
        let hdrs = resp.headers().clone();
        let body = axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap().to_vec();
        (status, hdrs, body)
    }

    /// A re-request for a file that has not changed is `304` with no body, and the first answer carries the validator.
    #[tokio::test]
    async fn an_unchanged_file_is_revalidated_with_304() {
        let f = file_with(b"hello");
        let (status, hdrs, body) = get(f.path(), None).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body, b"hello");
        let etag = hdrs.get(header::ETAG).expect("ETag").to_str().unwrap().to_string();
        assert_eq!(hdrs.get(header::CACHE_CONTROL).unwrap(), FILE_CACHE_CONTROL);

        let mut headers = HeaderMap::new();
        headers.insert(header::IF_NONE_MATCH, HeaderValue::from_str(&etag).unwrap());
        let params = LocalFileQueryParams { path: Some(f.path().to_string_lossy().into_owned()), block_id: None };
        let resp = handle_stream_local_file(State(crate::server::tests::test_state()), Query(params), headers).await;
        assert_eq!(resp.status(), StatusCode::NOT_MODIFIED);
        assert_eq!(resp.headers().get(header::ETAG).unwrap(), etag.as_str());
        assert_eq!(axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap().len(), 0);
    }

    /// A pane confined to a folder is served the files inside it, and is refused any outside it.
    #[tokio::test]
    async fn a_confined_pane_is_served_only_files_inside_its_folder() {
        let top = tempfile::tempdir().unwrap();
        let (root, outside) = (top.path().join("ws"), top.path().join("private"));
        std::fs::create_dir_all(&root).unwrap();
        std::fs::create_dir_all(&outside).unwrap();
        std::fs::write(root.join("a.txt"), "inside").unwrap();
        std::fs::write(outside.join("b.txt"), "outside").unwrap();
        let state = crate::server::tests::test_state();
        let mut meta = crate::backend::obj::MetaMapType::default();
        meta.insert(crate::server::files_root::FILES_ROOT_META_KEY.into(), root.to_string_lossy().into_owned().into());
        let mut block = crate::backend::obj::Block { oid: "confined".into(), meta, ..Default::default() };
        state.mstore.insert(&mut block).unwrap();
        let ask = |file: std::path::PathBuf, block_id: Option<&str>| {
            let params = LocalFileQueryParams {
                path: Some(file.to_string_lossy().into_owned()),
                block_id: block_id.map(str::to_string),
            };
            handle_stream_local_file(State(state.clone()), Query(params), HeaderMap::new())
        };
        assert_eq!(ask(root.join("a.txt"), Some("confined")).await.status(), StatusCode::OK);
        assert_eq!(ask(outside.join("b.txt"), Some("confined")).await.status(), StatusCode::FORBIDDEN);
        assert_eq!(ask(outside.join("b.txt"), None).await.status(), StatusCode::OK);
    }

    /// The pane of a container agent whose workspace is `ws`, and one of a native agent: a message in the first
    /// is shown a file of the agent's own folders and nothing else; the second is served as before.
    #[tokio::test]
    async fn a_container_agents_message_is_served_only_files_of_its_own_folders() {
        let top = tempfile::tempdir().unwrap();
        let (ws, private) = (top.path().join("ws"), top.path().join("private"));
        std::fs::create_dir_all(ws.join("img")).unwrap();
        std::fs::create_dir_all(&private).unwrap();
        std::fs::write(ws.join("img").join("a.png"), "the agent's picture").unwrap();
        std::fs::write(private.join("photo.png"), "the person's photo").unwrap();
        let state = crate::server::tests::test_state();
        let pane = |oid: &str, mode: &str| {
            let mut meta = crate::backend::obj::MetaMapType::default();
            meta.insert("agentMode".into(), mode.into());
            meta.insert(crate::backend::blockcontroller::META_KEY_CMD_CWD.into(), ws.to_string_lossy().into_owned().into());
            let mut block = crate::backend::obj::Block { oid: oid.into(), meta, ..Default::default() };
            state.mstore.insert(&mut block).unwrap();
        };
        pane("container-pane", "container");
        pane("native-pane", "host");
        let ask = |path: String, block_id: Option<&str>, range: Option<&str>| {
            let params = LocalFileQueryParams { path: Some(path), block_id: block_id.map(str::to_string) };
            let mut headers = HeaderMap::new();
            if let Some(r) = range {
                headers.insert(header::RANGE, r.parse().unwrap());
            }
            handle_stream_local_file(State(state.clone()), Query(params), headers)
        };
        let body = |resp: Response| async move { String::from_utf8(axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap().to_vec()).unwrap() };
        let host = |p: &std::path::Path| p.to_string_lossy().into_owned();

        // The agent's own picture, as the container names it and as the shared folder is spelled on the host.
        for asked in ["/workspace/img/a.png".to_string(), host(&ws.join("img").join("a.png"))] {
            let resp = ask(asked.clone(), Some("container-pane"), None).await;
            assert_eq!(resp.status(), StatusCode::OK, "{asked}");
            assert_eq!(body(resp).await, "the agent's picture");
        }
        // A part of it: a video's poster and a seek read a range.
        let part = ask("/workspace/img/a.png".into(), Some("container-pane"), Some("bytes=4-8")).await;
        assert_eq!(part.status(), StatusCode::PARTIAL_CONTENT);
        assert_eq!(body(part).await, "agent");

        // The person's own file, by any spelling: refused with the reason, and nothing of the file is in the answer.
        for asked in [host(&private.join("photo.png")), "/workspace/../private/photo.png".to_string(), "~/photo.png".to_string(), "//host/share/photo.png".to_string(), "C:/Users/me/photo.png".to_string()] {
            let resp = ask(asked.clone(), Some("container-pane"), None).await;
            assert_eq!(resp.status(), StatusCode::FORBIDDEN, "{asked}");
            let text = body(resp).await;
            assert!(text.contains("isn't in a folder the agent shares") && !text.contains("the person's photo"), "{asked}: {text}");
        }

        // A pane that is not a container agent's is served as before, whatever the path.
        assert_eq!(ask(host(&private.join("photo.png")), Some("native-pane"), None).await.status(), StatusCode::OK);
        assert_eq!(ask(host(&private.join("photo.png")), None, None).await.status(), StatusCode::OK);
    }

    #[tokio::test]
    async fn no_range_serves_the_whole_file_and_advertises_ranges() {
        let f = file_with(b"0123456789");
        let (status, h, body) = get(f.path(), None).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body, b"0123456789");
        assert_eq!(h[header::ACCEPT_RANGES], "bytes");
        assert_eq!(h[header::CONTENT_LENGTH], "10");
    }

    #[tokio::test]
    async fn a_range_returns_206_with_just_those_bytes() {
        let f = file_with(b"0123456789");
        let (status, h, body) = get(f.path(), Some("bytes=2-5")).await;
        assert_eq!(status, StatusCode::PARTIAL_CONTENT);
        assert_eq!(body, b"2345");
        assert_eq!(h[header::CONTENT_RANGE], "bytes 2-5/10");
        assert_eq!(h[header::CONTENT_LENGTH], "4");
        assert_eq!(h[header::CONTENT_TYPE], "video/webm");
    }

    #[tokio::test]
    async fn an_unsatisfiable_range_is_416_with_the_size() {
        let f = file_with(b"0123456789");
        let (status, h, _) = get(f.path(), Some("bytes=50-")).await;
        assert_eq!(status, StatusCode::RANGE_NOT_SATISFIABLE);
        assert_eq!(h[header::CONTENT_RANGE], "bytes */10");
    }
}
