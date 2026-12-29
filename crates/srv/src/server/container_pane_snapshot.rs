// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! `pane.open` from a container agent: a read-only snapshot of a file in its workspace.
//!
//! The pane is drawn by a window on the host, and a window reads whatever host path its pane is given, as the user. A
//! container agent's `/workspace` is a folder of the host the agent can change while a window reads it, so handing the
//! window a path in it would let a link swapped in later show the user's own files in a pane the agent asked for.
//! So the window is never given a path in the workspace: srv reads the file out of it without following a link,
//! keeps a read-only copy in a folder of its own, and opens the pane on the copy. The pane's title says what it is
//! (the container path and the time), the answer tells the agent to open it again to refresh, and the copy goes
//! when its pane closes (and any left over, when srv starts).
//!
//! The views that show no path (sysinfo, help, tower) open as they are. A terminal runs on the host, another machine
//! is reached as the user and a browser has its own tool; each is refused with the way on. A folder can't be a snapshot:
//! it opens as a Files pane confined to it (`files_root.rs`), which lists and navigates and changes nothing.

use std::path::{Path, PathBuf};

use crate::backend::rpc_types::CommandPaneOpenData;

/// The editor reads no more than this itself.
const EDITOR_LIMIT: u64 = 10_000_000;
/// A picture or recording to look at.
const MEDIA_LIMIT: u64 = 50_000_000;
/// Snapshots on disk at once.
const MAX_SNAPSHOTS: usize = 40;
/// Names the pane a snapshot's folder belongs to.
const MARKER: &str = ".block";

/// A snapshot taken for a pane that is about to open.
#[derive(Debug)]
pub(crate) struct Snapshot {
    dir: PathBuf,
    /// What it is a snapshot of: the file's path in the container.
    pub of: String,
    /// When it was taken (local time, `HH:MM`).
    pub taken: String,
}

impl Snapshot {
    /// What the agent is told.
    pub fn note(&self) -> String {
        format!(
            "This is a read-only snapshot of {} taken at {}. It does not change when the file does: open it again to refresh it.",
            self.of, self.taken
        )
    }

    /// What its pane is called.
    fn title(&self) -> String {
        format!("{} (read-only snapshot, {})", self.of, self.taken)
    }

    /// The pane opened: note which one it is, so closing it takes the copy with it.
    pub fn opened(&self, block_id: &str) {
        if let Err(e) = std::fs::write(self.dir.join(MARKER), block_id) {
            tracing::warn!(error = %e, "[container-snapshot] couldn't note the pane; the copy goes when srv next starts");
        }
    }

    /// The pane didn't open: the copy goes.
    pub fn discard(&self) {
        remove_snapshot(&self.dir);
    }
}

/// Removes a snapshot's folder. Its copy is read-only, which Windows won't delete until that is cleared.
fn remove_snapshot(dir: &Path) {
    if let Ok(files) = std::fs::read_dir(dir.join("copy")) {
        for f in files.flatten() {
            let _ = crate::backend::fs_ops::platform::remove_file_force(&f.path());
        }
    }
    let _ = std::fs::remove_dir_all(dir);
}

/// Where the copies are kept.
pub(crate) fn root() -> Option<PathBuf> {
    agentmux_common::DataPaths::from_env().map(|p| p.data_dir.join("container-snapshots"))
}

/// A read-only copy of `file`, which lies in the folder `within` (both resolved), in a folder of its own under
/// `root`: at most `limit` bytes. `of` is what its pane calls it. Returns the copy's path.
fn take(root: Option<&Path>, within: &Path, file: &Path, of: String, limit: u64) -> Result<(PathBuf, Snapshot), String> {
    let root = root.ok_or("srv has no folder to keep snapshots in")?;
    let dir = root.join(uuid::Uuid::new_v4().to_string());
    {
        // Counting the folders and making this one is a single step, so requests at once can't pass the count together.
        static RESERVING: std::sync::Mutex<()> = std::sync::Mutex::new(());
        let _reserving = RESERVING.lock().unwrap_or_else(|e| e.into_inner());
        if std::fs::read_dir(root).map(|d| d.count()).unwrap_or(0) >= MAX_SNAPSHOTS {
            return Err(format!("there are {MAX_SNAPSHOTS} snapshots open already: close some of those panes first"));
        }
        std::fs::create_dir_all(&dir).map_err(|e| format!("srv can't keep a snapshot: {e}"))?;
    }
    // The copy is in a folder of its own, so a workspace file named like the marker can't take its place.
    let copy = crate::backend::workspace_copy::copy_file(within, file, &dir.join("copy"), limit).inspect_err(|_| remove_snapshot(&dir))?;
    let taken = crate::backend::person_zone::format(agentmux_common::time::now_ms(), "%H:%M").unwrap_or_default();
    Ok((copy, Snapshot { dir, of, taken }))
}

