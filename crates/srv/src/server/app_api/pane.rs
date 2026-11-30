use super::*;
use super::pane_open_steps as steps;
use agentmux_common::AUTH_KEY_HEADER;

pub fn register(engine: &Arc<WshRpcEngine>, state: &AppState) {
    register_pane_open(engine, state);
    register_pane_move_tab(engine, state);
    register_pane_move_tabs(engine, state);
    register_pane_tab_edits(engine, state);
    register_pane_float_placed(engine);
}

/// `pane.floatplaced`: the window an agent's floating open went to says where it put the pane, which the
/// open is waiting for (`floater_place`).
fn register_pane_float_placed(engine: &Arc<WshRpcEngine>) {
    engine.register_typed("pane.floatplaced", move |cmd: crate::backend::rpc_types::CommandPaneFloatPlacedData, _ctx| async move {
        // The answer to `measurepanes` (`Pane layout`'s docked sizes) comes back the same way.
        if let Some(sizes) = cmd.sizes {
            return Ok(crate::backend::rpc_types::PaneFloatPlacedResult { delivered: crate::server::pane_measure::answered(&cmd.request_id, sizes) });
        }
        let answer = match (cmd.placed, cmd.error) {
            (Some(placed), _) => Ok(placed),
            (None, why) => Err(why.unwrap_or_else(|| "the window gave no reason".to_string())),
        };
        Ok(crate::backend::rpc_types::PaneFloatPlacedResult { delivered: super::floater_place::answered(&cmd.request_id, answer) })
    });
}

fn register_pane_open(engine: &Arc<WshRpcEngine>, state: &AppState) {
    let state = state.clone();
    engine.register_typed(COMMAND_PANE_OPEN, move |mut cmd: CommandPaneOpenData, ctx| {
        let state = state.clone();
        async move {
            if ctx.operator_proven_now() {
                super::pane_open_tab::window_open_names_a_tab(&cmd)?;
            }
            if let Some(meta) = cmd.meta.as_mut() {
                crate::server::browser_owner::strip_srv_only_keys(meta);
                // A browser tab's jar: checked here, where new tabs arrive.
                crate::server::browser_identity::check_new_tab(&state, meta)?;
                // An agent browses as a named profile only if the user lets it.
                if !ctx.agent_id.is_empty() {
                    let owner = crate::server::browser_identity::profile_owner(&state, &ctx.agent_id);
                    crate::server::browser_identity::check_agent_may_use(meta, &owner)?;
                }
            }
            open_pane(&state, cmd).await
        }
    });
}

/// SPEC_PANE_TAB_DRAG_AND_DROP_2026_09_19.md §4.1, Phase 3.
fn register_pane_move_tab(engine: &Arc<WshRpcEngine>, state: &AppState) {
    let state = state.clone();
    engine.register_typed(COMMAND_PANE_MOVE_TAB, move |cmd: CommandPaneMoveTabData, _ctx| {
        let state = state.clone();
        async move { super::move_tab(&state, cmd).await }
    });
}

/// SPEC_PANE_TAB_MULTI_SELECT_MOVE_AND_COLLAPSED_EXPAND_2026_10_24.md §5.
fn register_pane_move_tabs(engine: &Arc<WshRpcEngine>, state: &AppState) {
    let state = state.clone();
    engine.register_typed(COMMAND_PANE_MOVE_TABS, move |cmd: CommandPaneMoveTabsData, _ctx| {
        let state = state.clone();
        async move { super::move_tabs(&state, cmd).await }
    });
}

/// SPEC_PANE_TABS_REDUCER_COMMANDS_2026_09_18.md §3.3: a tab switch and a tab
/// close, as reducer commands the frontend sends beside its own local edit.
fn register_pane_tab_edits(engine: &Arc<WshRpcEngine>, state: &AppState) {
    let st = state.clone();
    engine.register_typed(COMMAND_PANE_ACTIVATE_TAB, move |cmd: CommandPaneTabData, _ctx| {
        let state = st.clone();
        async move { activate_tab(&state, cmd).await }
    });
    let st = state.clone();
    engine.register_typed(COMMAND_PANE_REMOVE_TAB, move |cmd: CommandPaneTabData, _ctx| {
        let state = st.clone();
        async move { remove_tab(&state, cmd).await }
    });
}

/// Floating-pane branch of `open_pane`. The block already exists in
/// `source_tab_id`'s blockids (created by the caller, with no layout node).
/// This moves it into a fresh floating workspace via the `tear_off_block`
/// saga, sets up the new tab's layout, broadcasts the new MuxObjs, and asks
/// the source window's frontend to materialize the chromeless floating OS
/// window via the host `open_floating_pane_window` command (srv cannot open
/// windows itself). See docs/specs/SPEC_OPENEDITOR_FLOATING_AND_COLLAPSED_TREE_2026_06_16.md.
pub(super) async fn open_pane_floating(
    state: &AppState,
    mstore: &Store,
    event_bus: &crate::backend::eventbus::EventBus,
    cmd: &CommandPaneOpenData,
    source_tab_id: String,
    meta: MetaMapType,
) -> Result<PaneOpenResult, String> {
    let view = cmd.view.clone();
    let open_already = floaters_under_the_cap(state, cmd).await?;

    // Source workspace from the reducer's canonical tab→workspace map.
    let source_ws_id = {
        let s = state.srv_state.lock().await;
        s.tabs
            .get(&source_tab_id)
            .map(|t| t.workspace_id.clone())
            .ok_or_else(|| format!("pane.open: floating: tab {source_tab_id} not in reducer state"))?
    };

    let block_id = create_floater_block(state, mstore, &source_tab_id, &meta).await?;
    let (new_ws_id, new_tab_id) = tear_off_into_floater(state, &block_id, &source_tab_id, &source_ws_id).await?;

    // Make the moved block the new tab's single root node so it renders.
    if let Err(e) =
        crate::server::service::setup_torn_off_block_layout(state, &new_tab_id, &block_id).await
    {
        tracing::warn!(
            new_tab = %new_tab_id,
            "pane.open: floating: layout setup failed: {e} (block moved but layout malformed)"
        );
    }
    broadcast_new_floater(mstore, event_bus, &new_ws_id, &new_tab_id, &block_id);

    // Ask the source window's frontend to open the floating OS window — scoped
    // to that window (mirrors the window-scoped `userinput` event) so exactly
    // one window acts. The frontend handler calls the host
    // `open_floating_pane_window` command.
    if let Some(agent) = cmd.opener.as_deref() {
        crate::server::browser_sessions::note_opened(state, &block_id, agent, cmd);
    }
    let mut result = PaneOpenResult::docked(block_id.clone(), new_tab_id, view, true);
    announce_floater(state, &source_ws_id, &new_ws_id, cmd, &mut result, open_already.len()).await;
    Ok(result)
}

/// An agent has at most `MAX_FLOATERS` floating panes open: checked before anything is made. Returns the ones
/// it has open now.
async fn floaters_under_the_cap(state: &AppState, cmd: &CommandPaneOpenData) -> Result<Vec<String>, String> {
    let open_already = match cmd.opener.as_deref() {
        Some(agent) => super::floater_place::live_floaters(state, agent).await,
        None => Vec::new(),
    };
    if open_already.len() >= super::floater_place::MAX_FLOATERS {
        return Err(super::floater_place::limit_text(&open_already));
    }
    Ok(open_already)
}

/// Create the block through the reducer (NOT wcore-direct) so it lands in
/// `state.blocks` — the `tear_off_block` saga's pre-condition checks the
/// reducer-canonical block map. The `BlockCreated` event also carries the
/// meta, which `persist_subscriber::apply_block_created` writes into the
/// mstore Block so the editor renders with its file + tree state. We skip
/// layout placement, so the block never renders docked before the saga
/// moves it into the floating workspace (no flash).
async fn create_floater_block(state: &AppState, mstore: &Store, source_tab_id: &str, meta: &MetaMapType) -> Result<String, String> {
    use agentmux_common::ipc::{Command, Event};
    let meta_val = serde_json::to_value(meta)
        .map_err(|e| format!("pane.open: floating: meta serialize: {e}"))?;
    let create_events = crate::server::service::dispatch_to_reducer(
        state,
        Command::CreateBlock {
            tab_id: source_tab_id.to_string(),
            meta: meta_val,
        },
    )
    .await;
    if let Some(msg) = create_events.iter().find_map(|e| match e {
        Event::Error { message, .. } => Some(message.clone()),
        _ => None,
    }) {
        return Err(format!("pane.open: floating: CreateBlock: {msg}"));
    }
    let block_id = create_events
        .iter()
        .find_map(|e| match e {
            Event::BlockCreated { block_id, .. } => Some(block_id.clone()),
            _ => None,
        })
        .ok_or_else(|| "pane.open: floating: CreateBlock emitted no BlockCreated".to_string())?;
    for ev in &create_events {
        if let Err(e) = crate::persist_subscriber::apply_event_to_mstore(ev, mstore) {
            tracing::warn!("pane.open: floating: CreateBlock mstore apply failed: {e}");
        }
    }
    crate::server::service::publish_events(state, &create_events);
    Ok(block_id)
}

