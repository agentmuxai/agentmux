// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Wire types for the generic `fs.*` command family behind the Files pane
//! (view type `files`).
//!
//! Unlike the editor's file-tree commands (`editor.rs`, `editor_read.rs`),
//! these are named for what they do rather than for their first consumer, so
//! the editor tree can move onto them later without a second set of names.
//!
//! Every path the server sends back is in display form: on Windows the
//! `\\?\` verbatim prefix that `canonicalize` adds is stripped (and
//! `\\?\UNC\` turned back into `\\`), so the frontend never sees one.
//!
//! Spec: docs/specs/SPEC_FILE_BROWSER_PANE_2026_10_01.md §6.3, §7, §9.

use serde::{Deserialize, Serialize};

/// Request for `fs.list`.
///
/// The first page names the directory (`path`, which may start with `~`).
/// Later pages pass the `cursor` the previous page returned; `path` is then
/// only used to label an `expired` answer.
#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct FsListReq {
    pub path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub cursor: Option<String>,
    /// Entries per page. Default 1000, capped at 5000.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub limit: Option<u32>,
    /// An SSH connection to run this on (its helper, `fs_ops::remote`);
    /// absent, local, or WSL: this machine, as before.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub connection: Option<String>,
    /// The pane asking, whose window shows any ssh prompt for `connection`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub block_id: Option<String>,
}

/// One row of an `fs.list` page.
///
/// `size` and `mtime` are absent rather than zero when unknown, for the same
/// reason as `DirEntry`'s: `0` would read as a real empty file or a real epoch
/// timestamp. A directory never has a `size`.
#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct FsEntry {
    pub name: String,
    /// Follows symlinks: a link to a directory reads as a directory.
    pub is_dir: bool,
    /// The entry's own type, not followed. Windows junctions count as links.
    pub is_symlink: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional, type = "number")]
    pub size: Option<u64>,
    /// Unix millis.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional, type = "number")]
    pub mtime: Option<u64>,
    /// A dot-prefixed name, or (Windows) the hidden or system attribute.
    pub hidden: bool,
    /// The read-only permission/attribute. Always false for a folder on
    /// Windows, which ignores the attribute on folders.
    pub readonly: bool,
    /// Where a symlink points, as stored in the link (not resolved).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub link_target: Option<String>,
    /// Why this entry's details couldn't be read (a dangling link, a file
    /// that vanished mid-listing, access denied). The row is still listed;
    /// `size`/`mtime` are then absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub error: Option<String>,
}

/// Why a listing could not be produced.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
#[serde(rename_all = "snake_case")]
pub enum FsErrorKind {
    NotFound,
    PermissionDenied,
    /// macOS only: `EPERM` rather than `EACCES`, which is how a privacy
    /// (TCC) denial shows up. Spec §9.1.4 item 4.
    OsBlocked,
    NotADirectory,
    /// The `cursor` is unknown or its 30 s idle timeout passed. Re-list from
    /// the first page.
    Expired,
    Other,
}

#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct FsError {
    pub kind: FsErrorKind,
    /// A sentence fit to show the user.
    pub message: String,
}

/// Response for `fs.list`.
///
/// Failing to open the directory is not an RPC error: the answer is `Ok` with
/// no entries, no cursor, and `error` set, so the pane can show a distinct
/// state (spec §9: errors are per entry or per folder, never a failed pane).
#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct FsListResult {
    /// The canonical directory, in display form, on every page.
    pub path: String,
    /// Unsorted; the frontend sorts.
    pub entries: Vec<FsEntry>,
    /// Absent once the listing is complete.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub cursor: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub error: Option<FsError>,
}

/// Request for `fs.places`, which takes no argument.
///
/// A struct registered as `Option<Self>`, like `EditorRootsReq`: the stub
/// sends `{}` and a client that omits `data` sends `null`.
#[derive(Debug, Clone, Default, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct FsPlacesReq {}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
#[serde(rename_all = "snake_case")]
pub enum FsPlaceKind {
    Home,
    /// Desktop, Documents, Downloads, Pictures.
    Known,
    /// A drive letter (Windows) or a mount (Linux). None on macOS.
    Drive,
    /// An installed WSL distribution, at its root through `\\wsl.localhost`
    /// (Windows only).
    Wsl,
}