/// A file of a container agent's folder for a pane the person asked for: `cmd` is turned to open a read-only
/// copy of `file`, which lies in the folder `within` (both resolved), kept under `root`. `of` is what the pane
/// calls it. The person may open a picture or a recording this way, so the larger limit holds.
pub(crate) fn for_person(cmd: &mut CommandPaneOpenData, root: Option<&Path>, within: &Path, file: &Path, of: String) -> Result<Snapshot, String> {
    let (copy, snapshot) = take(root, within, file, of, MEDIA_LIMIT)?;
    cmd.file = Some(copy.to_string_lossy().into_owned());
    cmd.title = Some(snapshot.title());
    Ok(snapshot)
}

/// Check a container agent's `pane.open` and, for a file, take its snapshot under `root`. Returns the request to open, with
/// nothing the caller set beyond the checked fields, and the snapshot if there is one.
pub(crate) fn prepare(workspace: &Path, root: Option<&Path>, req: CommandPaneOpenData) -> Result<(CommandPaneOpenData, Option<Snapshot>), String> {
    let limit = match req.view.as_str() {
        // OpenMedia reaches srv as an editor pane that follows its folder.
        "editor" if req.follow_folder == Some(true) => MEDIA_LIMIT,
        "editor" => EDITOR_LIMIT,
        "media" => MEDIA_LIMIT,
        "sysinfo" | "help" | "tower" | "move-in" => 0,
        "term" => return Err("a terminal pane runs on the host, so a container agent can't open one. Use your own shell in the container, or ask a native agent or your leader.".into()),
        "browser" => return Err("use the Browser tool to open a page: it opens a browser pane in the agent's own Incognito jar.".into()),
        v if v.starts_with("ext:") => return Err("a widget opens from the user's widget bar once they approve it; the Widget tool's open isn't available to a container agent yet.".into()),
        "files" => return folder_pane(workspace, req),
        other => return Err(format!("INVALID_VIEW: a container agent can open editor, media, sysinfo, help, tower and move-in panes, not '{other}'")),
    };
    if req.connection.as_deref().map(str::trim).is_some_and(|c| !c.is_empty() && c != "local") {
        return Err("a pane on another machine reaches it as the user, so a container agent can't open one.".into());
    }
    // Only these fields survive: where the pane goes, how it looks, and the file, which becomes the copy.
    let mut open = CommandPaneOpenData {
        view: req.view.clone(),
        title: req.title.clone(),
        split_direction: req.split_direction.clone(),
        split_reference_block_id: req.split_reference_block_id.clone(),
        focus: req.focus,
        line: req.line,
        offset: req.offset,
        page: req.page,
        tree_expanded: req.tree_expanded,
        follow_folder: (req.view == "media" || req.follow_folder == Some(true)).then_some(true),
        ..Default::default()
    };
    if limit == 0 {
        return Ok((open, None));
    }
    let raw = req.file.as_deref().map(str::trim).filter(|f| !f.is_empty()).ok_or_else(|| format!("MISSING_ARG: view={} requires 'file'", req.view))?;
    let real = super::container_workspace::inside(workspace, raw)?;
    let real = PathBuf::from(real);
    let workspace_real = crate::server::browser_uploads::canonical(workspace).map_err(|e| format!("the agent's workspace can't be read: {e}"))?;
    let of = container_path(&workspace_real, &real).ok_or_else(|| format!("{raw} is outside this agent's workspace"))?;
    let (copy, snapshot) = take(root, &workspace_real, &real, of, limit)?;
    open.file = Some(copy.to_string_lossy().into_owned());
    open.title = Some(snapshot.title());
    Ok((open, Some(snapshot)))
}