/// Tear the block off into a fresh floating workspace + tab (reuses the
/// exact saga the drag tear-off uses: CreateWorkspace → CreateTab → MoveBlock).
/// Returns the new workspace's and tab's ids.
async fn tear_off_into_floater(state: &AppState, block_id: &str, source_tab_id: &str, source_ws_id: &str) -> Result<(String, String), String> {
    let saga_val = crate::sagas::tear_off_block::run(
        state,
        block_id.to_string(),
        source_tab_id.to_string(),
        source_ws_id.to_string(),
    )
    .await?;
    let id_of = |key: &str| saga_val.get(key).and_then(|v| v.as_str()).unwrap_or_default().to_string();
    let (new_ws_id, new_tab_id) = (id_of("new_workspace_id"), id_of("new_tab_id"));
    if new_ws_id.is_empty() || new_tab_id.is_empty() {
        return Err("pane.open: floating: tear_off_block returned empty ids".to_string());
    }
    Ok((new_ws_id, new_tab_id))
}

/// Broadcast the new workspace + layout + tab + block so any frontend syncs
/// its MuxObj cache (mirrors the docked path + the tear-off DnD handler).
fn broadcast_new_floater(mstore: &Store, event_bus: &crate::backend::eventbus::EventBus, new_ws_id: &str, new_tab_id: &str, block_id: &str) {
    let mut updates: Vec<obj::MuxObjUpdate> = Vec::new();
    if let Ok(ws) = mstore.must_get::<Workspace>(new_ws_id) {
        updates.push(obj::MuxObjUpdate {
            updatetype: "update".into(),
            otype: "workspace".into(),
            oid: new_ws_id.to_string(),
            obj: Some(obj::mux_obj_to_value(&ws)),
        });
    }
    if let Ok(t) = mstore.must_get::<Tab>(new_tab_id) {
        if let Ok(layout) = mstore.must_get::<obj::LayoutState>(&t.layoutstate) {
            updates.push(obj::MuxObjUpdate {
                updatetype: "update".into(),
                otype: "layout".into(),
                oid: t.layoutstate.clone(),
                obj: Some(obj::mux_obj_to_value(&layout)),
            });
        }
        updates.push(obj::MuxObjUpdate {
            updatetype: "update".into(),
            otype: "tab".into(),
            oid: new_tab_id.to_string(),
            obj: Some(obj::mux_obj_to_value(&t)),
        });
    }
    if let Ok(b) = mstore.must_get::<Block>(block_id) {
        updates.push(obj::MuxObjUpdate {
            updatetype: "update".into(),
            otype: "block".into(),
            oid: block_id.to_string(),
            obj: Some(obj::mux_obj_to_value(&b)),
        });
    }
    // One batched frame so the renderer applies all of them in a single
    // reactive flush — see EventBus::broadcast_mux_obj_updates.
    event_bus.broadcast_mux_obj_updates(&updates);
}

/// Tell the source window to open the floater. For an agent's open the event carries what it asked for, and
/// the open waits for the window to say where the pane went (`placed`), or says `queued` when it does not
/// answer in time.
pub(crate) async fn announce_floater(
    state: &AppState,
    source_ws_id: &str,
    new_ws_id: &str,
    cmd: &CommandPaneOpenData,
    result: &mut PaneOpenResult,
    already_open: usize,
) {
    let window_id = {
        let s = state.srv_state.lock().await;
        s.windows.iter().find(|(_, w)| w.workspace_id == source_ws_id).map(|(id, _)| id.clone())
    };
    let Some(win) = window_id else {
        tracing::warn!(source_ws = %source_ws_id, "pane.open: floating: no window mapped to source workspace — floater not opened");
        return;
    };
    let (place, waiting) = match cmd.opener {
        Some(_) => {
            let id = uuid::Uuid::new_v4().to_string();
            let max_share = cmd.floater_max_share;
            // Registered before the window is told, so an answer cannot beat the waiter.
            let rx = super::floater_place::expect(&id);
            (Some(super::floater_place::place_for(cmd, id.clone(), already_open, max_share)), Some((id, rx)))
        }
        None => (None, None),
    };
    let open = crate::backend::mps_events::OpenFloatingPaneEvent { block_id: result.block_id.clone(), workspace_id: new_ws_id.to_string(), place };
    state.broker.publish_event::<crate::backend::mps_events::OpenFloatingPane>(&open, vec![win], 0);
    let Some((id, rx)) = waiting else { return };
    match tokio::time::timeout(super::floater_place::WAIT, rx).await {
        Ok(Ok(Ok(placed))) => result.placed = Some(placed),
        Ok(Ok(Err(why))) => tracing::warn!(block = %result.block_id, "pane.open: floating: the window could not open it: {why}"),
        _ => {
            super::floater_place::forget(&id);
            result.queued = true;
        }
    }
}

/// The title the opener gave the pane. A browser pane also records the address it was opened at, so it keeps
/// the title only while it stays on that site (frontend/app/view/browser/given-title.ts).
fn add_title(meta: &mut MetaMapType, cmd: &CommandPaneOpenData) {
    let Some(title) = cmd.title.as_deref().filter(|s| !s.is_empty()) else { return };
    meta.insert("frame:title".to_string(), json!(title));
    if let Some(url) = cmd.url.as_deref().filter(|s| !s.is_empty()).filter(|_| cmd.view == "browser") {
        meta.insert("frame:title_url".to_string(), json!(url));
    }
}

/// The `file` an editor or media pane opens, refused when the request names none.
fn required_file<'a>(cmd: &'a CommandPaneOpenData, view: &str) -> Result<&'a str, String> {
    cmd.file.as_deref().filter(|s| !s.is_empty()).ok_or_else(|| format!("MISSING_ARG: view={view} requires 'file'"))
}

/// The Editor: the file, then what only an explicit caller value writes. Tree state: without one the Editor decides
/// (collapsed for a pane opened on a file, which this always is).
fn editor_meta(meta: &mut MetaMapType, cmd: &CommandPaneOpenData) -> Result<(), String> {
    let file = required_file(cmd, "editor")?;
    meta.insert("view".to_string(), json!("editor"));
    meta.insert("file".to_string(), json!(file));
    if let Some(expanded) = cmd.tree_expanded {
        meta.insert("editor:tree_expanded".to_string(), json!(expanded));
    }
    let at = OpenAt::of(cmd);
    if let Some(line) = at.line {
        meta.insert("editor:line".to_string(), json!(line));
    }
    if let Some(offset) = at.offset {
        meta.insert(META_OFFSET.to_string(), json!(offset));
    }
    if let Some(page) = at.page {
        meta.insert(META_PAGE.to_string(), json!(page));
    }
    if cmd.follow_folder == Some(true) {
        meta.insert(META_FOLLOW_FOLDER.to_string(), json!(true));
    }
    if let Some(viewer) = requested_viewer(cmd)? {
        meta.insert(META_VIEWER.to_string(), json!(viewer));
    }
    Ok(())
}

/// The Files pane. The folder comes from `file`, else `cwd`, else home; `select` becomes a one-shot `files:select`
/// the view applies after its first listing and then clears. SPEC_FILE_BROWSER_PANE_2026_10_01.md §6.2, §8.1.
fn files_meta(meta: &mut MetaMapType, cmd: &CommandPaneOpenData) -> Result<(), String> {
    let path = cmd
        .file
        .as_deref()
        .filter(|s| !s.is_empty())
        .or_else(|| cmd.cwd.as_deref().filter(|s| !s.is_empty()))
        .map(str::to_string)
        .or_else(|| dirs::home_dir().map(|h| h.to_string_lossy().into_owned()))
        .ok_or_else(|| "MISSING_ARG: view=files requires 'file' (no home directory to default to)".to_string())?;
    meta.insert("view".to_string(), json!("files"));
    meta.insert("files:path".to_string(), json!(path));
    if let Some(select) = cmd.select.as_ref().filter(|s| !s.is_empty()) {
        meta.insert("files:select".to_string(), json!(select));
    }
    Ok(())
}

