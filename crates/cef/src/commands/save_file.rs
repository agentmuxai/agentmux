// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A widget's Save: ask where, write the file once, say how it ended.
//!
//! The page's own save dialog (`showSaveFilePicker`) asks for lasting read and write access to the file, so
//! Chromium titles it "Warning: this site can see edits you make". The host asks with its ordinary Save As dialog
//! instead, writes the bytes itself and keeps nothing: no handle, no path. The answer is whether the file was
//! saved, so the page (and the widget) never learns where.
//!
//! It always asks: the setting that sends a browser pane's downloads straight to the Downloads folder
//! (`client::download_place`) is about downloads, and is not read here.
//!
//! The bytes come as the request's body, not as an `/ipc` argument: a widget may save 25 MB, and `/ipc` takes 2 MB.

use std::fs::{File, OpenOptions};
use std::io::{self, Seek, SeekFrom, Write};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use axum::body::to_bytes;
use axum::extract::{Query, Request, State};
use axum::http::StatusCode;
use axum::routing::post;
use axum::{Json, Router};
use serde_json::{json, Value};

use super::file_dialog::{can_ask, show_guarded, DialogSpec, Kind, Outcome};
use crate::client::save_answer::{ask_guarded, SaveAnswer};
use crate::client::{download_place, downloads};
use crate::ipc_forward::{access_for, forward_token, IpcAccess};
use crate::state::AppState;

const ROUTE: &str = "/save_file";

/// The most one save may hold: the widget bridge's own limit (`FILES_LIMIT_BYTES` in `widget-bridge.ts`).
const MAX_BYTES: usize = 25 * 1024 * 1024;

/// A Save As dialog of this route is open. One at a time: two would each ask about a file the person cannot tell
/// from the other's.
static ASKING: AtomicBool = AtomicBool::new(false);

struct OneDialog;

impl OneDialog {
    fn open() -> Option<Self> {
        // A refused caller gets none: dropping one frees the open dialog's place.
        if ASKING.swap(true, Ordering::AcqRel) {
            return None;
        }
        Some(Self)
    }
}

impl Drop for OneDialog {
    fn drop(&mut self) {
        ASKING.store(false, Ordering::Release);
    }
}

#[derive(serde::Deserialize)]
struct SaveQuery {
    /// The name the dialog suggests. A widget's text: only its file-name part is used.
    #[serde(default)]
    name: String,
    /// The label of the window the page is in, which the dialog belongs to.
    #[serde(default)]
    window: String,
}

/// What a second Save is told while the dialog is open. The dialog does not stay in front everywhere (see
/// [`owner_of`]), so it says where to look.
const ALREADY_OPEN: &str = "a Save dialog is already open, perhaps behind this window";

/// The window the dialog belongs to: with no owner it went behind the app's window at the next click in it, and Save
/// looked broken. None on macOS, whose panel sits above the app's windows, and on native Wayland, where the dialog's
/// process cannot name a window of ours.
#[cfg(target_os = "windows")]
fn owner_of(state: &AppState, label: &str) -> Option<isize> {
    state.window_hwnd(label)
}

#[cfg(target_os = "linux")]
fn owner_of(state: &Arc<AppState>, label: &str) -> Option<isize> {
    crate::ui_tasks::x11_window_id_blocking(state, label).and_then(|xid| isize::try_from(xid).ok())
}

#[cfg(target_os = "macos")]
fn owner_of(_state: &AppState, _label: &str) -> Option<isize> {
    None
}

pub fn register_routes(router: Router<Arc<AppState>>) -> Router<Arc<AppState>> {
    router.route(ROUTE, post(handle))
}

/// `{ ok: true, saved }`, or `{ ok: false, error }` in words that carry no path.
async fn handle(
    State(state): State<Arc<AppState>>,
    Query(query): Query<SaveQuery>,
    request: Request,
) -> (StatusCode, Json<Value>) {
    let refuse = |status: StatusCode, why: &str| (status, Json(json!({ "ok": false, "error": why })));
    let presented = request.headers().get("authorization").and_then(|v| v.to_str().ok()).and_then(|v| v.strip_prefix("Bearer "));
    // The page's token only, checked before the body is read.
    if access_for(presented, &state.ipc_token, forward_token()) != IpcAccess::Full {
        return refuse(StatusCode::UNAUTHORIZED, "unauthorized: missing or invalid bearer token");
    }
    let Ok(data) = to_bytes(request.into_body(), MAX_BYTES).await else {
        return refuse(StatusCode::PAYLOAD_TOO_LARGE, "a saved file is limited to 25 MB");
    };
    let data_dir = state.version_data_dir.lock().clone();
    let done = tokio::task::spawn_blocking(move || {
        let Some(_one) = OneDialog::open() else { return Err(ALREADY_OPEN.to_string()) };
        let owner = owner_of(&state, &query.window);
        ask_and_write(&query.name, &data, data_dir.as_deref(), owner)
    })
    .await
    .unwrap_or_else(|_| Err("the save stopped before it ended".to_string()));
    match done {
        Ok(saved) => (StatusCode::OK, Json(json!({ "ok": true, "saved": saved }))),
        Err(why) => refuse(StatusCode::OK, &why),
    }
}