/// A folder of the agent's workspace as a Files pane confined to it: the pane is given the folder's canonical host
/// path and carries it as `files:root`, which srv checks, resolved again, on every listing the pane asks for.
fn folder_pane(workspace: &Path, req: CommandPaneOpenData) -> Result<(CommandPaneOpenData, Option<Snapshot>), String> {
    if req.connection.as_deref().map(str::trim).is_some_and(|c| !c.is_empty() && c != "local") {
        return Err("a pane on another machine reaches it as the user, so a container agent can't open one.".into());
    }
    let raw = req.file.as_deref().map(str::trim).filter(|f| !f.is_empty()).ok_or("MISSING_ARG: view=files requires 'file' (the folder)")?;
    let real = PathBuf::from(super::container_workspace::inside(workspace, raw)?);
    if !real.is_dir() {
        return Err(format!("{raw} is not a folder. To show a file, open it with view=editor or media: a read-only snapshot of it is shown."));
    }
    let workspace_real = crate::server::browser_uploads::canonical(workspace).map_err(|e| format!("the agent's workspace can't be read: {e}"))?;
    let of = container_path(&workspace_real, &real).ok_or_else(|| format!("{raw} is outside this agent's workspace"))?;
    // The supplied meta is used as it is, so it holds everything the pane needs; the agent's own fields do not survive.
    let open = CommandPaneOpenData {
        view: "files".into(),
        title: req.title.clone(),
        split_direction: req.split_direction.clone(),
        split_reference_block_id: req.split_reference_block_id.clone(),
        focus: req.focus,
        meta: Some(super::files_root::confined_meta(&real, &of)),
        ..Default::default()
    };
    Ok((open, None))
}

/// `real` as the container names it: `/workspace/...`.
fn container_path(workspace: &Path, real: &Path) -> Option<String> {
    let rel = real.strip_prefix(workspace).ok()?;
    let parts: Vec<String> = rel.components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect();
    Some(if parts.is_empty() { "/workspace".to_string() } else { format!("/workspace/{}", parts.join("/")) })
}

/// For a container agent's `pane.open`: [`prepare`] under srv's snapshot folder.
pub(crate) fn open_for(
    state: &crate::server::AppState,
    block_id: &str,
    req: CommandPaneOpenData,
) -> Result<(CommandPaneOpenData, Option<Snapshot>), String> {
    let workspace = super::container_workspace::workspace_of(state, block_id).ok_or("this container agent has no workspace folder to open files from")?;
    // The rebuilt request keeps only a fixed list of fields; the floating-pane request, already checked, is carried over.
    let asked = req.clone();
    let (mut open, snapshot) = prepare(&workspace, root().as_deref(), req)?;
    crate::server::app_api::floater_place::carry_over(&asked, &mut open);
    Ok((open, snapshot))
}

/// The snapshot kept for `block_id`'s pane goes with it. One not yet noted to a pane is a pane still opening: left alone.
pub(crate) fn forget(block_id: &str) {
    if let Some(root) = root() {
        remove_where(&root, |noted| noted == Some(block_id));
    }
}

/// Removes every snapshot under `root` whose pane `gone` says is gone, given the pane it was noted to (none: not noted).
fn remove_where(root: &Path, gone: impl Fn(Option<&str>) -> bool) {
    let Ok(entries) = std::fs::read_dir(root) else { return };
    for entry in entries.flatten() {
        let noted = std::fs::read_to_string(entry.path().join(MARKER)).ok().map(|b| b.trim().to_string()).filter(|b| !b.is_empty());
        if gone(noted.as_deref()) {
            remove_snapshot(&entry.path());
        }
    }
}

/// When srv starts, nothing is opening: copies whose pane is no longer there, or was never noted, are removed.
pub(crate) fn sweep(pane_exists: impl Fn(&str) -> bool) {
    if let Some(root) = root() {
        remove_where(&root, |noted| noted.is_none_or(|b| !pane_exists(b)));
    }
}