/// The connection the pane works on, for the views that have one; media reads this computer's files only.
fn add_connection(meta: &mut MetaMapType, cmd: &CommandPaneOpenData) -> Result<(), String> {
    let Some(conn) = cmd.connection.as_deref().map(str::trim).filter(|c| !c.is_empty() && *c != "local") else { return Ok(()) };
    match cmd.view.as_str() {
        "editor" | "term" | "files" => {
            meta.insert("connection".to_string(), json!(conn));
        }
        "media" if crate::backend::fs_ops::remote::ssh_connection(Some(conn)).is_some() => {
            return Err(format!("INVALID_ARG: media files on {conn} can't be shown yet"));
        }
        _ => {}
    }
    Ok(())
}

/// Build the metadata map for a pane.open request, validating required args.
pub(crate) fn build_pane_meta(cmd: &CommandPaneOpenData) -> Result<MetaMapType, String> {
    let mut meta = MetaMapType::new();

    match cmd.view.as_str() {
        "editor" => editor_meta(&mut meta, cmd)?,
        "term" => {
            meta.insert("view".to_string(), json!("term"));
            meta.insert("controller".to_string(), json!("shell"));
            if let Some(cwd) = cmd.cwd.as_deref().filter(|s| !s.is_empty()) {
                meta.insert("cmd:cwd".to_string(), json!(cwd));
            }
        }
        "browser" => {
            let url = cmd.url.as_deref().filter(|s| !s.is_empty())
                .ok_or_else(|| "MISSING_ARG: view=browser requires 'url'".to_string())?;
            meta.insert("view".to_string(), json!("browser"));
            meta.insert("url".to_string(), json!(url));
        }
        // Tower, the read-only task manager. Opening one is harmless: its data
        // goes only to the window (`tower.*` refuses agents).
        "sysinfo" | "help" | "tower" => {
            meta.insert("view".to_string(), json!(cmd.view));
        }
        // The Media pane is folded into the Editor: a media request opens an
        // Editor whose tab follows newer files in the folder, as Media did.
        // SPEC_EDITOR_REVAMP_UNIFIED_VIEWERS_2026_10_15.md §4.11.
        "media" => {
            let file = required_file(cmd, "media")?;
            meta.insert("view".to_string(), json!("editor"));
            meta.insert("file".to_string(), json!(file));
            meta.insert(META_FOLLOW_FOLDER.to_string(), json!(true));
        }
        "files" => files_meta(&mut meta, cmd)?,
        other => {
            return Err(format!(
                "INVALID_VIEW: unsupported view '{other}' (expected editor/term/browser/sysinfo/help/media/files/tower)"
            ));
        }
    }

    add_title(&mut meta, cmd);
    add_connection(&mut meta, cmd)?;
    Ok(meta)
}

/// Block-meta key carrying an ARRAY of files the reused pane should open —
/// the sole delivery path (see below for why an earlier version's second,
/// "live MPS event" path was removed). Drained (all entries, in order)
/// reactively by `EditorViewModel`'s `createEffect` over its own block meta,
/// then cleared immediately after — covers both "not yet mounted when this
/// was written" and "already mounted, reacts as soon as the write lands"
/// uniformly through the same MuxObj sync path the pane already depends on
/// for everything else.
///
/// **Array, not a single scalar** (codex P1 on PR #2404): if 2+ `OpenEditor`
/// reuse calls arrive before the target pane ever mounts, a single-value key
/// would have each call overwrite the last, silently losing every request
/// but the final one. Appending to an array and draining all of them at
/// once fixes that.
///
/// **Sole delivery path — no separate live MPS event** (codex P1 on PR
/// #2404, found twice): an earlier version ALSO fired a direct MPS event
/// (`persist: 0`) alongside this meta write, for immediate delivery when the
/// pane was already mounted. First finding: the frontend's live handler
/// didn't clear its own entry from this array, so it could be reprocessed
/// on a later, unrelated remount. Second, deeper finding after fixing that:
/// the MPS event is a direct WS push and arrives essentially synchronously,
/// while THIS meta write only reaches the frontend's `blockAtom` after an
/// async MuxObj DB-refetch — so the live handler's own dequeue attempt
/// could run and read stale data (this exact write not yet reflected)
/// before it landed, no-op, and strand the entry anyway. Removing the
/// separate live path entirely (rather than patching a second-order race in
/// its own race-fix) leaves one delivery mechanism and one reactive
/// consumer — nothing to race. Trades a small amount of latency for the
/// already-mounted case (a real MuxObj round-trip instead of a direct
/// push) for not being racy.
///
/// **Superseded relying on MPS `persist > 0` for durability** (codex P1 on
/// PR #2404, earliest finding on this function): a just-created Editor
/// block may not have finished mounting its `EditorViewModel` by the time a
/// second back-to-back `OpenEditor` call reuses it. `persist: N` closes that
/// race but opens a *worse* one: `Broker::unsubscribe_all` clears a route's
/// replay marker on disconnect (`crates/srv-core/src/backend/mps.rs`),
/// so any later, unrelated reconnect would replay the *entire* persisted
/// history again — reopening files the user has since closed. The broker
/// has no ack/consume concept, so nothing marks a persisted event "already
/// delivered." Block meta does have exactly that shape (write once, drain
/// once, clear after reading) — reusing it avoids inventing new broker
/// machinery.
const META_PENDING_OPEN_FILES: &str = "editor:pending_open_files";

/// Block-meta key: the Editor's initial `file` opens following newer files
/// in its folder (an image or video tab). An entry of
/// `editor:pending_open_files` says the same per file, as
/// `{"path": ..., "follow_folder": true}`.
const META_FOLLOW_FOLDER: &str = "editor:follow_folder";

/// Block-meta key: the viewer the Editor's initial `file` opens in (pane.open's
/// `viewer`, so `muxsh edit` shows any file as text). An entry of
/// `editor:pending_open_files` says the same per file, as
/// `{"path": ..., "viewer": "text"}`.
const META_VIEWER: &str = "editor:viewer";

/// Block-meta keys: where a new Editor pane's initial `file` opens, once: the hex viewer's byte offset and the PDF
/// viewer's page (`editor:line`, the text viewer's, is `open-at-line.ts`'s). An entry of `editor:pending_open_files`
/// says the same per file, as `{"path": ..., "line": ..., "offset": ..., "page": ...}`.
const META_OFFSET: &str = "editor:offset";
const META_PAGE: &str = "editor:page";

/// The viewers the Editor opens a file in (frontend `VIEWER_IDS`).
const VIEWERS: [&str; 7] = ["text", "large", "image", "media", "pdf", "hex", "info"];

/// pane.open's `viewer`, checked against the Editor's viewers.
pub(crate) fn requested_viewer(cmd: &CommandPaneOpenData) -> Result<Option<&'static str>, String> {
    let Some(asked) = cmd.viewer.as_deref() else { return Ok(None) };
    let viewer = VIEWERS.iter().find(|v| **v == asked).ok_or_else(|| {
        format!("INVALID_ARG: viewer {asked:?} isn't one the editor opens a file in (one of {})", VIEWERS.join(", "))
    })?;
    // The other viewers read this computer's files; a file on an SSH host reaches the Editor as text only.
    let on_host = cmd.connection.as_deref().map(str::trim).is_some_and(|c| !c.is_empty() && c != "local" && crate::backend::fs_ops::remote::ssh_connection(Some(c)).is_some());
    if on_host && *viewer != "text" {
        return Err(format!("INVALID_ARG: viewer {asked:?} can't show a file on an SSH host yet; only \"text\" opens there"));
    }
    Ok(Some(*viewer))
}

/// Where in the file pane.open asks to land: a text line, a hex byte offset, a PDF page. Each is read by its own viewer
/// and ignored by the others; a line or page of 0 counts as absent.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct OpenAt {
    pub line: Option<u32>,
    pub offset: Option<u64>,
    pub page: Option<u32>,
}