/// Ask with the dialog, starting in the folder the last download was saved to, and write what was chosen.
fn ask_and_write(name: &str, data: &[u8], data_dir: Option<&str>, owner: Option<isize>) -> Result<bool, String> {
    download_place::load_last_dir_once(data_dir);
    let offered = downloads::default_save_path(name);
    let mut spec = DialogSpec::new(Kind::Save, "Save as").owner(owner);
    if let Some(name) = offered.file_name() {
        spec = spec.file_name(name.to_string_lossy());
    }
    if let Some(dir) = offered.parent().filter(|d| d.is_dir()) {
        spec = spec.dir(dir);
    }
    let answer = ask_guarded(can_ask(), || {
        let outcome = show_guarded(&spec);
        if let Outcome::Failed(why) = &outcome {
            tracing::warn!(target: "save-file", %why, "the Save As dialog failed");
        }
        outcome
    });
    finish(answer, data)
}

/// What the page is told: saved, turned away, or an error. Saved only once the bytes are in the file.
fn finish(answer: SaveAnswer, data: &[u8]) -> Result<bool, String> {
    match answer {
        SaveAnswer::Cancelled => Ok(false),
        SaveAnswer::Failed => Err("the Save dialog could not open".into()),
        SaveAnswer::Chosen(path) => match write_file(&path, data) {
            Ok(()) => {
                mark_from_a_page(&path);
                tracing::info!(target: "save-file", bytes = data.len(), "saved a file where the person chose");
                Ok(true)
            }
            Err(e) => {
                tracing::warn!(target: "save-file", bytes = data.len(), "the file could not be written: {e}");
                Err(format!("the file could not be written: {e}"))
            }
        },
    }
}

/// Write `data` to `path`, the one file the person chose. No temporary file beside it: on macOS the dialog's
/// answer opens that file only, and a second one in the folder could make the system ask about the folder.
///
/// A file that is replaced and does not fit the disk is left as it was: what goes past its old end is written
/// first, and only when that is on the disk is the old part overwritten. A new file that fails is removed.
fn write_file(path: &Path, data: &[u8]) -> io::Result<()> {
    let is_new = !path.exists();
    let mut file = OpenOptions::new().write(true).create(true).truncate(false).open(path)?;
    let written = write_over(&mut file, data);
    drop(file);
    if written.is_err() && is_new {
        let _ = std::fs::remove_file(path);
    }
    written
}

fn write_over(file: &mut File, data: &[u8]) -> io::Result<()> {
    let old_len = file.metadata()?.len();
    let kept = usize::try_from(old_len).unwrap_or(usize::MAX).min(data.len());
    if kept < data.len() {
        if let Err(e) = write_tail(file, old_len, &data[kept..]) {
            let _ = file.set_len(old_len);
            return Err(e);
        }
    }
    file.seek(SeekFrom::Start(0))?;
    file.write_all(&data[..kept])?;
    file.set_len(data.len() as u64)?;
    file.sync_all()
}

/// Write what goes past the file's old end, and see it onto the disk.
fn write_tail(file: &mut File, old_len: u64, tail: &[u8]) -> io::Result<()> {
    file.seek(SeekFrom::Start(old_len))?;
    file.write_all(tail)?;
    file.sync_all()
}

/// Mark the file as one that came from a page, as the browser marks what its own dialog saves: a program a widget
/// saved is then checked by the system before it runs. Best effort: not every disk can hold the mark.
#[cfg(target_os = "windows")]
fn mark_from_a_page(path: &Path) {
    let mut stream = path.as_os_str().to_owned();
    stream.push(":Zone.Identifier");
    if let Err(e) = std::fs::write(stream, "[ZoneTransfer]\r\nZoneId=3\r\n") {
        tracing::debug!(target: "save-file", "the saved file could not be marked: {e}");
    }
}

#[cfg(target_os = "macos")]
fn mark_from_a_page(path: &Path) {
    use std::os::unix::ffi::OsStrExt;
    let Ok(file) = std::ffi::CString::new(path.as_os_str().as_bytes()) else { return };
    let seconds = agentmux_common::time::now_ms_u64() / 1000;
    let mark = format!("0081;{seconds:x};AgentMux;");
    // SAFETY: both names are NUL-terminated, and `mark` is read for its own length.
    let set = unsafe {
        libc::setxattr(file.as_ptr(), c"com.apple.quarantine".as_ptr(), mark.as_ptr().cast(), mark.len(), 0, 0)
    };
    if set != 0 {
        tracing::debug!(target: "save-file", "the saved file could not be marked: {}", io::Error::last_os_error());
    }
}

#[cfg(not(any(target_os = "windows", target_os = "macos")))]
fn mark_from_a_page(_path: &Path) {}

#[cfg(test)]
#[path = "save_file_tests.rs"]
mod tests;