#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct FsPlace {
    /// Stable within one answer: `home`, `desktop`, `documents`,
    /// `downloads`, `pictures`, or `drive:<path>`.
    pub id: String,
    pub label: String,
    pub path: String,
    pub kind: FsPlaceKind,
}

/// Response for `fs.places`.
///
/// Known folders are listed by name only; the server never reads or stats
/// them, because on macOS that alone can raise a privacy prompt the user did
/// not ask for (spec §9.1.5).
#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct FsPlacesResult {
    pub home: String,
    /// The platform's path separator: `\` on Windows, `/` elsewhere.
    pub sep: String,
    pub places: Vec<FsPlace>,
}

/// Request for `fs.watch`.
#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct FsWatchReq {
    pub path: String,
    /// Scopes the `files:changed` event to `block:<block_id>`.
    pub block_id: String,
}

/// Response for `fs.watch`. Pass `watch_id` to `fs.unwatch`.
#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct FsWatchResult {
    pub watch_id: String,
}

/// Request for `fs.unwatch`. An unknown id is not an error.
#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct FsUnwatchReq {
    pub watch_id: String,
}

/// The empty answer of `fs.unwatch`, `fs.open`, `fs.reveal`, `fs.op.resolve`
/// and `fs.op.cancel`.
#[derive(Debug, Clone, Default, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct FsEmptyResult {}

/// The answer of `fs.agent_folder`.
#[derive(Debug, Clone, Default, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct FsAgentFolder {
    /// The path is in a folder a container agent can write. True while that can't be told.
    pub agent_folder: bool,
}

/// Request for `fs.link_file_check`: whether a file a message names is in its author's folders.
#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct FsLinkFileReq {
    /// The file as the message wrote it.
    pub path: String,
    /// The pane the message is shown in, which says who wrote it and whose folders the path may lead into.
    pub block_id: String,
}

/// The answer of `fs.link_file_check`. Nothing is read; no host path is ever named in `reason`.
#[derive(Debug, Clone, Default, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct FsLinkFileCheck {
    /// `found`, `missing`, `outside` (not in the author's folders) or `limited` (asked too often; ask again later).
    pub state: String,
    /// Why, when it is not `found`, in words the reader can be shown.
    pub reason: String,
    /// Where a host agent's file is, once resolved, for the window to open. Empty for any other answer, and for a
    /// container agent's file, which srv opens itself.
    pub resolved: String,
}

/// Request for `fs.rename`: a new name in the same folder.
#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct FsRenameReq {
    pub path: String,
    /// A plain name: no separators, not `.` or `..`, and on Windows none of
    /// the names or characters Windows refuses or silently alters.
    pub new_name: String,
    /// An SSH connection to run this on (its helper, `fs_ops::remote`);
    /// absent, local, or WSL: this machine, as before.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub connection: Option<String>,
    /// The pane asking, whose window shows any ssh prompt for `connection`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub block_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct FsRenameResult {
    pub new_path: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
#[serde(rename_all = "snake_case")]
pub enum FsCreateKind {
    File,
    Dir,
}

/// Request for `fs.create`: a new empty file or folder. Fails if the name is
/// taken.
#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct FsCreateReq {
    pub parent: String,
    pub name: String,
    pub kind: FsCreateKind,
    /// An SSH connection to run this on (its helper, `fs_ops::remote`);
    /// absent, local, or WSL: this machine, as before.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub connection: Option<String>,
    /// The pane asking, whose window shows any ssh prompt for `connection`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub block_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct FsCreateResult {
    pub path: String,
}

/// Request for `fs.trash`: move each path to the OS Trash / Recycle Bin.
#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct FsTrashReq {
    pub paths: Vec<String>,
    /// An SSH connection to run this on (its helper, `fs_ops::remote`);
    /// absent, local, or WSL: this machine, as before.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub connection: Option<String>,
    /// The pane asking, whose window shows any ssh prompt for `connection`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub block_id: Option<String>,
}