impl OpenAt {
    pub(crate) fn of(cmd: &CommandPaneOpenData) -> Self {
        Self { line: cmd.line.filter(|&n| n > 0), offset: cmd.offset, page: cmd.page.filter(|&n| n > 0) }
    }

    fn is_empty(&self) -> bool {
        *self == Self::default()
    }
}

/// An `editor:pending_open_files` entry: the path, or `{path, ...}` with how
/// it opens.
fn pending_open_entry(file: &str, follow_folder: bool, viewer: Option<&str>, at: OpenAt) -> serde_json::Value {
    if !follow_folder && viewer.is_none() && at.is_empty() {
        return json!(file);
    }
    let mut entry = serde_json::Map::new();
    entry.insert("path".into(), json!(file));
    if follow_folder {
        entry.insert("follow_folder".into(), json!(true));
    }
    if let Some(viewer) = viewer {
        entry.insert("viewer".into(), json!(viewer));
    }
    if let Some(line) = at.line {
        entry.insert("line".into(), json!(line));
    }
    if let Some(offset) = at.offset {
        entry.insert("offset".into(), json!(offset));
    }
    if let Some(page) = at.page {
        entry.insert("page".into(), json!(page));
    }
    serde_json::Value::Object(entry)
}

/// If the calling agent (identified by its own block id, `caller_block_id`)
/// already has an Editor pane open in its own tab, push `file` into that
/// pane as a new tab instead of creating another Editor pane. Returns
/// `Ok(None)` when there's no existing Editor pane to reuse (or the caller's
/// tab can't be resolved) — the normal create-new-block path handles that
/// case unchanged.
///
/// **Known, accepted limitation: does not apply layout focus.** An earlier
/// version of this function resolved the reused block's layout leaf id and
/// dispatched `Command::SetFocusedNode` — reagent (PR #2404) confirmed the
/// leaf-id resolution itself was correct, then found a deeper problem:
/// the frontend's `onBackendUpdate` (`frontend/layout/lib/layoutPersistence.ts`)
/// only re-derives `focusedNodeId` at initial model construction or via a
/// `pendingBackendActions`-driven tree action — a bare `focusednodeid`
/// MuxObj push to an ALREADY-MOUNTED `LayoutModel` (confirmed by reading
/// the function directly: no branch reads `muxObj.focusednodeid` outside
/// those two triggers) is silently never applied to the live `treeState`.
/// Making that work would mean changing `onBackendUpdate`'s reactivity —
/// shared code this file's own comments show has deliberately been kept
/// narrow/non-reactive before (see the dangling-leaf-prune history right
/// above it) — a real, separate piece of work, not a one-line fix. Shipping
/// a backend dispatch that compiles and passes a reducer-internal test but
/// has no visible frontend effect would be worse than not attempting it: it
/// would look done without being done. The reused pane's new tab still
/// becomes its *own* active tab via `openFile()`; only the cross-pane
/// layout-focus indicator is unaffected, same as before this feature
/// existed.
pub(super) async fn maybe_reuse_editor_pane(
    state: &AppState,
    caller_block_id: Option<&str>,
    target_block_id: Option<&str>,
    file: &str,
    connection: &str,
    follow_folder: bool,
    viewer: Option<&str>,
    at: OpenAt,
) -> Result<Option<PaneOpenResult>, String> {
    let mstore = &state.mstore;
    // A named Editor is in its own tab; otherwise the caller's tab is searched.
    let Some(tab_of) = target_block_id.or(caller_block_id) else { return Ok(None) };
    let tab_id = match super::resolve_tab_id_for_block(mstore, tab_of) {
        Ok(id) => id,
        Err(_) if target_block_id.is_some() => {
            return Err(format!("INVALID_ARG: {tab_of} is not a pane in any tab; target_id takes a block_id from layout"))
        }
        Err(_) => return Ok(None), // caller's own block isn't in any known tab — fall through
    };

    // Only an editor on the file's own connection: one on a host reads and
    // saves there, so a local file pushed into it would be read there.
    let found = match target_block_id {
        Some(target) => super::editor_block_named(mstore, &tab_id, target, connection)?,
        None => match super::find_editor_block(mstore, &tab_id, connection, caller_block_id)? {
            Some(found) => found,
            None => return Ok(None),
        },
    };
    tracing::info!(block_id = %found.block.oid, tab_id = %tab_id, why = found.why, "pane.open: chose the Editor pane for the file");
    let (existing, needs_activation) = (found.block, found.needs_activation);
    // A background tab of a pane stack isn't mounted, so it would never take the file: bring it to
    // the front first, the way a click on its tab does.
    if needs_activation {
        if let Err(e) = super::activate_tab(
            state,
            crate::backend::rpc_types::CommandPaneTabData { block_id: existing.oid.clone(), action_id: None },
        )
        .await
        {
            tracing::warn!(block_id = %existing.oid, "pane.open: reuse: couldn't bring the editor tab to the front: {e}");
        }
    }

    // Durable delivery path: append to any already-pending queue (read then
    // write — a small race window under truly concurrent reuse calls is
    // accepted, matching this codebase's general best-effort meta-patch
    // posture elsewhere) so a not-yet-mounted (or remounting)
    // EditorViewModel drains every pending file once at construction, then
    // clears the queue — see META_PENDING_OPEN_FILES's doc comment for why
    // this replaces relying on MPS persist/replay for correctness.
    // Entries are paths, or `{path, follow_folder, viewer}` for a media or
    // text open.
    let mut pending: Vec<serde_json::Value> = existing
        .meta
        .get(META_PENDING_OPEN_FILES)
        .and_then(|v| v.as_array())
        .map(|arr| arr.iter().filter(|v| v.is_string() || v.is_object()).cloned().collect())
        .unwrap_or_default();
    pending.push(pending_open_entry(file, follow_folder, viewer, at));

    let meta_events = crate::server::service::dispatch_to_reducer(
        state,
        agentmux_common::ipc::Command::UpdateBlockMeta {
            block_id: existing.oid.clone(),
            meta_patch: json!({ META_PENDING_OPEN_FILES: pending }),
        },
    )
    .await;
    for ev in &meta_events {
        if let Err(e) = crate::persist_subscriber::apply_event_to_mstore(ev, mstore) {
            tracing::warn!("pane.open: reuse: UpdateBlockMeta mstore apply failed: {e}");
        }
    }
    crate::server::service::publish_events(state, &meta_events);

    tracing::info!(
        block_id = %existing.oid,
        tab_id = %tab_id,
        "pane.open: reused existing editor pane instead of creating a new one"
    );

    Ok(Some(PaneOpenResult::docked(existing.oid, tab_id, "editor".to_string(), false)))
}

/// Translate `split_direction` + `split_reference_block_id` into a placement:
/// a split of the reference block's pane, or the first free slot when either
/// is missing. A direction ending in `:half` (`down:half`) gives the new pane exactly half of the
/// reference pane's space; without it the new pane takes the layout's default size.
pub(crate) fn resolve_placement(
    direction: Option<&str>,
    reference: Option<&str>,
    focused: bool,
) -> crate::server::service::layout_intents::Placement {
    use crate::server::service::layout_intents::Placement;
    use agentmux_common::SplitPosition::{After, Before};
    let Some(reference) = reference.filter(|s| !s.is_empty()) else {
        return Placement::Append { focused };
    };
    let (direction, half) = match direction.and_then(|d| d.strip_suffix(":half")) {
        Some(base) => (Some(base), true),
        None => (direction, false),
    };
    let (horizontal, position) = match direction {
        Some("right") => (true, After),
        Some("left") => (true, Before),
        Some("down") | Some("below") => (false, After),
        Some("up") | Some("above") => (false, Before),
        _ => return Placement::Append { focused },
    };
    Placement::Split { target_block_id: reference.to_string(), horizontal, position, size_fraction: half.then_some(0.5), focused }
}