/// Removes a snapshot when its pane (or the tab or workspace holding it) is deleted.
pub(crate) fn spawn_sweeper(mut events: tokio::sync::broadcast::Receiver<agentmux_common::ipc::Event>) {
    use agentmux_common::ipc::Event;
    tokio::spawn(async move {
        loop {
            match events.recv().await {
                Ok(Event::BlockDeleted { block_id, .. }) => forget(&block_id),
                Ok(Event::TabDeleted { block_ids, .. } | Event::WorkspaceDeleted { block_ids, .. }) => block_ids.iter().for_each(|b| forget(b)),
                Ok(_) => {}
                Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {}
                Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn setup() -> (tempfile::TempDir, PathBuf, PathBuf) {
        let tmp = tempfile::tempdir().unwrap();
        let ws = tmp.path().join("ws");
        std::fs::create_dir_all(ws.join("docs")).unwrap();
        std::fs::write(ws.join("docs/notes.md"), "# notes").unwrap();
        std::fs::write(tmp.path().join("secret.txt"), "outside").unwrap();
        let root = tmp.path().join("snaps");
        (tmp, ws, root)
    }

    fn open(view: &str, file: Option<&str>) -> CommandPaneOpenData {
        CommandPaneOpenData { view: view.into(), file: file.map(str::to_string), ..Default::default() }
    }

    #[test]
    fn a_file_opens_as_a_read_only_copy_that_says_what_it_is() {
        let (_tmp, ws, root) = setup();
        for given in ["/workspace/docs/notes.md", "docs/notes.md"] {
            let (open, snap) = prepare(&ws, Some(&root), CommandPaneOpenData { follow_folder: Some(false), ..self::open("editor", Some(given)) }).unwrap();
            let snap = snap.expect("a snapshot");
            let copy = PathBuf::from(open.file.clone().unwrap());
            assert!(copy.starts_with(&root) && !copy.starts_with(&ws), "the pane is given the copy, never the workspace");
            assert_eq!(std::fs::read_to_string(&copy).unwrap(), "# notes");
            assert!(std::fs::metadata(&copy).unwrap().permissions().readonly());
            assert_eq!(snap.of, "/workspace/docs/notes.md");
            let title = open.title.unwrap();
            assert!(title.starts_with("/workspace/docs/notes.md (read-only snapshot, ") && !title.contains(root.to_str().unwrap()), "{title}");
            assert!(snap.note().contains("open it again to refresh"));
        }
    }

    #[test]
    fn a_file_named_like_the_marker_cannot_take_its_place() {
        let (_tmp, ws, root) = setup();
        std::fs::write(ws.join(MARKER), "payload").unwrap();
        let (open, snap) = prepare(&ws, Some(&root), open("editor", Some(MARKER))).unwrap();
        let snap = snap.unwrap();
        snap.opened("pane-x");
        let copy = PathBuf::from(open.file.unwrap());
        assert_eq!(std::fs::read_to_string(&copy).unwrap(), "payload");
        assert_eq!(std::fs::read_to_string(copy.parent().unwrap().parent().unwrap().join(MARKER)).unwrap(), "pane-x");
        remove_where(&root, |noted| noted == Some("pane-x"));
        assert!(!copy.exists(), "closing its pane takes it");
    }

    #[test]
    fn only_the_checked_fields_survive_and_a_path_outside_is_refused() {
        let (tmp, ws, root) = setup();
        let mut req = open("media", Some("docs/notes.md"));
        req.url = Some("http://x".into());
        req.cwd = Some("/".into());
        req.meta = Some(Default::default());
        req.connection = Some("local".into());
        req.viewer = Some("text".into());
        let (out, _) = prepare(&ws, Some(&root), req).unwrap();
        assert!(out.url.is_none() && out.cwd.is_none() && out.meta.is_none() && out.connection.is_none() && out.viewer.is_none());
        let outside = tmp.path().join("secret.txt");
        for given in ["../secret.txt".to_string(), "/etc/passwd".to_string(), outside.to_string_lossy().into_owned()] {
            assert!(prepare(&ws, Some(&root), open("editor", Some(&given))).is_err(), "{given}");
        }
        let mut ssh = open("editor", Some("docs/notes.md"));
        ssh.connection = Some("user@host".into());
        assert!(prepare(&ws, Some(&root), ssh).unwrap_err().contains("another machine"));
    }

    #[test]
    fn the_views_that_cannot_be_snapshots_say_why() {
        let (_tmp, ws, root) = setup();
        for view in ["sysinfo", "help", "tower", "move-in"] {
            let (_, snap) = prepare(&ws, Some(&root), open(view, None)).unwrap();
            assert!(snap.is_none(), "{view} shows no file");
        }
        assert!(prepare(&ws, Some(&root), open("term", None)).unwrap_err().contains("runs on the host"));
        assert!(prepare(&ws, Some(&root), open("browser", None)).unwrap_err().contains("Browser tool"));
        // A folder opens as a Files pane confined to it, never as a path the agent can aim elsewhere.
        assert!(prepare(&ws, Some(&root), open("launcher", None)).unwrap_err().contains("INVALID_VIEW"));
        assert!(prepare(&ws, Some(&root), open("editor", None)).unwrap_err().contains("MISSING_ARG"));
    }

    #[test]
    fn a_big_file_and_too_many_snapshots_are_refused_and_leave_nothing_behind() {
        let (_tmp, ws, root) = setup();
        std::fs::write(ws.join("big.md"), vec![b'x'; (EDITOR_LIMIT + 1) as usize]).unwrap();
        assert!(prepare(&ws, Some(&root), open("editor", Some("big.md"))).unwrap_err().contains("a snapshot can be"));
        assert_eq!(std::fs::read_dir(&root).map(|d| d.count()).unwrap_or(0), 0, "a refused file leaves no folder");
        std::fs::create_dir_all(&root).unwrap();
        for i in 0..MAX_SNAPSHOTS {
            std::fs::create_dir_all(root.join(format!("s{i}"))).unwrap();
        }
        assert!(prepare(&ws, Some(&root), open("editor", Some("docs/notes.md"))).unwrap_err().contains("close some of those panes"));
    }

    #[test]
    fn requests_at_once_cannot_take_more_than_the_snapshots_left() {
        let (_tmp, ws, root) = setup();
        std::fs::create_dir_all(&root).unwrap();
        for i in 0..MAX_SNAPSHOTS - 2 {
            std::fs::create_dir_all(root.join(format!("s{i}"))).unwrap();
        }
        let taken = std::thread::scope(|scope| {
            let tries: Vec<_> = (0..12).map(|_| scope.spawn(|| prepare(&ws, Some(&root), open("editor", Some("docs/notes.md"))).is_ok())).collect();
            tries.into_iter().map(|t| t.join().unwrap()).filter(|ok| *ok).count()
        });
        assert_eq!(taken, 2, "two were left");
        assert_eq!(std::fs::read_dir(&root).unwrap().count(), MAX_SNAPSHOTS);
    }

    #[test]
    fn a_recording_is_held_to_the_media_limit_however_the_tool_names_the_view() {
        let (_tmp, ws, root) = setup();
        std::fs::write(ws.join("take.webm"), vec![b'x'; (EDITOR_LIMIT + 1) as usize]).unwrap();
        // OpenEditor and OpenMedia both reach srv as an editor pane; OpenMedia also follows its folder.
        assert!(prepare(&ws, Some(&root), open("editor", Some("take.webm"))).is_err());
        let media = CommandPaneOpenData { follow_folder: Some(true), ..open("editor", Some("take.webm")) };
        let (checked, snap) = prepare(&ws, Some(&root), media).unwrap();
        assert_eq!(checked.follow_folder, Some(true));
        snap.unwrap().discard();
        assert!(prepare(&ws, Some(&root), open("media", Some("take.webm"))).is_ok());
    }

    #[test]
    fn a_copy_goes_with_its_pane_and_the_unclaimed_go_at_start() {
        let (_tmp, ws, root) = setup();
        let take = |note: Option<&str>| {
            let (open, snap) = prepare(&ws, Some(&root), open("editor", Some("docs/notes.md"))).unwrap();
            let snap = snap.unwrap();
            if let Some(block) = note {
                snap.opened(block);
            }
            PathBuf::from(open.file.unwrap()).parent().unwrap().parent().unwrap().to_path_buf()
        };
        let (kept, closed, opening) = (take(Some("pane-a")), take(Some("pane-b")), take(None));
        remove_where(&root, |noted| noted == Some("pane-b"));
        assert!(kept.exists() && !closed.exists(), "closing a pane takes only its copy");
        assert!(opening.exists(), "a copy whose pane is still opening is left alone");
        // At start nothing is opening: a copy no pane claimed goes, and so does one whose pane is gone.
        let (live, dead) = (take(Some("live")), take(Some("dead")));
        remove_where(&root, |noted| noted.is_none_or(|b| b != "live"));
        assert!(live.exists() && !dead.exists() && !kept.exists() && !opening.exists());
    }

    /// The route itself: a container token reaches the snapshot path (a terminal is refused with why), the instance key
    /// is not touched by it.
    #[tokio::test]
    async fn the_route_holds_a_container_token_to_snapshots_and_leaves_the_instance_key_alone() {
        use axum::body::Body;
        use axum::http::{Request, StatusCode};
        use tower::ServiceExt;
        let state = crate::server::tests::test_state();
        let tmp = tempfile::tempdir().unwrap();
        let mut meta = crate::backend::obj::MetaMapType::new();
        meta.insert("cmd:cwd".to_string(), serde_json::json!(tmp.path().to_string_lossy()));
        let mut block = crate::backend::obj::Block { oid: uuid::Uuid::new_v4().to_string(), meta, ..Default::default() };
        state.mstore.insert(&mut block).unwrap();
        let token = crate::backend::container::credential::token_for_block(&block.oid, Some("agent-tok"));
        let app = crate::server::build_router(state);
        let call = |key: String, body: &'static str| {
            let app = app.clone();
            async move {
                let req = Request::builder()
                    .method("POST")
                    .uri("/api/v1/pane/open")
                    .header("X-AuthKey", key)
                    .header("Content-Type", "application/json")
                    .body(Body::from(body))
                    .unwrap();
                let resp = app.oneshot(req).await.unwrap();
                let status = resp.status();
                let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap();
                (status, String::from_utf8_lossy(&bytes).into_owned())
            }
        };
        let (status, body) = call(token.clone(), r#"{"view":"term"}"#).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
        assert!(body.contains("runs on the host"), "{body}");
        let (status, body) = call(token, r#"{"view":"editor","file":"/etc/passwd"}"#).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
        assert!(body.contains("outside this agent's workspace") || body.contains("no such file"), "{body}");
        let (status, body) = call("test-secret-key".to_string(), r#"{"view":"term"}"#).await;
        assert_ne!(status, StatusCode::FORBIDDEN, "the instance key is not confined: {body}");
    }
    #[test]
    fn a_folder_opens_as_a_files_pane_confined_to_it() {
        let (_tmp, ws, root) = setup();
        let want = crate::server::browser_uploads::canonical(&ws.join("docs")).unwrap().to_string_lossy().into_owned();
        for given in ["/workspace/docs", "docs"] {
            let mut req = open("files", Some(given));
            req.cwd = Some("/".into());
            req.url = Some("http://x".into());
            let mut agents_meta = crate::backend::obj::MetaMapType::new();
            agents_meta.insert("files:root".into(), "/".into());
            req.meta = Some(agents_meta);
            let (out, snap) = prepare(&ws, Some(&root), req).unwrap();
            assert!(snap.is_none(), "a folder is not copied");
            assert!(out.file.is_none() && out.cwd.is_none() && out.url.is_none(), "nothing of the agent's survives but where the pane goes");
            let meta = out.meta.expect("the pane's own meta");
            assert_eq!(meta["view"], "files");
            assert_eq!(meta["files:path"], want.as_str());
            assert_eq!(meta["files:root"], want.as_str(), "the root is the checked folder, not what the agent put in meta");
            assert!(meta["frame:title"].as_str().unwrap().starts_with("/workspace/docs (read-only"));
        }
        let (whole, _) = prepare(&ws, Some(&root), open("files", Some("/workspace"))).unwrap();
        let ws_real = crate::server::browser_uploads::canonical(&ws).unwrap().to_string_lossy().into_owned();
        assert_eq!(whole.meta.unwrap()["files:root"], ws_real.as_str());
    }

    #[test]
    fn a_folder_pane_is_refused_for_a_file_outside_the_workspace_or_another_machine() {
        let (tmp, ws, root) = setup();
        assert!(prepare(&ws, Some(&root), open("files", Some("docs/notes.md"))).unwrap_err().contains("not a folder"));
        assert!(prepare(&ws, Some(&root), open("files", None)).unwrap_err().contains("MISSING_ARG"));
        let outside = tmp.path().to_string_lossy().into_owned();
        for given in ["..".to_string(), "/etc".to_string(), outside] {
            // "/etc" is no folder on every system: refused either way, as outside or as missing.
            assert!(prepare(&ws, Some(&root), open("files", Some(&given))).is_err(), "{given}");
        }
        let mut ssh = open("files", Some("docs"));
        ssh.connection = Some("user@host".into());
        assert!(prepare(&ws, Some(&root), ssh).unwrap_err().contains("another machine"));
    }

    /// A link in the workspace that leads out is not a folder of it.
    #[test]
    fn a_link_out_of_the_workspace_is_not_opened_as_its_folder() {
        let (tmp, ws, root) = setup();
        let outside = tmp.path().join("private");
        std::fs::create_dir_all(&outside).unwrap();
        let link = ws.join("leads-out");
        #[cfg(unix)]
        let made = std::os::unix::fs::symlink(&outside, &link).is_ok();
        #[cfg(windows)]
        let made = std::os::windows::fs::symlink_dir(&outside, &link).is_ok();
        if made {
            assert!(prepare(&ws, Some(&root), open("files", Some("leads-out"))).unwrap_err().contains("outside"));
        }
    }
}