/// Request for `fs.restore`: put each path, trashed earlier, back where it
/// was. The paths are the ORIGINAL locations, as `fs.trash` was given them.
#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct FsRestoreReq {
    pub paths: Vec<String>,
    /// An SSH connection to run this on (its helper, `fs_ops::remote`);
    /// absent, local, or WSL: this machine, as before.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub connection: Option<String>,
    /// The pane asking, whose window shows any ssh prompt for `connection`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub block_id: Option<String>,
}

/// Request for `fs.delete`: PERMANENT removal. A symlink is unlinked, never
/// followed.
#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct FsDeleteReq {
    pub paths: Vec<String>,
    /// An SSH connection to run this on (its helper, `fs_ops::remote`);
    /// absent, local, or WSL: this machine, as before.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub connection: Option<String>,
    /// The pane asking, whose window shows any ssh prompt for `connection`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub block_id: Option<String>,
}

/// One path's outcome in a batch operation.
#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct FsOpResult {
    /// The path as the request named it.
    pub path: String,
    pub ok: bool,
    /// A sentence fit to show the user. Absent when `ok`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub error: Option<String>,
}

/// Response for `fs.trash`, `fs.restore` and `fs.delete`: one result per
/// requested path, in request order. One path failing never stops the rest.
#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct FsOpResults {
    pub results: Vec<FsOpResult>,
}

/// Request for `fs.open` (the OS default application) and `fs.reveal` (select
/// in the OS file manager).
#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct FsPathReq {
    pub path: String,
    /// The pane asking; a pane confined to a folder gets only paths inside it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub block_id: Option<String>,
    /// For `fs.open`: the person has been asked and said yes to opening a file a container agent can write.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub confirmed: Option<bool>,
    /// For `fs.open`: the person has been asked and said yes to a file that opening would run.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub run_confirmed: Option<bool>,
}

// ── Copy/move jobs (spec §7.1, §7.2) ─────────────────────────────────────

/// What a copy/move job does.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
#[serde(rename_all = "snake_case")]
pub enum FsOpKind {
    Copy,
    /// A rename on the same volume; copy, then delete the source, across
    /// volumes.
    Move,
}

/// Request for `fs.op.start`: copy or move `sources` into `dest_dir`.
///
/// Validated before the answer: the destination is a folder, every source
/// exists, no folder goes into itself, and nothing protected is touched.
/// The work then runs in the background and reports as `files:op` events.
#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct FsOpStartReq {
    pub kind: FsOpKind,
    pub sources: Vec<String>,
    pub dest_dir: String,
    /// Scopes the `files:op` events to `block:<block_id>`.
    pub block_id: String,
    /// The SSH connection `sources` are on; absent, local or WSL: this
    /// machine (`fs_ops::host_jobs`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub source_connection: Option<String>,
    /// The SSH connection `dest_dir` is on; absent, local or WSL: this
    /// machine.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub connection: Option<String>,
}

/// Response for `fs.op.start`. Events for the op may arrive before it.
#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct FsOpStartResult {
    pub op_id: String,
}

/// An answer to a conflict (spec §7.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
#[serde(rename_all = "snake_case")]
pub enum FsOpChoice {
    /// Overwrite what is there. A file over a file is written beside it and
    /// renamed over it, so the original survives a failure.
    Replace,
    /// Leave both where they are; the item is not copied or moved.
    Skip,
    /// Copy or move under the first free `name (2).ext`, `name (3).ext`…
    KeepBoth,
}

/// Request for `fs.op.resolve`: answer the conflict an op is waiting on.
#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct FsOpResolveReq {
    pub op_id: String,
    pub choice: FsOpChoice,
    /// Use the same answer for every later conflict of this op.
    pub apply_to_all: bool,
    /// The `question` of the conflict being answered.
    pub question: u32,
}

/// Request for `fs.op.cancel`. An unknown or finished op is not an error.
#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct FsOpCancelReq {
    pub op_id: String,
}