/// `POST /api/v1/agent/pane/close` — backs the `ClosePane` MCP tool.
/// See docs/specs/SPEC_AGENT_PANE_LIFECYCLE_CONTROL_2026_09_10.md.
///
/// Identity is always verified first via the same `verified_block_id`
/// mechanism `UIClick`/`UIQuery`/`UIScreenshot` use (§5.0 of that spec) —
/// this both resolves the caller's OWN pane when `req.block_id` is absent,
/// and supplies a real, checked `source_agent` for the audit log when
/// `req.block_id` targets another agent's pane (fleet tier, §5.1/§5.2): no
/// ownership check on the TARGET (closing another agent's stuck pane without
/// needing its cooperation is this spec's whole motivation), but the CALLER
/// is never anonymous the way `FleetBulkStop`'s existing calls are today.
/// `POST /api/v1/agent/self/quit` — the `QuitSelf` tool
/// (docs/specs/SPEC_AGENT_SELF_QUIT_2026_09_24.md §6). Always the caller's
/// own block (from the signed `auth`); there is no target. Proceeds only
/// when the user started the current turn, nothing else got in, and the
/// quote is theirs (§6.3). The quit then waits for the turn to end (§4.2):
/// 202 now, the tab closes after. Anything else is an external shutdown: 202
/// `pending_user_override`, and the user has 15 s to keep the agent (§6.5).
pub(crate) async fn handle_quit_self(
    axum::extract::State(state): axum::extract::State<AppState>,
    caller: Option<axum::Extension<crate::server::caller::Caller>>,
    axum::Json(req): axum::Json<agentmux_common::api_types::QuitSelfRequest>,
) -> impl axum::response::IntoResponse {
    use axum::http::StatusCode;
    use axum::response::IntoResponse;
    use axum::Json;

    let block_id = match crate::server::ui_handlers::verified_block_id(&state, caller.as_deref(), &req.auth) {
        Ok(b) => b,
        Err(e) => return (StatusCode::UNAUTHORIZED, Json(json!({ "error": e }))).into_response(),
    };
    quit_self(&state, &block_id, &req.auth.agent_id, "QuitSelf", req.reason.trim(), &req.user_instruction)
}

/// An agent ending its own session — `QuitSelf`, or `ClosePane` with no
/// arguments (§7), which has no quote and so always asks the user. A
/// user-started, untainted turn with the user's quote quits when the turn
/// ends; anything else waits 15 s for the user to keep it (§6.5).
fn quit_self(
    state: &AppState,
    block_id: &str,
    agent: &str,
    via: &str,
    reason: &str,
    user_instruction: &str,
) -> axum::response::Response {
    use crate::sagas::self_quit;
    use axum::http::StatusCode;
    use axum::response::IntoResponse;
    use axum::Json;

    let detail = format!("{reason} | user said: {user_instruction:?}");
    // Scheduled, closing, or a user-override window that already ran out.
    let under_way = crate::sagas::pending_shutdown::active_for(block_id).is_some_and(|v| v.status == "proceeding");
    if self_quit::is_quitting(block_id) || under_way {
        return (StatusCode::OK, Json(json!({ "status": "already_quitting" }))).into_response();
    }
    let provenance = crate::backend::blockcontroller::get_controller(block_id).and_then(|c| c.turn_provenance());
    if let Err(refusal) = self_quit::gate(provenance.as_ref(), user_instruction) {
        // Not the user's own ask: the user decides, within 15 s (§6.5). Audited
        // with why the gate didn't pass (§4.4); the outcome is audited too.
        let pending = crate::sagas::pending_shutdown::request(
            state,
            block_id,
            agent,
            via,
            reason,
            crate::sagas::pending_shutdown::Action::SelfQuit { detail: detail.clone() },
        );
        state.reactive_handler.log_fleet_action_audit(
            Some(agent),
            agent,
            block_id,
            "agent.quit_self",
            true,
            Some(refusal.as_str()),
            &pending.request_id,
            Some(&format!("{} ({via}): {detail}", crate::sagas::pending_shutdown::audit_note(state, &pending, agent, via))),
        );
        return (StatusCode::ACCEPTED, Json(pending_body(&pending))).into_response();
    }
    if !self_quit::schedule_after_turn(state, block_id, detail) {
        return (StatusCode::OK, Json(json!({ "status": "already_quitting" }))).into_response();
    }
    (StatusCode::ACCEPTED, Json(json!({ "status": "scheduled" }))).into_response()
}

/// The 202 answer for a shutdown waiting on the user (§6.5).
pub(crate) fn pending_body(p: &crate::sagas::pending_shutdown::PendingView) -> serde_json::Value {
    json!({
        "status": "pending_user_override",
        "request_id": p.request_id,
        // Whose request this is: a caller who finds someone else here joined it.
        "by": p.by,
        "via": p.via,
        "deadline_ms": p.deadline_ms,
        "wait_at_least_ms": crate::sagas::pending_shutdown::wait_at_least_ms(p.deadline_ms),
    })
}

/// `GET /api/v1/agent/shutdown/{request_id}` — where a shutdown waiting on the
/// user's override stands (§6.5): `pending`, `kept_by_user`, `proceeding`,
/// `shut_down`, `superseded` or `failed`.
pub(crate) async fn handle_shutdown_status(
    axum::extract::State(state): axum::extract::State<AppState>,
    axum::extract::Path(request_id): axum::extract::Path<String>,
) -> impl axum::response::IntoResponse {
    use axum::http::StatusCode;
    use axum::response::IntoResponse;
    use axum::Json;
    if let Some(v) = crate::sagas::pending_shutdown::status(&request_id) {
        return (StatusCode::OK, Json(serde_json::to_value(v).unwrap_or_default())).into_response();
    }
    // Asked on another instance on this machine (a cross-channel
    // FleetBulkStop target): that instance holds the answer.
    if let Some(remote) = crate::sagas::pending_shutdown::remote_for(&request_id) {
        let url = format!("{}/api/v1/agent/shutdown/{request_id}", remote.local_url.trim_end_matches('/'));
        let mut req = state.http_client.get(&url);
        if !remote.auth_key.is_empty() {
            req = req.header(AUTH_KEY_HEADER, &remote.auth_key);
        }
        return match req.send().await {
            Ok(r) => {
                let code = StatusCode::from_u16(r.status().as_u16()).unwrap_or(StatusCode::BAD_GATEWAY);
                let body: serde_json::Value = r.json().await.unwrap_or_default();
                (code, Json(body)).into_response()
            }
            Err(e) => (StatusCode::BAD_GATEWAY, Json(json!({ "error": format!("its AgentMux instance: {e}") }))).into_response(),
        };
    }
    (StatusCode::NOT_FOUND, Json(json!({ "error": "no such shutdown request" }))).into_response()
}

pub(crate) async fn handle_close_pane(
    axum::extract::State(state): axum::extract::State<AppState>,
    caller: Option<axum::Extension<crate::server::caller::Caller>>,
    axum::Json(req): axum::Json<agentmux_common::api_types::ClosePaneRequest>,
) -> impl axum::response::IntoResponse {
    use axum::http::StatusCode;
    use axum::response::IntoResponse;
    use axum::Json;

    let caller_agent_id = req.auth.agent_id.clone();
    let verified_own_block_id = match crate::server::ui_handlers::verified_block_id(&state, caller.as_deref(), &req.auth) {
        Ok(b) => b,
        Err(e) => return (StatusCode::UNAUTHORIZED, Json(json!({ "error": e }))).into_response(),
    };

    // No arguments: the agent closing itself. That is `QuitSelf` without its
    // quote (§7): its own tab only, siblings keep running, and only after the
    // user's 15 s window. An explicit block_id closes that tab, and the pane with it only when it was the last.
    if req.block_id.is_none() {
        let reason = req.reason.clone().unwrap_or_default();
        return quit_self(&state, &verified_own_block_id, &caller_agent_id, "ClosePane", reason.trim(), "");
    }

    let target = req.block_id.clone().unwrap_or_else(|| verified_own_block_id.clone());
    let (code, body) = close_pane_as(&state, &caller_agent_id, &target, req.reason.as_deref(), "ClosePane").await;
    (code, Json(body)).into_response()
}

/// Whether closing `target` takes its pane with it (nothing else is left in it); `None` when there is no such block.
async fn closes_its_pane(state: &AppState, target: &str) -> Option<bool> {
    let s = state.srv_state.lock().await;
    let b = s.blocks.get(target)?;
    let stack = s
        .tabs
        .get(&b.tab_id)
        .and_then(|t| t.rootnode.as_ref())
        .and_then(|root| crate::backend::layout::find_leaf_containing_block(root, target))
        .and_then(|leaf| leaf.data.as_ref())
        .map(crate::backend::layout::leaf_members)
        .unwrap_or_default();
    Some(stack.iter().all(|m| m == target || !s.blocks.contains_key(m)))
}

/// Close the tab `target_block_id` on behalf of `caller_agent_id`: it waits 30 s for its
/// user to keep it (§6.5) and answers 202 with the pending request, which names the tab and
/// says whether the pane closes with it (`pane_closes`: it was the pane's last tab). The
/// pane's other tabs stay. That includes a tab the caller is in: closing it ends the caller
/// (which only `QuitSelf` may do without the user's window). Audited as `pane.close`. Shared by ClosePane
/// and RunCommand's `pane:close` (`server/ui_shortcuts.rs`), so both carry the
/// same protection. `via` names the tool in the pending request and the audit.
pub(crate) async fn close_pane_as(
    state: &AppState,
    caller_agent_id: &str,
    target_block_id: &str,
    reason: Option<&str>,
    via: &str,
) -> (axum::http::StatusCode, serde_json::Value) {
    use axum::http::StatusCode;
    let target_block_id = target_block_id.to_string();
    let caller_agent_id = caller_agent_id.to_string();

    // codex P2 on PR #3193: resolve the target's agent name BEFORE deleting
    // the block, not after. `delete_block::run` stops the block's
    // controller, and a running agent's own exit-triggered
    // `unregister_block` can race ahead of this lookup once it does — a
    // post-delete lookup would then fall back to the bare block UUID
    // instead of the real agent name, making attribution timing-dependent.
    let target_agent = state
        .reactive_handler
        .get_agent_by_block(&target_block_id)
        .map(|a| a.agent_id)
        .unwrap_or_else(|| target_block_id.clone());

    // The target alone closes, and its pane goes with it only when nothing else is left in it (the
    // close saga prunes just the closed tab otherwise).
    let Some(pane_closes) = closes_its_pane(state, &target_block_id).await else {
        let err = format!("block not found: {target_block_id}");
        let request_id = uuid::Uuid::new_v4().to_string();
        state.reactive_handler.log_fleet_action_audit(
            Some(&caller_agent_id), &target_agent, &target_block_id,
            "pane.close", false, Some(&err), &request_id, reason,
        );
        return (StatusCode::NOT_FOUND, json!({ "error": err }));
    };
    let pane_block_ids = vec![target_block_id.clone()];

    // A tab that is an agent is closed by closing the agent, with `Stop
    // agents`: one way to stop an agent, and only that agent's tab goes
    // (docs/specs/SPEC_STOP_AN_AGENT_ONE_WAY_AND_SHUTDOWN_TOAST_2026_10_23.md
    // §3.2). Refused here, not in the tool, so `UI run_command pane:close` has
    // no way round it. A non-agent tab beside an agent closes without it.
    let agents: Vec<&String> =
        pane_block_ids.iter().filter(|b| crate::sagas::orphan_reaper::is_agent_block(state, b)).collect();
    if !agents.is_empty() {
        let names = agents.iter().map(|b| b.as_str()).collect::<Vec<_>>().join(", ");
        let err = format!(
            "not a tab to close this way: it is an agent (block {names}). Use Stop with action \"agents\" and targets [{names}], which closes the agent's tab and leaves the others in the pane running"
        );
        let request_id = uuid::Uuid::new_v4().to_string();
        state.reactive_handler.log_fleet_action_audit(
            Some(&caller_agent_id), &target_agent, &target_block_id,
            "pane.close", false, Some(&err), &request_id, reason,
        );
        return (StatusCode::CONFLICT, json!({ "error": err }));
    }

    // Its user has 30 s to keep it (§6.5; 10 s for a browser pane, which holds no conversation), whoever's tab it
    // is. A tab the caller is in is no exception: closing it would end the caller without QuitSelf's check.
    let reason = reason.unwrap_or_default().to_string();
    let window = crate::sagas::pending_shutdown::close_window(state, &pane_block_ids);
    let pending = crate::sagas::pending_shutdown::request_within(
        state,
        &target_block_id,
        &caller_agent_id,
        via,
        &reason,
        crate::sagas::pending_shutdown::Action::ClosePane { block_ids: pane_block_ids },
        window,
    );
    // `Stop pane` doesn't wait for the window: it is told by a note if the user keeps the pane.
    if via == "ClosePane" {
        crate::sagas::pending_shutdown::tell_when_settled(state, &pending.request_id, &caller_agent_id, via);
    }
    state.reactive_handler.log_fleet_action_audit(
        Some(&caller_agent_id),
        &target_agent,
        &target_block_id,
        "pane.close",
        true,
        None,
        &pending.request_id,
        Some(&format!("{}: {reason}", crate::sagas::pending_shutdown::audit_note(state, &pending, &caller_agent_id, via))),
    );
    let mut body = pending_body(&pending);
    body["tab"] = json!(target_block_id);
    body["pane_closes"] = json!(pane_closes);
    (StatusCode::ACCEPTED, body)
}

#[cfg(test)]
mod close_pane_tests {
    use super::*;
    use axum::response::IntoResponse;
    use crate::server::tests::test_state;
    use agentmux_common::api_types::{ClosePaneRequest, UiAutomationAuth};
    use agentmux_common::ipc::{Command, Event};

    async fn dispatch_apply(state: &AppState, cmd: Command) -> Vec<Event> {
        let evs = crate::server::service::dispatch_to_reducer(state, cmd).await;
        for ev in &evs {
            crate::persist_subscriber::apply_event_to_mstore(ev, &state.mstore).unwrap();
        }
        evs
    }

    /// Seed a workspace + tab + block, same shape as
    /// `sagas::delete_block::tests::seed` — duplicated rather than shared
    /// across modules (both are small, private `#[cfg(test)]` helpers).
    async fn seed(state: &AppState) -> (String, String) {
        seed_with(state, serde_json::Value::Null).await
    }

    async fn seed_with(state: &AppState, meta: serde_json::Value) -> (String, String) {
        let ws_evs = dispatch_apply(state, Command::CreateWorkspace { name: "w".into() }).await;
        let ws_id = ws_evs
            .iter()
            .find_map(|e| match e {
                Event::WorkspaceCreated { workspace_id, .. } => Some(workspace_id.clone()),
                _ => None,
            })
            .unwrap();
        let tab_evs = dispatch_apply(
            state,
            Command::CreateTab { workspace_id: ws_id, name: "t".into() },
        )
        .await;
        let tab_id = tab_evs
            .iter()
            .find_map(|e| match e {
                Event::TabCreated { tab_id, .. } => Some(tab_id.clone()),
                _ => None,
            })
            .unwrap();
        let blk_evs = dispatch_apply(
            state,
            Command::CreateBlock { tab_id: tab_id.clone(), meta },
        )
        .await;
        let block_id = blk_evs
            .iter()
            .find_map(|e| match e {
                Event::BlockCreated { block_id, .. } => Some(block_id.clone()),
                _ => None,
            })
            .unwrap();
        (tab_id, block_id)
    }

    /// Mint a real signing key for `agent_id` (same store call
    /// `agent_open`/spawn use) and sign a fresh `UiAutomationAuth` for it —
    /// the exact mechanism `agentmux-mcp`'s `sign_ui_automation_auth` uses,
    /// reproduced here since this is a different crate.
    fn sign_auth(state: &AppState, agent_id: &str) -> UiAutomationAuth {
        let key = state.mstore.agent_jekt_key_ensure(agent_id).unwrap();
        let ts_secs = agentmux_common::time::now_secs();
        let sig = agentmux_common::jekt_sign::sign_jekt(
            &key, "ui-automation-identity", agent_id, "__srv__", ts_secs, "",
        );
        UiAutomationAuth { agent_id: agent_id.to_string(), ts_secs, sig }
    }