/// Request for `fs.op.running`: ops a window shows, to ask which still run.
#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct FsOpRunningReq {
    pub op_ids: Vec<String>,
}

/// Those of the asked ops that are queued or running. One that is not has ended, and its last event was sent.
#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct FsOpRunningResult {
    pub running: Vec<String>,
}

/// Where an op is. `done`, `failed` and `canceled` are final: no event
/// follows them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
#[serde(rename_all = "snake_case")]
pub enum FsOpEventState {
    /// Working, or queued behind other ops (then with no progress yet).
    Running,
    /// Waiting for `fs.op.resolve`; `conflict` says on what.
    Conflict,
    /// Finished. Items that failed are in `failures`.
    Done,
    /// The op as a whole couldn't run; `error` says why.
    Failed,
    Canceled,
}

/// The two sides of a conflict, for the Replace / Skip / Keep both prompt.
#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct FsOpConflict {
    pub source: String,
    pub dest: String,
    /// Each side's own type, not followed: a link to a folder is not a
    /// folder.
    pub source_is_dir: bool,
    pub dest_is_dir: bool,
    /// Files only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional, type = "number")]
    pub source_size: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional, type = "number")]
    pub dest_size: Option<u64>,
    /// Unix millis.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional, type = "number")]
    pub source_mtime: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional, type = "number")]
    pub dest_mtime: Option<u64>,
    /// Which of the op's questions this is; `fs.op.resolve` answers it by this number.
    pub question: u32,
}

/// Payload of the `files:op` event, scoped to `block:<block_id>`.
///
/// `running` events come at most every 100 ms; every other state is sent
/// as it happens. Counts cover files, links and folders alike; bytes count
/// file contents only.
#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct FsOpEvent {
    pub op_id: String,
    pub kind: FsOpKind,
    pub state: FsOpEventState,
    #[ts(type = "number")]
    pub done_items: u64,
    /// Zero until the sources have been measured.
    #[ts(type = "number")]
    pub total_items: u64,
    #[ts(type = "number")]
    pub done_bytes: u64,
    #[ts(type = "number")]
    pub total_bytes: u64,
    /// The source path being worked on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub current: Option<String>,
    /// Set in the `conflict` state.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub conflict: Option<FsOpConflict>,
    /// Set in the `failed` state, and on `canceled` when the op stopped by
    /// itself (an unanswered conflict). A sentence fit to show the user.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub error: Option<String>,
    /// Per-item failures, by source path, on a final event. Absent when
    /// none failed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub failures: Option<Vec<FsOpResult>>,
    /// Set once the op has written a file or folder anew where one side is over SSH, which carries no extended
    /// attributes. A rename keeps them. Absent until then, and for a job on this computer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub wrote_anew: Option<bool>,
}

// ── Git status (spec §12 Phase 2: git decorations) ───────────────────────

/// What git says about one entry of the listed folder. A folder takes the
/// most pressing state of anything inside it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
#[serde(rename_all = "snake_case")]
pub enum FsGitState {
    // Declared from least to most pressing: a folder shows its maximum.
    Ignored,
    Untracked,
    Added,
    Renamed,
    Deleted,
    Modified,
    Conflicted,
}

/// One entry of the listed folder that git has something to say about.
#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct FsGitEntry {
    /// The entry's name in the listed folder (a direct child).
    pub name: String,
    pub state: FsGitState,
}

/// Response for `fs.git_status`: the repository the folder is in, if any,
/// and the state of each of its direct children that isn't clean.
#[derive(Debug, Clone, Default, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct FsGitStatus {
    /// False when the folder isn't in a repository (or git isn't installed).
    pub in_repo: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub branch: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional, type = "number")]
    pub ahead: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional, type = "number")]
    pub behind: Option<u64>,
    pub entries: Vec<FsGitEntry>,
    /// Changed (not ignored) paths under this folder, at any depth.
    #[ts(type = "number")]
    pub changes: u64,
    /// Set when git ran but failed or timed out; the pane shows no markers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub error: Option<String>,
}