    /// §7: with no arguments, ClosePane is the agent quitting itself — no
    /// quote, so always the user's 15 s window, then its own tab only.
    #[tokio::test]
    async fn no_argument_close_is_a_self_quit_behind_the_user_s_window() {
        let state = test_state();
        let (tab_id, block_id) = seed(&state).await;
        let sibling = dispatch_apply(&state, Command::CreateBlock { tab_id: tab_id.clone(), meta: serde_json::Value::Null })
            .await
            .iter()
            .find_map(|e| match e {
                Event::BlockCreated { block_id, .. } => Some(block_id.clone()),
                _ => None,
            })
            .unwrap();
        let agent_id = format!("close-own-{}", uuid::Uuid::new_v4());
        state.reactive_handler.register_agent(&agent_id, &block_id, Some(&tab_id)).unwrap();
        let auth = sign_auth(&state, &agent_id);

        let resp = handle_close_pane(
            axum::extract::State(state.clone()),
            None,
            axum::Json(ClosePaneRequest { auth, block_id: None, reason: Some("done".into()) }),
        )
        .await
        .into_response();
        assert_eq!(resp.status(), axum::http::StatusCode::ACCEPTED);
        let body = body_json(resp).await;
        assert_eq!(body["status"], "pending_user_override", "no quote: the user is asked");
        let request_id = body["request_id"].as_str().unwrap().to_string();
        let pending = crate::sagas::pending_shutdown::status(&request_id).unwrap();
        assert_eq!((pending.via.as_str(), pending.by.as_str()), ("ClosePane", agent_id.as_str()));
        assert!(state.srv_state.lock().await.blocks.contains_key(&block_id), "still running during the window");

        crate::sagas::pending_shutdown::expire_now(&request_id);
        assert_eq!(crate::sagas::pending_shutdown::settled(&request_id).await.status, "shut_down");
        let s = state.srv_state.lock().await;
        assert!(!s.blocks.contains_key(&block_id), "its own tab is gone");
        assert!(s.blocks.contains_key(&sibling), "a sibling tab keeps running");
    }

    #[tokio::test]
    async fn cross_pane_close_removes_the_target_and_logs_the_verified_caller() {
        let state = test_state();
        // Caller: registered with its OWN pane, but acts on someone else's.
        let (caller_tab, caller_block) = seed(&state).await;
        let caller_id = format!("close-caller-{}", uuid::Uuid::new_v4());
        state.reactive_handler.register_agent(&caller_id, &caller_block, Some(&caller_tab)).unwrap();
        let auth = sign_auth(&state, &caller_id);

        // Target: a different agent's pane, entirely unrelated to the caller.
        let (target_tab, target_block) = seed(&state).await;
        let target_id = format!("close-target-{}", uuid::Uuid::new_v4());
        state.reactive_handler.register_agent(&target_id, &target_block, Some(&target_tab)).unwrap();

        let resp = handle_close_pane(
            axum::extract::State(state.clone()),
            None,
            axum::Json(ClosePaneRequest {
                auth,
                block_id: Some(target_block.clone()),
                reason: Some("verifying the fix".to_string()),
            }),
        )
        .await
        .into_response();
        assert_eq!(resp.status(), axum::http::StatusCode::ACCEPTED, "another agent's pane waits for its user");
        let request_id = body_json(resp).await["request_id"].as_str().unwrap().to_string();
        assert!(state.srv_state.lock().await.blocks.contains_key(&target_block), "still running during the window");
        crate::sagas::pending_shutdown::expire_now(&request_id);
        assert_eq!(crate::sagas::pending_shutdown::settled(&request_id).await.status, "shut_down");

        // Target pane gone; caller's own pane untouched.
        {
            let s = state.srv_state.lock().await;
            assert!(!s.blocks.contains_key(&target_block), "target pane must be closed");
            assert!(s.blocks.contains_key(&caller_block), "caller's own pane must be untouched");
        }

        // Audit entry carries the CALLER's verified identity as source_agent —
        // not None, the gap this spec's §5.2 fixed (FleetBulkStop still has
        // it; this new call site must not repeat it).
        // get_audit_log returns most-recent-first (its own doc comment) — no
        // extra .rev() needed; the closed-block entry is naturally first.
        let entries = state.reactive_handler.get_audit_log(50);
        let entry = entries
            .iter()
            .find(|e| e.block_id == target_block)
            .expect("expected an audit entry for the closed target block");
        assert_eq!(entry.source_agent.as_deref(), Some(caller_id.as_str()));
        assert_eq!(entry.target_agent, target_id);
        assert!(entry.success);
        let reason = entry.reason.as_deref().unwrap_or_default();
        assert!(reason.starts_with("shut_down") && reason.contains("verifying the fix"), "{reason}");
    }

    /// A browser pane has no conversation to lose: its user has 10 s to keep it, an agent's or any other pane 30 s.
    #[tokio::test]
    async fn a_browser_pane_close_gives_its_user_ten_seconds() {
        let state = test_state();
        let (caller_tab, caller_block) = seed(&state).await;
        let caller_id = format!("close-browser-caller-{}", uuid::Uuid::new_v4());
        state.reactive_handler.register_agent(&caller_id, &caller_block, Some(&caller_tab)).unwrap();
        let (_, browser) = seed_with(&state, json!({ "view": "browser" })).await;
        let resp = handle_close_pane(
            axum::extract::State(state.clone()),
            None,
            axum::Json(ClosePaneRequest { auth: sign_auth(&state, &caller_id), block_id: Some(browser.clone()), reason: None }),
        )
        .await
        .into_response();
        assert_eq!(resp.status(), axum::http::StatusCode::ACCEPTED);
        let body = body_json(resp).await;
        assert!((9_000..=10_000).contains(&body["wait_at_least_ms"].as_u64().unwrap()), "{body}");
        let request_id = body["request_id"].as_str().unwrap().to_string();
        assert_eq!(crate::sagas::pending_shutdown::keep(&state, &browser, &request_id), "kept_by_user");
    }

    #[tokio::test]
    async fn keep_running_leaves_another_agent_s_pane_open() {
        let state = test_state();
        let (caller_tab, caller_block) = seed(&state).await;
        let caller_id = format!("close-keep-caller-{}", uuid::Uuid::new_v4());
        state.reactive_handler.register_agent(&caller_id, &caller_block, Some(&caller_tab)).unwrap();
        let (_, target_block) = seed(&state).await;

        let resp = handle_close_pane(
            axum::extract::State(state.clone()),
            None,
            axum::Json(ClosePaneRequest {
                auth: sign_auth(&state, &caller_id),
                block_id: Some(target_block.clone()),
                reason: None,
            }),
        )
        .await
        .into_response();
        assert_eq!(resp.status(), axum::http::StatusCode::ACCEPTED);
        let body = body_json(resp).await;
        assert_eq!(body["status"], "pending_user_override");
        assert!((29_000..=30_000).contains(&body["wait_at_least_ms"].as_u64().unwrap()), "{body}");
        let request_id = body["request_id"].as_str().unwrap().to_string();

        assert_eq!(crate::sagas::pending_shutdown::keep(&state, &target_block, &request_id), "kept_by_user");
        assert_eq!(crate::sagas::pending_shutdown::settled(&request_id).await.status, "kept_by_user");
        assert!(state.srv_state.lock().await.blocks.contains_key(&target_block), "the user kept it");
    }

    async fn body_json(resp: axum::response::Response) -> serde_json::Value {
        let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap();
        serde_json::from_slice(&bytes).unwrap()
    }

    /// Stop pane names a tab: that tab closes, even when it is a background one, and the pane's
    /// other tab stays. The pane goes only with its last tab.
    #[tokio::test]
    async fn close_closes_just_the_named_tab_and_the_pane_with_its_last() {
        let state = test_state();
        let (caller_tab, caller_block) = seed(&state).await;
        let caller_id = format!("close-stack-caller-{}", uuid::Uuid::new_v4());
        state.reactive_handler.register_agent(&caller_id, &caller_block, Some(&caller_tab)).unwrap();
        let auth = sign_auth(&state, &caller_id);

        let (tab_id, visible) = seed(&state).await;
        let background = dispatch_apply(
            &state,
            Command::CreateBlock { tab_id: tab_id.clone(), meta: serde_json::Value::Null },
        )
        .await
        .iter()
        .find_map(|e| match e {
            Event::BlockCreated { block_id, .. } => Some(block_id.clone()),
            _ => None,
        })
        .unwrap();
        dispatch_apply(
            &state,
            Command::LayoutSetTree {
                tab_id: tab_id.clone(),
                new_tree: Some(agentmux_common::LayoutNode {
                    id: "leaf".into(),
                    data: Some(agentmux_common::LayoutNodeData {
                        block_id: visible.clone(),
                        block_stack: vec![visible.clone(), background.clone()],
                        active_block_id: visible.clone(),
                        ..Default::default()
                    }),
                    ..Default::default()
                }),
                correlation_id: String::new(),
                slices: None,
            },
        )
        .await;

        let close = |block: String| {
            let (state, auth) = (state.clone(), auth.clone());
            async move {
                let resp = handle_close_pane(
                    axum::extract::State(state),
                    None,
                    axum::Json(ClosePaneRequest { auth, block_id: Some(block), reason: None }),
                )
                .await
                .into_response();
                assert_eq!(resp.status(), axum::http::StatusCode::ACCEPTED);
                let body = body_json(resp).await;
                let request_id = body["request_id"].as_str().unwrap().to_string();
                crate::sagas::pending_shutdown::expire_now(&request_id);
                crate::sagas::pending_shutdown::settled(&request_id).await;
                body
            }
        };

        let queued = |state: &AppState| {
            let tab = state.mstore.must_get::<crate::backend::obj::Tab>(&tab_id).unwrap();
            let layout = state.mstore.must_get::<crate::backend::obj::LayoutState>(&tab.layoutstate).unwrap();
            layout.pendingbackendactions.unwrap_or_default().into_iter().filter(|a| a.actiontype == "delete").map(|a| a.blockid).collect::<Vec<_>>()
        };
        let first = close(background.clone()).await;
        assert_eq!(queued(&state), vec![background.clone()], "the window is told to drop the closed tab of the kept pane");
        assert_eq!((first["tab"].as_str(), first["pane_closes"].as_bool()), (Some(background.as_str()), Some(false)));
        {
            let s = state.srv_state.lock().await;
            assert!(!s.blocks.contains_key(&background), "the named tab closed");
            assert!(s.blocks.contains_key(&visible), "the pane's other tab stays");
            assert!(s.tabs[&tab_id].rootnode.is_some(), "and so does the pane");
        }

        let last = close(visible.clone()).await;
        assert_eq!(last["pane_closes"].as_bool(), Some(true), "the last tab says the pane goes with it");
        let s = state.srv_state.lock().await;
        assert!(!s.blocks.contains_key(&visible));
        assert!(s.tabs[&tab_id].block_ids.is_empty());
        assert!(s.tabs[&tab_id].rootnode.is_none(), "pane removed with its last tab");
        assert!(s.blocks.contains_key(&caller_block), "caller untouched");
    }

    #[tokio::test]
    async fn rejects_an_invalid_signature() {
        let state = test_state();
        let (tab_id, block_id) = seed(&state).await;
        let agent_id = format!("close-bad-sig-{}", uuid::Uuid::new_v4());
        state.reactive_handler.register_agent(&agent_id, &block_id, Some(&tab_id)).unwrap();
        // A signature signed with the WRONG key — this agent's real key was
        // never used, simulating a forged/corrupted signature.
        let bogus_key = vec![0u8; 32];
        let ts_secs = agentmux_common::time::now_secs();
        let sig = agentmux_common::jekt_sign::sign_jekt(
            &bogus_key, "ui-automation-identity", &agent_id, "__srv__", ts_secs, "",
        );
        let auth = UiAutomationAuth { agent_id, ts_secs, sig };

        let resp = handle_close_pane(
            axum::extract::State(state.clone()),
            None,
            axum::Json(ClosePaneRequest { auth, block_id: None, reason: None }),
        )
        .await
        .into_response();
        assert_eq!(resp.status(), axum::http::StatusCode::UNAUTHORIZED);

        // Nothing was touched.
        let s = state.srv_state.lock().await;
        assert!(s.blocks.contains_key(&block_id));
    }
}

/// Core `pane.open` logic, shared by the WebSocket RPC handler
/// (`register_pane_open`) and the HTTP route `POST /api/v1/pane/open`
/// (`agentmux-mcp`'s `OpenEditor` tool). Creates a block for the requested
/// view, enqueues a layout action (split or insert), and broadcasts the
/// block/tab/layout updates so the frontend renders the new pane.
pub async fn open_pane(state: &AppState, mut cmd: CommandPaneOpenData) -> Result<PaneOpenResult, String> {
    steps::fold_media_into_editor(&mut cmd)?;
    steps::fold_reviews_into_kanban(&mut cmd);
    // A file of a container agent's folder opens as a read-only copy, which goes with the pane it opened in.
    let copy = crate::server::agent_folder_open::bind(state, &mut cmd).await?;
    let opened = open_checked(state, cmd).await;
    if let Some(copy) = &copy {
        match &opened {
            Ok(pane) => copy.opened(&pane.block_id),
            Err(_) => copy.discard(),
        }
    }
    opened
}

/// [`open_pane`], once what it opens is settled.
async fn open_checked(state: &AppState, mut cmd: CommandPaneOpenData) -> Result<PaneOpenResult, String> {
    let viewer = pane::requested_viewer(&cmd)?;
    let bring_back = super::pane_singleton::wants_existing(&cmd);
    let _one_at_a_time = if bring_back { Some(super::pane_singleton::OPENING.lock().await) } else { None };
    let mstore = state.mstore.clone();
    let event_bus = state.event_bus.clone();

    tracing::info!(view = %cmd.view, "pane.open");

    // Use caller-supplied meta when present (widget bar path: full blockdef.meta
    // already known); otherwise derive from view + args via build_pane_meta.
    let meta = match cmd.meta.take() {
        Some(m) => m,
        None => pane::build_pane_meta(&cmd)?,
    };

    // Reuse of an open Editor pane (`reuse_editor_pane`), or the one a `target_id` names.
    let named = steps::named_editor_target(&cmd)?;
    if let Some(result) = steps::reuse_editor_pane(state, &cmd, named, viewer).await? {
        return Ok(result);
    }

    // Resolve tab: explicit tab_id wins; otherwise, if the caller told us
    // which block to place this pane relative to (split_reference_block_id),
    // resolve THAT block's own tab rather than falling back to "whichever
    // tab happens to be globally active" — a caller specifying a relative
    // block virtually always means "my own tab" (codex P2 on PR #2404: the
    // editor-reuse check above already resolves this correctly-scoped tab
    // for its own lookup, but previously discarded it whenever reuse didn't
    // apply — e.g. a floating request, or no existing Editor pane yet —
    // silently falling through to the flakier "first workspace's active
    // tab" heuristic for the actual block creation/placement below, which
    // can place a pane in the wrong tab entirely in a multi-tab setup).
    let tab_id = super::pane_open_tab::resolve_open_tab(
        &mstore,
        cmd.tab_id.as_deref(),
        cmd.split_reference_block_id.as_deref(),
        cmd.origin_tab_id.as_deref(),
    )?;
    // Beside or onto a pinned pane means in the tab that is showing, in its default place: the pinned pane is in the pin
    // shelf's layout, not in that tab's, so there is nothing to split or stack onto.
    let pinned = |b: &Option<String>| b.as_deref().is_some_and(|b| crate::server::service::pin_shelf::is_pinned_block(&mstore, b));
    if pinned(&cmd.split_reference_block_id) {
        cmd.split_reference_block_id = None;
        cmd.split_direction = None;
    }
    if pinned(&cmd.stack_onto_block_id) {
        cmd.stack_onto_block_id = None;
    }

    // A management pane the window already has is returned, not opened again.
    if bring_back {
        if let Some((block_id, tab_id)) = super::pane_singleton::in_window(&mstore, &tab_id, &cmd.view) {
            tracing::info!(block_id = %block_id, view = %cmd.view, "pane.open: the window already has this pane");
            super::pane_singleton::apply_to_existing(state, &block_id, &cmd.view, &meta).await;
            return Ok(PaneOpenResult::docked(block_id, tab_id, cmd.view, false));
        }
    }

    // Floating path (SPEC_OPENEDITOR_FLOATING_AND_COLLAPSED_TREE_2026_06_16):
    // create the block in a fresh floating workspace (via reducer CreateBlock +
    // the existing tear_off_block saga) and signal the source window's frontend
    // to materialize the chromeless OS window — srv can't open windows itself.
    if cmd.floating == Some(true) {
        return pane::open_pane_floating(state, &mstore, &event_bus, &cmd, tab_id, meta).await;
    }

    if let Some(target) = cmd.stack_onto_block_id.clone().filter(|t| !t.is_empty()) {
        return steps::open_stacked(state, &cmd, target, meta).await;
    }

    if cmd.skip_placement == Some(true) {
        return steps::open_unplaced(state, cmd.view, tab_id, meta).await;
    }

    steps::open_docked(state, &cmd, tab_id, meta).await
}
