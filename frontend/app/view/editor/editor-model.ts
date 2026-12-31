// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// NOTE: Editor is a pane-level view for editing files with syntax highlighting.
// It is NOT a standalone IDE — complex editing happens in the agent's terminal
// or via agent tool calls. This covers quick edits, file viewing, and diffing.
//
// State management: slice #10 editor-pane-state (frontend/app/store/
// editor-pane-state-store.ts) owns the tab list, active id, dirty flags, and
// recently-closed stack, on the shared document-tab model
// (docs/specs/SPEC_DOCUMENT_TABS_2026_10_02.md §6.1). This file is a thin
// projection layer between that slice and the editor view, and keeps the
// pane's tabs in its block's `doctabs` record. Tab-content blobs are held in a view-local Map
// (this._contentByTab) — content is deliberately NOT in the slice (large,
// not auditable, not persistable cheaply). The slice tracks contentHash +
// contentLoaded so it can reason about dirty-vs-disk without holding the
// buffer.
//
// Tab behaviour: SPEC_DOCUMENT_TABS_2026_10_02.md, the reducer in
// frontend/app/store/editor-pane-state-store.ts and its tests. Earlier specs: SPEC_EDITOR_FILE_TREE_2026-05-26.md, SPEC_EDITOR_LSP_AND_THEMES_2026-05-26.md.

import type { PaneTabHostContext } from "@/app/store/pane-tab-registry";
import type { EditorView } from "codemirror";
import { pushNotification, useBlockAtom } from "@/app/store/global";
import {
    EditorPaneEvent,
    EditorTab,
    canonicalizePath,
    deserializeEditorBuffer,
    dispatch,
    serializeEditorBuffer,
    setEventSink,
    snapshot,
    unregisterEditorPane,
    getAllActiveScratchIds,
} from "@/app/store/editor-pane-state-store";
import { DOC_TABS_META, hydrateDocTabs } from "@/app/doc-tabs/doc-tabs";
import { DocTabsSaver } from "@/app/doc-tabs/doc-tabs-controller";
import { RpcApi, type CommandReadEditorFileResult } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";
import { makeORef } from "@/app/store/mos";
import { onMuxEvent } from "@/app/store/mps";
import { WpsEvent } from "@/app/store/mps-events";
import { fireAndForget } from "@/util/util";
import { ProtectedFolderGate } from "./editor-protected-gate";
import { createEffect, createMemo, createRoot, createSignal, type Accessor } from "solid-js";
import { FileTreeModel } from "./file-tree-model";
import { registerFileDropTarget } from "@/app/drag/file-drop";
import { notifyDrop } from "@/app/drag/file-drop-actions";
import { createEditorDropHook, openEmptyScratch } from "./editor-drop";
import { paneStillInWindow } from "@/app/util/pane-in-window";
import { hasUnsavedEditor, registerPaneSlot, UnsavedQuestion } from "./editor-unsaved";
import { checkRestored, restoreUnsavedText, unsavedTextKeeper } from "./editor-unsaved-restore";
import type { UnsavedTextKeeper } from "./editor-unsaved-text";
import { encodingRead, encodingToWrite, type TabEncoding } from "./editor-encoding";
import { openPendingFiles, pendingEntryKey } from "./pending-open-files";
import { detectLanguage } from "./editor-language";
import { refuseContent } from "./editor-refusal";
import { sniffUnopenable } from "./editor-sniff";
import { followRename, renameOnDisk } from "./editor-tab-rename";
import { openFileInNewTab } from "@/app/util/editor-open";
import { applyMetaPatch, migrateMediaMeta } from "./media-migration";
import { initialTreeExpanded, META_TREE_EXPANDED } from "./tree-default";
import { chooseViewer, isBinaryProbe, isViewerId, viewerForDropped, type FileProbe, type ViewerId } from "./viewers/viewer-choice";
import { droppedFileOf, isDroppedPath, rememberDropped, ViewerTabs } from "./viewers/viewer-tabs";
import { showBlockWithoutFocus } from "@/app/util/reveal-block";
import { paneZoom } from "@/app/store/pane-zoom-local";
import { clampTreeWidth, seedTreeZoom, TREE_WIDTH_DEFAULT, treeHasFocus, treeZoomOf } from "./editor-zoom-parts";
import { isSshConnection } from "@/app/view/term/ssh-connection";
import { cursorAtLine, META_OPEN_AT_LINE, readOpenAtLine } from "./open-at-line";
import { POSITION_META_CLEARED, readPositionMeta, setOpenPosition } from "./open-position";
import { openRemoteFile } from "./open-from-remote";
import { revealInFileManagerLabel } from "@/app/util/file-manager-label";
import { letNextWindowComeForward } from "@/app/util/let-window-come-forward";
import { MENU_ICON } from "@/app/util/menu-icons";
import { DiskConflicts } from "./editor-disk-conflict";
import { askThroughCuts } from "./editor-connection";
import { type Load, LoadOrder } from "./editor-load-order";
import { recheckWatchedFiles, type ReconnectHost } from "./editor-reconnect";
import { onReconnectRefresh } from "@/app/store/domain-store";
import { saveScratchAs, saveTab, saveUnsavedTabs, type SaveHost } from "./editor-save";
import { editorText, sha256Hex } from "./editor-hash";
import { t } from "@/app/i18n/i18n";

const META_SHOW_HIDDEN = "editor:show_hidden";
const META_TREE_WIDTH = "editor:tree_width";
const META_PREVIEW_HEIGHT = "editor:preview_height";
const META_WORD_WRAP = "editor:word_wrap";
const META_LEGACY_FILE = "file";
// Reuse (SPEC_EDITOR_MCP_OPEN_BLANK_PREVIEW_AND_PANE_REUSE_2026_08_03.md
// Part 2): files pushed by reuse-and-not-yet-mounted OpenEditor calls.
// Drained (all entries, in order) once at construction, then cleared —
// deliberately NOT delivered via MPS event replay, which has no ack/consume
// concept and would otherwise re-fire on every future reconnect (codex P1
// on PR #2404). An array, not a single scalar, so 2+ calls stacking up
// before the pane mounts don't overwrite/lose each other (codex P1, second
// finding on the same PR).
const META_PENDING_OPEN_FILES = "editor:pending_open_files";
// The initial `file` follows its folder (a media open, SPEC_EDITOR_REVAMP_UNIFIED_VIEWERS
// §4.9) and opens in the viewer pane.open named (`muxsh edit`: text). Cleared once used.
const META_FOLLOW_FOLDER = "editor:follow_folder";
const META_VIEWER = "editor:viewer";

export type EditorMode = "preview" | "source" | "split";

/** How a file opens: following its folder (a media open), in a named viewer (pane.open's). */
interface OpenFileOpts {
    followFolder?: boolean;
    viewer?: string;
    /** Where to land: a text line, a hex byte offset, a PDF page (the viewer that reads it takes it). */
    line?: number;
    offset?: number;
    page?: number;
}
const META_SCRATCH = "editor:scratch";
/** Two opens of one file within this time are one double click. */
const DOUBLE_CLICK_MS = 500;
const PREVIEW_HEIGHT_DEFAULT = 300;
const PREVIEW_HEIGHT_MIN = 80;
const PREVIEW_HEIGHT_MAX = 1200;

// ── Module-level event-sink fan-out ───────────────────────────────────────
// The slice's setEventSink is a singleton — a per-instance call would
// last-writer-wins and silently disable earlier panes' subscriptions. We
// install the sink ONCE at module load and dispatch every slice event to
// each registered EditorViewModel instance. Add/remove on construct/dispose.
const _instanceHandlers = new Set<(events: EditorPaneEvent[]) => void>();
let _sinkInstalled = false;
function installGlobalSinkOnce(): void {
    if (_sinkInstalled) return;
    setEventSink((events: EditorPaneEvent[]) => {
        for (const handler of _instanceHandlers) handler(events);
    });
    _sinkInstalled = true;
}

/** The notice's title for each file operation `reportFileOpError` names (the name itself stays English for the log). */
const FILE_OP_FAILED: Record<string, () => string> = {
    Rename: () => t("editorModel.renameFailed"),
    Delete: () => t("editorModel.deleteFailed"),
    "Create file": () => t("editorModel.createFileFailed"),
    "Create folder": () => t("editorModel.createFolderFailed"),
    "Opening as text": () => t("editorModel.openAsTextFailed"),
};

/** The editor's state behind its native pane tab (`editorPaneTab`, editor.tsx). */
export class EditorViewModel {
    viewType = "editor";
    blockId: string;

    // Populated by editor-view.tsx whenever it (re)builds the CodeMirror
    // instance — mirrors AgentViewModel.focusTargetRef / TermViewModel.termRef.
    // giveFocus() below is a no-op until the first build completes.
    cmViewRef: { current: EditorView | null } = { current: null };

    viewName: Accessor<string>;
    viewText: Accessor<string | HeaderElem[]>;


    // ── Slice projection ───────────────────────────────────────────────
    // A version counter signal triggers Solid re-evaluation whenever the
    // slice's slot cell mutates. We use a setEventSink callback (set in the
    // constructor) to bump the counter on every dispatch.
    private _sliceVersion = createSignal<number>(0);
    sliceVersionAtom: Accessor<number> = this._sliceVersion[0];

    tabsAtom: Accessor<EditorTab[]>;
    activeIdAtom: Accessor<string | null>;
    activeTabAtom: Accessor<EditorTab | null>;

    // ── Derived accessors (preserve the old surface so editor-view.tsx
    //    keeps working unchanged) ────────────────────────────────────
    filePathAtom: Accessor<string>;
    languageAtom: Accessor<string>;
    dirtyAtom: Accessor<boolean>;
    readOnlyAtom: Accessor<boolean>;
    errorAtom: Accessor<string | null>;
    loadingAtom: Accessor<boolean>;

    /** Content of the active tab. Sourced from the view-local Map; signals
     *  re-evaluation when the active tab changes OR when its content
     *  loads/updates. */
    contentAtom: Accessor<string>;

    // ── Per-tab content store (view-local) ────────────────────────────
    // Content blobs by tabId. Keys removed on TabClosed.
    readonly _contentByTab = new Map<string, string>();
    // Bump-counter signal so contentAtom re-evaluates when we mutate the Map.
    readonly _contentVersion = createSignal<number>(0);
    // Detected text encoding per tab (SPEC_EDITOR_FILE_ENCODINGS), captured on
    // read so save round-trips the original encoding/bom/line-ending instead of
    // silently rewriting the file as UTF-8.
    readonly _encodingByTab = new Map<string, TabEncoding>();
    /** Unsaved text, kept across a reload of the page (editor-unsaved-text.ts). */
    private readonly _unsavedText: UnsavedTextKeeper;
    /** Tabs a reload left unsaved, until they are first in front and their file is looked at. */
    private _restored = new Set<string>();

    // ── Tree state (per-pane, persisted in block meta) ──────────────────
    private _treeExpanded = createSignal<boolean>(true);
    /** The file tree lists this computer's folders: hidden in an editor on
     *  an SSH host (its files open from the Files pane there). */
    treeExpandedAtom: Accessor<boolean> = () => this._treeExpanded[0]() && !this.connection();

    private _showHidden = createSignal<boolean>(false);
    showHiddenAtom: Accessor<boolean> = this._showHidden[0];

    private _treeWidth = createSignal<number>(TREE_WIDTH_DEFAULT);
    treeWidthAtom: Accessor<number> = this._treeWidth[0];

    private _previewHeight = createSignal<number>(PREVIEW_HEIGHT_DEFAULT);
    previewHeightAtom: Accessor<number> = this._previewHeight[0];

    // Word wrap defaults ON (matches the editor's long-standing hardcoded
    // behavior before this setting existed — see editor-view.tsx's
    // wordWrapCompartment) so existing panes see no behavior change until
    // the user explicitly turns it off via the right-click menu.
    private _wordWrap = createSignal<boolean>(true);
    wordWrapAtom: Accessor<boolean> = this._wordWrap[0];
    /** "Open from remote…" is showing its picker (open-from-remote-modal.tsx). */
    private _openFromRemote = createSignal<boolean>(false);
    openFromRemoteAtom: Accessor<boolean> = this._openFromRemote[0];

    // Probes and revisions of the tabs' files (SPEC_EDITOR_REVAMP_UNIFIED_VIEWERS_2026_10_15.md §4.1).
    readonly viewerTabs = new ViewerTabs();

    // Per-tab editor mode: "preview" | "source" | "split".
    // Not persisted — tabs return to their language-appropriate default on reopen.
    readonly _tabModes = new Map<string, EditorMode>();
    readonly _tabModesVersion = createSignal<number>(0);

    treeModel = new FileTreeModel();

    /** The block's meta — the host context's, reactive. */
    meta: Accessor<MetaType | undefined>;
    private ctx: PaneTabHostContext;
    zoomAtom!: Accessor<number>;
    /** The file tree's own zoom (`editor:tree_zoom`); the document's is `zoomAtom`. */
    treeZoomAtom!: Accessor<number>;

    /** The line pane.open asked the initial file to open at, until the view
     *  has moved the cursor there (takeOpenAtLine). */
    private _openAtLine: { path: string; line: number } | null = null;
    /** Paths being read, and since when: a double click must not read twice. */
    private _loadingPaths = new Map<string, number>();
    private readonly _loads = new LoadOrder((tabId) => this._contentByTab.get(tabId));
    readonly gate = new ProtectedFolderGate(() => this._ensureActiveLoaded());
    private _disposeFileDrop: () => void = () => {};
    private _disposeUnsaved: () => void = () => {};
    /** Asked before a close that would lose this pane's unsaved text (editor-unsaved.ts). */
    readonly unsavedQuestion = new UnsavedQuestion();

    /** Slice event subscribers wired from the view (for snapshot/restore of
     *  CodeMirror state, dirty-confirm modal, LSP didOpen/didClose). */
    private _eventSubscribers = new Set<(event: EditorPaneEvent) => void>();

    /** Per-instance handler registered into the module-level fan-out.
     *  Removed on dispose. */
    private _globalHandler: (events: EditorPaneEvent[]) => void;

    // ── Live-reload (SPEC_EDITOR_LIVE_FILE_RELOAD_2026_07_18) ───────────
    // Path currently registered with the backend watcher, per tabId. A tab
    // is watched from the moment its content first loads until it closes
    // (or the pane disposes); a preview-tab file swap re-syncs it (unwatch
    // old path, watch new). Backend refcounts by block_id, so re-watching
    // the same path from this same pane is idempotent.
    private _watchedPathByTab = new Map<string, string>();
    private _unsubFileChanged: () => void = () => {};
    private _unsubReconnect = onReconnectRefresh(() => void recheckWatchedFiles(this._reconnectHost()));
    /** A rename by any pane or window: this pane's tabs on that file follow. */
    private _unsubRenamed = onMuxEvent(WpsEvent.FileRenamed, (data) => followRename(this, data));
    private _disposePendingOpenFilesEffect: () => void = () => {};

    // Document-tab persistence (SPEC_DOCUMENT_TABS §5.3). With no tabs left,
    // the pre-tabs `file` key goes too, or the pane would reopen that file.
    private readonly _docTabsSaver = new DocTabsSaver(
        () => snapshot(this.blockId)?.doc,
        serializeEditorBuffer,
        (record) => void this.persistMeta(record ? { [DOC_TABS_META]: record } : { [DOC_TABS_META]: null, [META_LEGACY_FILE]: null })
    );

    /** Set by the view: ask before closing a tab with unsaved changes;
     *  `discard` closes it anyway. Without it, such a close is refused. */
    confirmDirtyClose: ((tab: EditorTab, discard: () => void) => void) | null = null;

    /** A tab with unsaved edits whose file changed on disk: Reload or Keep mine (editor-disk-conflict.ts). */
    readonly diskConflicts = new DiskConflicts({
        on: (id) => this.on(id),
        current: (id) => snapshot(this.blockId)?.tabs.find((t) => t.id === id),
        reload: async (t) => void ((await this._loadFileIntoTab(t.id, t.filePath, { replaceUnsaved: true })) && dispatch(this.blockId, { type: "ClearDirty", tabId: t.id, source: "system" })),
        // saveFile writes the tab in front: only when it is still this one.
        overwrite: async (t) => void (this.activeTabAtom()?.id === t.id && (await this.saveFile({ overwrite: true }))),
        markUnsaved: (id) => dispatch(this.blockId, { type: "MarkDirty", tabId: id, source: "system" }),
        markSavedIfUnchanged: async (id) => {
            const tab = snapshot(this.blockId)?.tabs.find((t) => t.id === id);
            const text = this._contentByTab.get(id);
            if (!tab || text === undefined) return;
            // Typed in while the file was away: that text is still unsaved.
            if ((await sha256Hex(text)) === tab.contentHash && this._contentByTab.get(id) === text) dispatch(this.blockId, { type: "ClearDirty", tabId: id, source: "system" });
        },
    });

    // A native pane tab (Pane Tab contract Phase 2c): built by `create(ctx)`
    // (editor.tsx); its own block's meta comes from, and goes to, the host
    // context.
    constructor(ctx: PaneTabHostContext) {
        const blockId = ctx.blockId;
        this.ctx = ctx;
        this.blockId = blockId;
        this._unsavedText = unsavedTextKeeper(this);

        this.meta = ctx.meta;

        this._disposeUnsaved = registerPaneSlot(blockId, this.unsavedQuestion); // the slice, and what a close asks

        // Install the module-level event-sink fan-out the first time any
        // editor pane is constructed; subsequent panes share it.
        installGlobalSinkOnce();

        // Register this instance's handler in the fan-out. Bumps our local
        // sliceVersion signal so all projections re-evaluate, then mirrors
        // events to view-side subscribers (CodeMirror snapshot/restore,
        // future dirty-confirm modal, LSP coupling). Removed on dispose so
        // no closure over a disposed model survives.
        this._globalHandler = (events: EditorPaneEvent[]) => {
            this._sliceVersion[1]((v) => v + 1);
            this._docTabsSaver.schedule();
            this._unsavedText.changed();
            // A tab shown for the first time since a restart, or reopened,
            // reads its file now (one being opened is already reading).
            if (events.some((e) => e.type === "TabActivated" || e.type === "TabOpened" || e.type === "TabsRestored")) {
                queueMicrotask(() => this._ensureActiveLoaded(!events.some((e) => e.type === "TabActivated" || e.type === "TabOpened")));
            }
            for (const ev of events) {
                if (ev.type === "TabClosed") {
                    this._contentByTab.delete(ev.tabId);
                    this._encodingByTab.delete(ev.tabId);
                    this._tabModes.delete(ev.tabId);
                    this.viewerTabs.forget(ev.tabId);
                    this._unwatchTab(ev.tabId);
                }
                for (const sub of this._eventSubscribers) sub(ev);
            }
            // Saved or closed: the kept copy goes at once.
            if (events.some((e) => e.type === "TabSaved" || e.type === "TabClosed")) this._unsavedText.flush();
        };
        _instanceHandlers.add(this._globalHandler);

        // Live-reload: one subscription per pane, scoped to this block.
        // Fires when a path open in one of this pane's tabs changes on disk.
        this._unsubFileChanged = onMuxEvent(WpsEvent.EditorFileChanged, (data) => {
                if (data.path) void this._handleExternalFileChanged(data.path, data.removed);
            }, makeORef("block", blockId));

        // Pane-reuse (SPEC_EDITOR_MCP_OPEN_BLANK_PREVIEW_AND_PANE_REUSE_2026_08_03.md
        // Part 2): reactively drains META_PENDING_OPEN_FILES whenever the
        // backend writes to it — a file an OpenEditor reuse call pushed into
        // this pane instead of creating a second Editor pane. Reactive
        // (createEffect over the block's meta), not a one-shot construction-time
        // check, so it uniformly covers BOTH "this pane wasn't mounted yet
        // when the backend wrote the request" and "already mounted, backend
        // writes it later" through the same MuxObj sync path this pane
        // already reactively depends on for everything else.
        //
        // An earlier version used a SEPARATE live MPS event (fired directly
        // alongside the meta write) for the already-mounted case, racing
        // this same meta update. Reagent (PR #2404) found the race: the MPS
        // event is a direct WS push and arrives essentially synchronously,
        // while the meta write reaches `meta()` only after an async
        // MuxObj DB-refetch — so the live event's handler could run and try
        // to dequeue its own path from `meta()` BEFORE that same
        // write had actually landed there, reading stale data and no-op'ing,
        // stranding the entry to be wrongly reprocessed on a later remount.
        // Removing the separate live path entirely (rather than patching the
        // race) leaves one delivery mechanism and one reactive consumer —
        // no ordering between two paths to get wrong. Costs a small amount
        // of latency for the already-mounted case (a real MuxObj round-trip
        // instead of a direct push) in exchange for not being racy.
        createRoot((dispose) => {
            this._disposePendingOpenFilesEffect = dispose;
            createEffect(() => {
                const pending = this.meta()?.[META_PENDING_OPEN_FILES];
                if (!Array.isArray(pending) || pending.length === 0) return;
                // Show the pane too (restore / stack tab / un-magnify), but
                // don't switch window tabs or take the user's caret.
                const processed = openPendingFiles(
                    pending,
                    (path, opts) => void this.openFile(path, opts),
                    () => void showBlockWithoutFocus(this.blockId)
                );
                const done = new Set(processed.map(pendingEntryKey));
                fireAndForget(() => {
                    // Re-read fresh (not the `pending` snapshot above) right
                    // before writing, and remove only the entries THIS run
                    // processed, rather than blind-clearing to `[]` — reagent
                    // P1: an unconditional clear could overwrite a file the
                    // backend appended between this effect's read and this
                    // write landing, silently dropping it (the same class of
                    // lost-update bug already fixed twice in this PR at
                    // different points, reappearing here). This narrows the
                    // race to the network round-trip of this one write,
                    // rather than eliminating it outright — a fully atomic
                    // fix needs a backend remove-these-entries command
                    // running under the reducer's single-writer lock, not a
                    // client-side read-filter-write; deferred given how
                    // narrow the remaining window is (needs a third
                    // concurrent reuse call specifically inside it).
                    const current = this.meta()?.[META_PENDING_OPEN_FILES];
                    const remaining = Array.isArray(current)
                        ? current.filter((p) => !done.has(pendingEntryKey(p)))
                        : [];
                    return this.persistMeta({ [META_PENDING_OPEN_FILES]: remaining });
                });
            });
        });

        // Projections from the slice's slot cell. Reading sliceVersionAtom
        // creates the Solid dependency that makes these re-evaluate.
        //
        // Wrapped in `useBlockAtom` (which calls createRoot under the hood) —
        // a bare createMemo here would be created in the constructor's
        // non-reactive scope. It'd compute its initial value but downstream
        // subscribers (createEffect in editor-view) wouldn't reliably re-run
        // when the source signals change. Same fix as the zoomAtom in
        // PR #1084 — see that comment for context.
        this.tabsAtom = useBlockAtom(blockId, "editor-tabs-list", () =>
            createMemo<EditorTab[]>(() => {
                this.sliceVersionAtom();
                return snapshot(this.blockId)?.tabs ?? [];
            }),
        );
        this.activeIdAtom = useBlockAtom(blockId, "editor-tabs-active-id", () =>
            createMemo<string | null>(() => {
                this.sliceVersionAtom();
                return snapshot(this.blockId)?.activeTabId ?? null;
            }),
        );
        this.activeTabAtom = useBlockAtom(blockId, "editor-tabs-active-tab", () =>
            createMemo<EditorTab | null>(() => {
                const id = this.activeIdAtom();
                const tabs = this.tabsAtom();
                return tabs.find((t) => t.id === id) ?? null;
            }),
        );

        // Derived: per-active-tab signals. Existing consumers see the same
        // shape as before — they just track whichever tab is active.
        this.filePathAtom = () => this.activeTabAtom()?.filePath ?? "";
        this.languageAtom = () => this.activeTabAtom()?.language ?? "";
        this.dirtyAtom = () => this.activeTabAtom()?.dirty ?? false;
        this.readOnlyAtom = () => this.activeTabAtom()?.readOnly ?? false;
        this.errorAtom = () => this.activeTabAtom()?.loadError ?? null;
        // "Loading" is true between OpenFile and TabContentLoaded — i.e. the
        // active tab exists but its content hasn't arrived yet.
        // MEMOIZED, deliberately — a bare arrow function here caused the
        // editor to silently DISCARD the first character typed into any file.
        //
        // As a plain accessor, every caller that read `loadingAtom()`
        // subscribed to `activeTabAtom()` — the whole tab OBJECT — rather than
        // to this boolean. `editor-view.tsx`'s "rebuild CodeMirror on tab
        // change" effect reads it, so ANY mutation of the active tab re-ran
        // that effect, even when `loading` was false both before and after.
        //
        // The first edit does exactly that: `onContentChange()` dispatches
        // MarkDirty — guarded by `if (!this.dirtyAtom())`, so it fires only on
        // the FIRST edit — the tab object changes, the effect re-runs, and
        // CodeMirror is rebuilt from the on-disk content, throwing away the
        // character just typed along with the destroyed view. That is why the
        // symptom was "the first keystroke never appears, but the dirty marker
        // does": the model was told about the edit, the view was replaced.
        //
        // Confirmed in a live trace on CEF 152, to the millisecond:
        //   15:13:01.642  docChanged  {docLen: 1}   <- keystroke lands
        //   15:13:01.643  setupEditor {docLen: 0}   <- rebuilt from disk
        //
        // `createMemo` only propagates when the computed value actually
        // changes, so tab mutations that leave `loading` alone no longer reach
        // the effect. See
        // docs/specs/SPEC_EDITOR_FIRST_KEYSTROKE_NOT_RENDERED_2026_09_15.md.
        this.loadingAtom = useBlockAtom(blockId, "editor-tabs-loading", () =>
            createMemo<boolean>(() => {
                const tab = this.activeTabAtom();
                return tab != null && !tab.contentLoaded && tab.loadError == null && !this.gate.folderOf(tab.id);
            }),
        );

        this.contentAtom = useBlockAtom(blockId, "editor-tabs-content", () =>
            createMemo<string>(() => {
                this._contentVersion[0](); // dep on content bumps
                const id = this.activeIdAtom();
                return id ? this._contentByTab.get(id) ?? "" : "";
            }),
        );

        // Per-pane zoom (PR #1084). Wrapped in useBlockAtom (which calls
        // createRoot under the hood) — a bare createMemo here wouldn't have
        // a tracking owner and would snapshot once.
        this.zoomAtom = useBlockAtom(blockId, "editor-zoom", () => createMemo<number>(() => paneZoom(blockId, this.meta())));
        this.treeZoomAtom = useBlockAtom(blockId, "editor-tree-zoom", () => createMemo<number>(() => treeZoomOf(blockId, this.meta())));

        // Pane title — full file path of active tab, with `*` for dirty.
        // Wrap in useBlockAtom for the same reason as tabsAtom/activeIdAtom —
        // a bare createMemo in the constructor doesn't sit inside a tracking
        // owner, so block-frame subscribers reading `viewName()` wouldn't
        // always see updates when the active tab changes.
        this.viewName = useBlockAtom(blockId, "editor-view-name", () =>
            createMemo<string>(() => {
                const fp = this.filePathAtom();
                if (!fp) return t("deeplinks.views.editor");
                return this.dirtyAtom() ? `${fp} *` : fp;
            }),
        );

        this.viewText = () => [];

        // A saved Media pane opens as an Editor (the `media` alias): its meta,
        // rewritten into an Editor's, is what it restores from, and is written
        // back once (SPEC_EDITOR_REVAMP_UNIFIED_VIEWERS_2026_10_15.md §4.12.2).
        const rawMeta = this.meta() as Record<string, unknown> | undefined;
        const mediaPatch = migrateMediaMeta(rawMeta);
        if (mediaPatch) queueMicrotask(() => void this.persistMeta(mediaPatch));

        // Restore persisted tree state from block meta.
        const meta = (mediaPatch ? applyMetaPatch(rawMeta, mediaPatch) : rawMeta) as MetaType | undefined;
        this._treeExpanded[1](initialTreeExpanded(meta));
        seedTreeZoom(meta, (patch) => void this.persistMeta(patch));
        if (typeof meta?.[META_TREE_EXPANDED] !== "boolean") queueMicrotask(() => void this.persistMeta({ [META_TREE_EXPANDED]: this._treeExpanded[0]() }));
        if (meta?.[META_SHOW_HIDDEN] === true) {
            this._showHidden[1](true);
        }
        const persistedWidth = meta?.[META_TREE_WIDTH];
        if (typeof persistedWidth === "number") {
            this._treeWidth[1](clampTreeWidth(persistedWidth, Number.POSITIVE_INFINITY));
        }
        const persistedPreviewH = meta?.[META_PREVIEW_HEIGHT];
        if (typeof persistedPreviewH === "number") {
            this._previewHeight[1](clampPreviewHeight(persistedPreviewH));
        }
        if (meta?.[META_WORD_WRAP] === false) {
            this._wordWrap[1](false);
        }

        // The pane's tabs, from its block's `doctabs` record. A pane from
        // before document tabs has only `file` (the pre-tabs key): it opens
        // with that one file.
        const restored = hydrateDocTabs(meta?.[DOC_TABS_META], deserializeEditorBuffer);
        const legacyFile = meta?.[META_LEGACY_FILE];
        // A line to open `file` at, once (pane.open's `line`). Kept in the
        // meta until the loaded file uses it (takeOpenAtLine), so an editor
        // unmounted mid-load still lands there when it comes back.
        const openAt = readOpenAtLine(meta, legacyFile);
        if (openAt != null && typeof legacyFile === "string") {
            this._openAtLine = { path: canonicalizePath(legacyFile), line: openAt };
        }
        if (restored) {
            this._docTabsSaver.holds(meta?.[DOC_TABS_META]);
            dispatch(blockId, { type: "RestoreDocTabs", doc: restored, source: "hydrate" });
        } else if (typeof legacyFile === "string" && legacyFile) {
            this.openInitialFile(legacyFile, meta);
        } else if (meta?.[META_SCRATCH] === true && snapshot(blockId)?.tabs.length === 0) {
            // Widget default: open a scratch buffer when no file was persisted.
            void this.openScratch();
        }
        this._restored = restoreUnsavedText(this, this._unsavedText.left());

        this._disposeFileDrop = this.acceptDrops();

        // Reuse: pending files are handled by the reactive createEffect
        // above (covers this initial-mount case too — no separate one-shot
        // check needed here, and having both would double-open).
    }

    /** Files dropped onto the pane (SPEC_DRAG_AND_DROP_CONSOLIDATION §5.3). Returns the stop. */
    private acceptDrops(): () => void {
        return registerFileDropTarget(
            this.blockId,
            createEditorDropHook({
                // A file from this computer isn't on the host an editor there
                // reads from, and dropped text would become a local scratch.
                openFile: async (path) => {
                    if (this.connection()) return notifyDrop.cantOpen(path, "editor");
                    await this.openFile(path);
                },
                openText: async (name, content) => {
                    if (this.connection()) return notifyDrop.cantOpen(name, "editor");
                    await this.openDroppedText(name, content);
                },
                openBytes: async (file) => {
                    if (this.connection()) return notifyDrop.cantOpen(file.name || "file", "editor");
                    await this.openDroppedFile(file);
                },
                cantOpen: (name) => notifyDrop.cantOpen(name, "editor"),
            }),
        );
    }

    /** Opens the pane's initial `file` the way pane.open asked (following its folder, in a viewer, at a byte or page), once. */
    private openInitialFile(file: string, meta: MetaType | undefined): void {
        const followFolder = meta?.[META_FOLLOW_FOLDER] === true;
        const viewer = isViewerId(meta?.[META_VIEWER]) ? meta[META_VIEWER] : undefined;
        const at = readPositionMeta(meta);
        void this.openFile(file, { followFolder, viewer, ...at });
        if (followFolder || viewer || at.offset !== undefined || at.page !== undefined) {
            void this.persistMeta({ [META_FOLLOW_FOLDER]: null, [META_VIEWER]: null, ...POSITION_META_CLEARED });
        }
    }

    /** The line to put the cursor on now that `path`'s content is in the
     *  editor, once; undefined for any other file or while it is loading. */
    takeOpenAtLine(path: string | undefined): number | undefined {
        const pending = this._openAtLine;
        if (!pending || !path || this.loadingAtom() || canonicalizePath(path) !== pending.path) return undefined;
        this._openAtLine = null;
        // Used: a reload of the pane opens where the user left it instead.
        void this.persistMeta({ [META_OPEN_AT_LINE]: null });
        return pending.line;
    }

    // ── Event subscription (used by editor-view.tsx for CodeMirror state
    //    snapshot/restore + future modals) ──────────────────────────────
    onSliceEvent(handler: (event: EditorPaneEvent) => void): () => void {
        this._eventSubscribers.add(handler);
        return () => this._eventSubscribers.delete(handler);
    }

    // ── Tab actions (dispatched into the slice) ──────────────────────
    /** Open a file as a *pinned* tab (the default). Use for explicit-open
     *  paths like double-click in the tree, path-input submit, drag-drop,
     *  programmatic open. The pinned tab survives subsequent tree clicks. */
    async openFile(filePath: string, opts?: OpenFileOpts): Promise<void> {
        // The text view already showing this file takes a line now; a file that is still to load takes it when it does.
        const showingNow = !!opts?.line && (!opts.viewer || opts.viewer === "text") && this.cmViewRef.current != null && !this.loadingAtom() && canonicalizePath(this.filePathAtom() ?? "") === canonicalizePath(filePath);
        this.noteOpenPosition(filePath, opts);
        await this._openFileWithMode(filePath, "pinned", opts);
        if (showingNow) this.landOpenAtLine();
    }

    /** Remembers where `opts` asks the file to open, for the viewer that reads it (a hex offset, a PDF page, a text line). */
    private noteOpenPosition(filePath: string, opts?: OpenFileOpts): void {
        if (opts?.offset === undefined && opts?.page === undefined && !opts?.line) return;
        // A line goes to the Large text viewer by this note; the text viewer's is `_openAtLine`.
        const forLarge = !opts.viewer || opts.viewer === "large";
        setOpenPosition(this.blockId, filePath, { offset: opts.offset, page: opts.page, line: forLarge ? opts.line : undefined });
        if (opts.line && (!opts.viewer || opts.viewer === "text")) this._openAtLine = { path: canonicalizePath(filePath), line: opts.line };
    }

    /** Puts the cursor on the line a request named, in the view that shows its file now. */
    private landOpenAtLine(): void {
        const view = this.cmViewRef.current;
        const line = this.takeOpenAtLine(this.filePathAtom());
        if (view && line) view.dispatch(cursorAtLine(view.state, line));
    }

    /** Open a file as a *preview* tab (VS Code-style). Use for tree single-
     *  click: at most ONE preview tab per pane; subsequent single-clicks
     *  replace its file. Editing the preview promotes it to pinned. */
    async openFilePreview(filePath: string): Promise<void> {
        return this._openFileWithMode(filePath, "preview");
    }

    private async _openFileWithMode(filePath: string, mode: "preview" | "pinned", opts?: OpenFileOpts): Promise<void> {
        const canonical = canonicalizePath(filePath);
        // If a load is already in flight for this path, we still need to
        // honor a preview→pinned transition (rapid dbl-click on a tree
        // row: the single-click added canonical to _loadingPaths, then
        // the dblclick's pinned-open would early-return and never pin).
        // Dispatch OpenFile so the slice runs the pin-if-existing logic,
        // then bail (the RPC's continuation will populate content as
        // usual).
        // Opened again later than that, the file is read afresh: the read under way may be stuck.
        if (Date.now() - (this._loadingPaths.get(canonical) ?? -Infinity) < DOUBLE_CLICK_MS) {
            const events = dispatch(this.blockId, {
                type: "OpenFile",
                path: filePath,
                language: detectLanguage(filePath),
                mode,
                source: "user",
            });
            // A media open while the file is still loading still follows.
            const hit = events.find((e) => e.type === "TabOpened" || e.type === "TabActivated");
            if (opts?.followFolder && hit && (hit.type === "TabOpened" || hit.type === "TabActivated")) {
                dispatch(this.blockId, { type: "SetFollowFolder", tabId: hit.tabId, follow: true, source: "system" });
            }
            return;
        }
        this._loadingPaths.set(canonical, Date.now());
        const followFolder = opts?.followFolder === true;

        // Dispatch OpenFile. The slice either activates an existing tab (and
        // emits only TabActivated) or appends a new one (TabOpened +
        // TabActivated). Pass the *mapped* language (detectLanguage) — the
        // slice's bare `deriveLanguage` returns raw extensions, which
        // downstream lookups (loadLanguage in editor-view, LSP support
        // table) don't recognize.
        const events = dispatch(this.blockId, {
            type: "OpenFile",
            path: filePath,
            language: detectLanguage(filePath),
            mode,
            source: "user",
        });

        // Find the tab id (just-opened or pre-existing).
        const opened = events.find(
            (e) => e.type === "TabOpened" || e.type === "TabActivated",
        );
        if (!opened || (opened.type !== "TabOpened" && opened.type !== "TabActivated")) {
            this._loadingPaths.delete(canonical);
            return;
        }
        const tabId = opened.tabId;
        if (followFolder) dispatch(this.blockId, { type: "SetFollowFolder", tabId, follow: true, source: "system" });
        if (opts?.viewer && isViewerId(opts.viewer)) {
            const tab = snapshot(this.blockId)?.tabs.find((t) => t.id === tabId);
            // Never over unsaved text: the viewer that replaces it keeps no buffer (the user's own "Reopen with" refuses too).
            if (tab?.viewerOverride !== opts.viewer && !tab?.dirty) {
                dispatch(this.blockId, { type: "SetTabViewer", tabId, viewer: opts.viewer, override: true, source: "system" });
                this._contentByTab.delete(tabId);
            }
        }

        // If the slice considers content loaded for this tab AND we have it
        // in the view-local cache, we're done. The slice's contentLoaded
        // flag is the source of truth: it's reset to false when a preview
        // tab's file is swapped (same tabId, different path) so we
        // correctly force a reload in that case.
        const sliceTab = snapshot(this.blockId)?.tabs.find((t) => t.id === tabId);
        if (sliceTab?.contentLoaded && this._contentByTab.has(tabId)) {
            this._loadingPaths.delete(canonical);
            return;
        }
        // Stale view-local content (preview-swap left it behind) — evict
        // so the about-to-fire RPC populates the new file's content.
        this._contentByTab.delete(tabId);
        dispatch(this.blockId, { type: "TabLoadStarted", tabId, source: "system" });
        try {
            const hash = await this._loadFileIntoTab(tabId, filePath);
            if (hash !== null) {
                // Backwards-compat: persist the active file path under the
                // legacy meta key so a downgrade (or a Phase 1C-less build)
                // restores it. The 1C saga replaces this with the full
                // editor:tabs persistence. Not a dropped file's: it is gone
                // after a restart.
                if (!isDroppedPath(canonical)) await this.persistMeta({ [META_LEGACY_FILE]: filePath });
                this._syncWatch(tabId, canonical);
            }
        } finally {
            this._loadingPaths.delete(canonical);
        }
    }

    /** The SSH connection this editor's files are on (block meta
     *  `connection`, set when Files opens a file on a host); "" for this
     *  computer. Remote terminals spec §6.3. */
    connection(): string {
        const c = this.meta?.()?.["connection"];
        return isSshConnection(c) ? String(c).trim() : "";
    }

    /** Where a request for `tabId`'s file runs: the host, and this pane for
     *  ssh's prompts; a scratch tab's file is always on this computer. */
    private on(tabId?: string): { connection?: string; block_id?: string } {
        const c = this.connection();
        const scratch = tabId != null && snapshot(this.blockId)?.tabs.find((t) => t.id === tabId)?.isScratch;
        return c && !scratch ? { connection: c, block_id: this.blockId } : {};
    }

    /** Fetch `filePath`'s current disk content via RPC and apply it to
     *  `tabId`'s view-local buffer + slice state. Shared by the initial-open
     *  path (`_openFileWithMode`) and the live-reload path
     *  (`_handleExternalFileChanged`) — same fetch/sniff/hash/dispatch
     *  sequence either way, just triggered differently.
     *
     *  When `skipIfHashMatches` is given and the freshly-read content hashes
     *  the same, the buffer/dispatch are skipped entirely (no-op reload) —
     *  this is what suppresses a self-triggered echo from our own
     *  `writeeditorfile` save also tripping the fs watcher, and avoids
     *  redundant re-renders on a metadata-only touch.
     *
     *  A tab holding unsaved text is left alone, whatever the file now says:
     *  only `replaceUnsaved` (the user's Reload) reads over it. It can gain
     *  that text while the read is on its way (a reload of the page puts it back).
     *
     *  Returns the new contentHash on success, or null if the load failed,
     *  was refused (binary/oversized), or the tab's path moved out from
     *  under us mid-fetch. */
    private async _loadFileIntoTab(
        tabId: string,
        filePath: string,
        opts?: { skipIfHashMatches?: string; keepEdits?: boolean; replaceUnsaved?: boolean },
    ): Promise<string | null> {
        const canonical = canonicalizePath(filePath);
        const load = this._loads.begin(tabId, canonical);
        /** The tab, while it still shows this file: a preview tab keeps its id when another file replaces the one in it. */
        const showing = () => snapshot(this.blockId)?.tabs.find((t) => t.id === tabId && t.filePath === canonical);
        const wanted = () => showing() !== undefined;
        /** When the tab holds unsaved text this load must leave: the hash of what that text was started from. */
        const unsaved = () => {
            const tab = opts?.replaceUnsaved ? undefined : snapshot(this.blockId)?.tabs.find((t) => t.id === tabId);
            return tab?.dirty && tab.contentLoaded ? tab.contentHash : undefined;
        };
        try {
            // Probe before reading (§4.2): one stat and 8 KB on srv decide the
            // viewer, so a binary file is never downloaded into CodeMirror.
            // This computer's files only; a scratch buffer is always text.
            const tabAtStart = snapshot(this.blockId)?.tabs.find((t) => t.id === tabId);
            if (isDroppedPath(canonical)) return this._loadDroppedIntoTab(tabId, canonical, opts);
            let allowBinaryText = false;
            if (!this.on(tabId).connection && !tabAtStart?.isScratch) {
                const probe = await askThroughCuts(() => RpcApi.FileProbeCommand(TabRpcClient, { path: filePath }), wanted);
                const tabNow = showing();
                if (!tabNow) return null;
                if (this._keptEdits(tabId, load, opts)) return null;
                const kept = unsaved();
                if (kept !== undefined) return kept;
                // The viewer is chosen from the probe `reprobe` kept, which still knows a file found too wide for the
                // Text viewer: the raw probe would send a changed wide-first-line file back to Text, read it whole,
                // and have it refused again, on every change of a growing log.
                const merged = this.viewerTabs.reprobe(tabId, probe as FileProbe, canonical);
                const viewer = chooseViewer(merged, tabNow.viewerOverride);
                if (tabNow.viewer !== viewer) dispatch(this.blockId, { type: "SetTabViewer", tabId, viewer, source: "system" });
                if (viewer !== "text") {
                    this._loads.show(tabId, load, "");
                    return this._markViewerLoaded(tabId, `probe:${probe.size}:${probe.mtime}`, opts);
                }
                // "Open as text anyway" on a binary file: show its bytes.
                allowBinaryText = isBinaryProbe(merged);
            }

            const read = () =>
                RpcApi.ReadEditorFileCommand(
                    TabRpcClient,
                    { path: filePath, ...this.on(tabId) },
                    // Over ssh, which may first ask the user something.
                    this.on(tabId).connection ? { timeout: 180_000 } : undefined
                );
            const result = await askThroughCuts(read, wanted);
            const content = editorText(result?.content);

            // Re-check the slice: the tab's path may have been swapped out
            // from under us (preview-swap, or the tab closed) while this RPC
            // was in flight. Without this check we'd write THIS file's
            // content into a tab now showing a DIFFERENT file. Validate
            // by canonicalized path because the slice canonicalizes too.
            if (!wanted()) return null;
            if (this._keptEdits(tabId, load, opts)) return null;
            const kept = unsaved();
            if (kept !== undefined) return kept;

            const refused = refuseContent(this._refusalHost(), tabId, canonical, content, allowBinaryText, opts);
            if (refused !== undefined) {
                this._loads.show(tabId, load, this._contentByTab.get(tabId) ?? "");
                return refused;
            }
            const hash = await sha256Hex(content);
            // Also for the same text: its line endings or encoding may be what changed.
            this._rememberEncoding(tabId, result);
            if (opts?.skipIfHashMatches !== undefined && opts.skipIfHashMatches === hash) {
                return hash;
            }
            if (this._keptEdits(tabId, load, opts)) return null; // typed while the hash was computed

            this._loads.show(tabId, load, content);
            this._contentByTab.set(tabId, content);
            this._contentVersion[1]((v) => v + 1);

            dispatch(this.blockId, {
                type: "TabContentLoaded",
                tabId,
                contentHash: hash,
                readOnly: result?.read_only ?? false,
                source: "system",
            });
            return hash;
        } catch (e: unknown) {
            if (unsaved() !== undefined || !wanted() || this._loads.overtaken(tabId, load)) return null;
            const message = e instanceof Error ? e.message : String(e);
            dispatch(this.blockId, {
                type: "TabContentLoadFailed",
                tabId,
                error: message,
                source: "system",
            });
            return null;
        }
    }

    /** True when what a read brings must be dropped: a later read is already shown, the tab's text was typed since the
     *  read began, or (`keepEdits`) it is unsaved. Typed text stays, and the person is asked Reload or Keep mine. */
    private _keptEdits(tabId: string, load: Load, opts?: { keepEdits?: boolean }): boolean {
        if (this._loads.overtaken(tabId, load)) return true;
        const tab = snapshot(this.blockId)?.tabs.find((t) => t.id === tabId);
        if (!tab || (!(opts?.keepEdits && tab.dirty) && !this._loads.typedSince(tabId, load))) return false;
        void this.diskConflicts.noteChange(tab);
        return true;
    }

    /** Handler for `editor:file_changed` MPS events. Reloads every open tab
     *  in this pane pointing at the changed path — but only if it's clean.
     *  A dirty tab is never auto-clobbered: it asks Reload or Keep mine. A
     *  removed file marks its tabs deleted; there is nothing to reload. */
    private async _handleExternalFileChanged(rawPath: string, removed?: boolean): Promise<void> {
        const canonical = canonicalizePath(rawPath);
        const tabs = snapshot(this.blockId)?.tabs ?? [];
        for (const tab of tabs) {
            if (canonicalizePath(tab.filePath) !== canonical) continue;
            if (removed) {
                this.diskConflicts.noteGone(tab);
                continue;
            }
            await this.diskConflicts.fileReturned(tab.id);
            if (snapshot(this.blockId)?.tabs.find((t) => t.id === tab.id)?.dirty) {
                void this.diskConflicts.noteChange(tab);
                continue;
            }
            if (this._loadingPaths.has(canonical)) continue; // a load is already in flight for this path
            await this._loadFileIntoTab(tab.id, tab.filePath, { skipIfHashMatches: tab.contentHash, keepEdits: true });
        }
    }

    private _reconnectHost(): ReconnectHost {
        return {
            blockId: this.blockId,
            watched: () => [...this._watchedPathByTab.values()],
            changed: (path, gone) => this._handleExternalFileChanged(path, gone),
        };
    }

    /** Sync the backend watch registration for `tabId` to `canonicalPath`.
     *  No-op if already watching that exact path (covers repeat loads of an
     *  unchanged tab). Unwatches the previous path first when it differs
     *  (preview-tab file swap: same tabId, new file). */
    _syncWatch(tabId: string, canonicalPath: string): void {
        // A host's files aren't watched (this computer's watcher can't see
        // them); reopening the file shows changes made there.
        if (this.connection() || isDroppedPath(canonicalPath)) return;
        const prev = this._watchedPathByTab.get(tabId);
        if (prev === canonicalPath) return;
        if (prev) {
            void RpcApi.UnwatchEditorFileCommand(TabRpcClient, { path: prev, block_id: this.blockId }).catch(() => {});
        }
        this._watchedPathByTab.set(tabId, canonicalPath);
        void RpcApi.WatchEditorFileCommand(TabRpcClient, { path: canonicalPath, block_id: this.blockId }).catch(() => {});
    }

    /** Stop watching whatever path `tabId` was registered under, if any.
     *  Called on tab close and pane dispose. */
    private _unwatchTab(tabId: string): void {
        this._loads.forget(tabId);
        this.diskConflicts.forget(tabId);
        const prev = this._watchedPathByTab.get(tabId);
        if (!prev) return;
        this._watchedPathByTab.delete(tabId);
        void RpcApi.UnwatchEditorFileCommand(TabRpcClient, { path: prev, block_id: this.blockId }).catch(() => {});
    }

    /** Re-sync the watch registration after an in-app rename (`renameFile`).
     *  The slice's `RenameFile` command updates a tab's `filePath` in place
     *  (same tabId), but that leaves the backend still watching the OLD path
     *  — which no longer exists after the rename — and never registers the
     *  new one, silently breaking live-reload for that tab. Looks up the
     *  tab by its (already-updated) new path and re-points the watch if it
     *  was being watched under the old one. No-op for a tab that never
     *  finished loading (never got a watch registered in the first place). */
    _resyncWatchAfterRename(oldPath: string, newPath: string): void {
        const oldCanon = canonicalizePath(oldPath);
        const newCanon = canonicalizePath(newPath);
        const tab = snapshot(this.blockId)?.tabs.find((t) => t.filePath === newCanon);
        if (!tab || this._watchedPathByTab.get(tab.id) !== oldCanon) return;
        this._syncWatch(tab.id, newCanon);
    }

    /** Close a tab. One with unsaved changes asks first (the view's
     *  `confirmDirtyClose`); closing it then discards them. */
    closeTab(tabId: string): void {
        const events = dispatch(this.blockId, { type: "CloseTab", tabId, source: "user" });
        if (!events.some((e) => e.type === "RequestDirtyConfirm")) return;
        const tab = snapshot(this.blockId)?.tabs.find((t) => t.id === tabId);
        if (tab && this.confirmDirtyClose) {
            this.confirmDirtyClose(tab, () => void dispatch(this.blockId, { type: "CloseTab", tabId, force: true, source: "user" }));
        }
    }

    switchTab(tabId: string): void {
        dispatch(this.blockId, { type: "SwitchTab", tabId, source: "user" });
    }

    /** The next or previous tab, wrapping (Ctrl+Tab, Ctrl+PageDown). */
    cycleTab(delta: number): void {
        dispatch(this.blockId, { type: "CycleTab", delta, source: "user" });
    }

    /** Read the active tab's file if it hasn't been (a tab restored from
     *  the block, or reopened); a restored one in a protected macOS folder waits (see `gate`). */
    private _ensureActiveLoaded(restoredOnly = false): void {
        const tab = snapshot(this.blockId)?.tabs.find((t) => t.id === snapshot(this.blockId)?.activeTabId);
        if (tab && this._restored.delete(tab.id)) void checkRestored(this, tab);
        if (!tab || tab.contentLoaded || tab.loadError != null || this.gate.folderOf(tab.id)) return;
        const canonical = canonicalizePath(tab.filePath);
        if (this._loadingPaths.has(canonical)) return;
        this._loadingPaths.set(canonical, Date.now());
        void (restoredOnly ? this.gate.holdIfProtected(tab.id, tab.filePath) : Promise.resolve(false))
            .then((held) => (held ? null : this._loadFileIntoTab(tab.id, tab.filePath)))
            .then((hash) => {
                if (hash != null) this._syncWatch(tab.id, canonical);
            })
            .finally(() => this._loadingPaths.delete(canonical));
    }

    /** "Try again" on a file that could not be read. */
    async tryLoadAgain(): Promise<void> {
        const tab = this.activeTabAtom();
        if (tab && !tab.contentLoaded) await this._openFileWithMode(tab.filePath, tab.isPreview ? "preview" : "pinned");
    }

    reopenLastClosed(): void {
        dispatch(this.blockId, { type: "ReopenLastClosed", source: "user" });
    }

    /** Called by CodeMirror's updateListener on every change. Updates the
     *  view-local content Map and dispatches MarkDirty on the first transition
     *  from clean → dirty. (The slice no-ops MarkDirty on already-dirty.) */
    onContentChange(content: string): void {
        const tabId = this.activeIdAtom();
        if (!tabId) return;
        this._contentByTab.set(tabId, content);
        this._unsavedText.changed();
        // No content-version bump here — CodeMirror is the source of truth
        // for the live buffer; contentAtom doesn't need to re-fire on every
        // keystroke (that would defeat CodeMirror's incremental rendering).
        if (!this.dirtyAtom()) {
            dispatch(this.blockId, {
                type: "MarkDirty",
                tabId,
                source: "cm-update",
            });
        }
    }

    /** Capture a read's encoding so save can round-trip it. */
    private _rememberEncoding(tabId: string, result: CommandReadEditorFileResult | undefined | null): void {
        if (result) this._encodingByTab.set(tabId, encodingRead(result));
    }

    /** `overwrite`: the file changed on disk and the person chose to keep their edits. */
    saveFile(opts?: { overwrite?: boolean }): Promise<void> {
        return saveTab(this._saveHost(), opts);
    }

    /** "Save and continue": see `saveUnsavedTabs`. */
    saveUnsaved(): Promise<string | null> {
        return saveUnsavedTabs(this._saveHost(), (tabId) => this.switchTab(tabId));
    }

    private _saveHost(): SaveHost {
        return {
            blockId: this.blockId,
            activeTab: () => this.activeTabAtom(),
            text: (tabId) => this._contentByTab.get(tabId),
            on: (tabId) => this.on(tabId),
            encodingFor: (tabId) => encodingToWrite(this._encodingByTab.get(tabId)),
            decodedWithErrors: (tabId) => this._encodingByTab.get(tabId)?.hadDecodeErrors ?? false,
            diskConflicts: this.diskConflicts,
            report: (action, e) => this.reportFileOpError(action, e),
            showSaved: async (tabId, path) => {
                await this._loadFileIntoTab(tabId, path, { keepEdits: true });
                // The read can wait for the connection: the tab may be closed by now.
                if (!snapshot(this.blockId)?.tabs.some((t) => t.id === tabId && t.filePath === canonicalizePath(path))) return;
                await this.persistMeta({ [META_LEGACY_FILE]: path });
                this._syncWatch(tabId, canonicalizePath(path));
            },
        };
    }

    // ── Scratch buffer ──────────────────────────────────────────────────

    /** Open (or focus) a scratch buffer. Called from the constructor when
     *  editor:scratch is true and no other file is open (`reuseExisting`
     *  true — idempotency guard, in case that path ever fires twice), and
     *  from the "+" button (`reuseExisting` false — a user clicking "+"
     *  always wants a genuinely new tab, same as any other tabbed UI;
     *  silently re-activating the pane's existing scratch tab there reads
     *  as "+ does nothing" when that tab is already the active one). */
    async openScratch(reuseExisting: boolean = true): Promise<string | undefined> {
        // A scratch buffer is a file on this computer: not in an editor on a
        // host, whose reads and saves go there.
        if (this.connection()) return undefined;
        if (reuseExisting) {
            // Reuse an existing scratch tab if one is already open in this pane.
            const existing = snapshot(this.blockId)?.tabs.find((t) => t.isScratch);
            if (existing) {
                dispatch(this.blockId, { type: "SwitchTab", tabId: existing.id, source: "system" });
                return existing.id;
            }
        }
        try {
            // Exclude scratch files already open in any editor pane so that
            // two panes never share the same backing scratch file.
            const excludeIds = getAllActiveScratchIds();
            const result = await RpcApi.CreateScratchFileCommand(TabRpcClient, {
                exclude_scratch_ids: excludeIds.length > 0 ? excludeIds : undefined,
            });
            const events = dispatch(this.blockId, {
                type: "OpenScratch",
                filePath: result.file_path,
                scratchId: result.scratch_id,
                displayName: result.display_name,
                // Plain-text scratch: an untitled buffer is for typing, not a
                // markdown doc. The backing file is `.md` on disk (persistence
                // detail), but treating the tab as markdown made the new
                // styled-preview feature open a fresh scratch as a blank
                // rendered pane. "text" → editable, no syntax-render. The user
                // can Save As `.md` to get markdown behavior.
                language: "text",
                source: "system",
            });
            const opened = events.find((e) => e.type === "TabOpened" || e.type === "TabActivated");
            if (!opened || (opened.type !== "TabOpened" && opened.type !== "TabActivated")) return undefined;
            const tabId = opened.tabId;
            // Read the actual on-disk content — the backend may have returned a
            // reused scratch file that already has content from a prior session.
            // Seeding "" here would clobber that content on the next Ctrl+S.
            // Marked as loading, so the restore path doesn't read it too.
            const scratchCanon = canonicalizePath(result.file_path);
            this._loadingPaths.set(scratchCanon, Date.now());
            const fileResult = await askThroughCuts(() => RpcApi.ReadEditorFileCommand(TabRpcClient, { path: result.file_path }))
                .catch((e: unknown) => {
                    dispatch(this.blockId, { type: "TabContentLoadFailed", tabId, error: e instanceof Error ? e.message : String(e), source: "system" });
                    throw e;
                })
                .finally(() => this._loadingPaths.delete(scratchCanon));
            const content = editorText(fileResult?.content);
            this._contentByTab.set(tabId, content);
            this._rememberEncoding(tabId, fileResult);
            this._contentVersion[1]((v) => v + 1);
            const hash = content === "" ? "" : await sha256Hex(content);
            dispatch(this.blockId, {
                type: "TabContentLoaded",
                tabId,
                contentHash: hash,
                readOnly: false,
                source: "system",
            });
            return tabId;
        } catch {
            // Scratch creation failed — editor opens in empty state, user can
            // open a file manually.
            return undefined;
        }
    }

    /** A dropped file with no host path: its text in a new untitled tab,
     *  unsaved, so Save As chooses where it goes. */
    async openDroppedText(name: string, content: string): Promise<void> {
        if (sniffUnopenable(content)) {
            notifyDrop.cantOpen(name, "editor");
            return;
        }
        const tabId = await openEmptyScratch(
            () => this.openScratch(false),
            (id) => this._contentByTab.get(id),
        );
        if (!tabId) {
            notifyDrop.cantOpen(name, "editor");
            return;
        }
        this._contentByTab.set(tabId, content);
        this._contentVersion[1]((v) => v + 1);
        dispatch(this.blockId, { type: "MarkDirty", tabId, source: "system" });
    }

    /** Promote the Untitled tab `tabId` (default: the one in front) to a real path
     *  (Save As). Answers why it failed, or null; `report: false` when the caller
     *  shows that itself (the tab's name box) rather than the pane's error line. */
    saveFileAs(destPath: string, report = true, tabId?: string): Promise<string | null> {
        return saveScratchAs(this._saveHost(), destPath, report, tabId);
    }

    // ── File tree mutations ─────────────────────────────────────────────

    /** Log + surface a file-tree mutation failure as a toast. Every RPC in this
     *  section previously only console.error'd on failure — from the user's
     *  perspective a rejected rename/create/delete looked exactly like a
     *  no-op (the inline input just closes, nothing else happens, no
     *  explanation). This is the one place all four converge so the fix
     *  can't be forgotten on the next handler added here. */
    private reportFileOpError(action: string, e: unknown): void {
        const message = e instanceof Error ? e.message : String(e);
        console.error(`[editor] ${action} failed: ${message}`);
        pushNotification({
            icon: "fa-triangle-exclamation",
            title: FILE_OP_FAILED[action]?.() ?? t("editorModel.actionFailed", { action }),
            message,
            timestamp: new Date().toISOString(),
            type: "error",
            expiration: Date.now() + 8000,
        });
    }

    /** Rename a file or folder from the tree. Open tabs on it, and inside it, follow
     *  (editor-tab-rename.ts); a refusal is shown as a notice. */
    async renameFile(path: string, newName: string): Promise<void> {
        const problem = await renameOnDisk(this, path, newName);
        if (problem) this.reportFileOpError("Rename", new Error(problem));
    }

    /** Delete a file or folder, closing any open tabs that were pointing to it.
     *
     *  The caller is responsible for showing a confirmation UI. `confirmNeeded` receives a `proceed` callback — call it to execute
     *  the delete; not calling it aborts. */
    async deleteFile(
        path: string,
        recursive: boolean,
        confirmNeeded: (proceed: () => void) => void,
    ): Promise<void> {
        const doDelete = async () => {
            try {
                await RpcApi.DeleteEditorFileCommand(TabRpcClient, { path, recursive });
                const canon = canonicalizePath(path);
                for (const tab of snapshot(this.blockId)?.tabs ?? []) {
                    const tabCanon = canonicalizePath(tab.filePath);
                    if (tabCanon === canon || tabCanon.startsWith(canon + "/") || tabCanon.startsWith(canon + "\\")) {
                        dispatch(this.blockId, { type: "CloseTab", tabId: tab.id, force: true, source: "system" });
                    }
                }
                const parentPath = path.replace(/[/\\][^/\\]*$/, "") || path;
                const entryName = path.split(/[/\\]/).pop() ?? "";
                this.treeModel.removeEntryOptimistic(parentPath, entryName);
            } catch (e: unknown) {
                this.reportFileOpError("Delete", e);
            }
        };

        confirmNeeded(() => void doDelete());
    }

    /** Create an empty file in the tree. Opens it as a preview tab on success. */
    async createFile(parentPath: string, name: string): Promise<void> {
        try {
            const result = await RpcApi.CreateEditorFileCommand(TabRpcClient, { parent_path: parentPath, name });
            this.treeModel.addEntryOptimistic(parentPath, { name, is_dir: false, is_symlink: false });
            await this.openFilePreview(result.file_path);
        } catch (e: unknown) {
            this.reportFileOpError("Create file", e);
            throw e;
        }
    }

    /** Create a directory in the tree. Ensures it's visible. */
    async createDir(parentPath: string, name: string): Promise<void> {
        try {
            await RpcApi.CreateEditorDirCommand(TabRpcClient, { parent_path: parentPath, name });
            this.treeModel.addEntryOptimistic(parentPath, { name, is_dir: true, is_symlink: false });
        } catch (e: unknown) {
            this.reportFileOpError("Create folder", e);
            throw e;
        }
    }

    /** Show a path in the computer's file manager through `fs.reveal` (as the Files pane does): refusals are shown, a remote file is refused. */
    async revealInExplorer(path: string): Promise<void> {
        if (this.connection()) return this.reportFileOpError(revealInFileManagerLabel(), new Error(t("editorModel.fileOnHost", { host: this.connection() })));
        try {
            await letNextWindowComeForward();
            await RpcApi.FsRevealCommand(TabRpcClient, { path, block_id: this.blockId });
        } catch (e: unknown) {
            this.reportFileOpError(revealInFileManagerLabel(), e);
        }
    }

    /** Open the folder in a terminal pane (split right of the current pane). */
    async openInTerminal(folderPath: string): Promise<void> {
        try {
            await RpcApi.PaneOpenCommand(TabRpcClient, {
                view: "term",
                cwd: folderPath,
                split_direction: "right",
                split_reference_block_id: this.blockId,
            }, {});
        } catch {
            // Opening beside is best-effort: fail silently.
        }
    }

    /** Open a file in a new editor pane, split right of the current one.
     *  Same pane.open mechanism as openInTerminal above, just view:"editor" +
     *  file instead of view:"term" + cwd. See
     *  docs/specs/SPEC_EDITOR_FILE_TREE_OPEN_ACTIONS_2026_07_12.md. */
    async openToTheSide(filePath: string): Promise<void> {
        try {
            await RpcApi.PaneOpenCommand(TabRpcClient, {
                view: "editor",
                file: filePath,
                split_direction: "right",
                split_reference_block_id: this.blockId,
            }, {});
        } catch {
            // Best-effort, same as openInTerminal.
        }
    }

    /** Open a file in a new editor pane inside a brand-new app tab
     *  (editor-open.ts's openFileInNewTab says why it is built by hand). */
    async openInNewTab(filePath: string): Promise<void> {
        await openFileInNewTab(filePath);
    }

    // ── Tree state (unchanged from Phase 1A of file-tree spec) ─────────
    async toggleTreeExpanded(): Promise<void> {
        const next = !this._treeExpanded[0]();
        this._treeExpanded[1](next);
        await this.persistMeta({ [META_TREE_EXPANDED]: next });
    }

    async toggleShowHidden(): Promise<void> {
        const next = !this._showHidden[0]();
        this._showHidden[1](next);
        await this.persistMeta({ [META_SHOW_HIDDEN]: next });
    }

    async toggleWordWrap(): Promise<void> {
        const next = !this._wordWrap[0]();
        this._wordWrap[1](next);
        await this.persistMeta({ [META_WORD_WRAP]: next });
    }

    /** Right-click menu items for the editor's own body (the CodeMirror
     *  area) — surfaced by blockframe.tsx's onBodyContextMenu ahead of the
     *  generic pane actions (magnify/close). Context-specific to this view,
     *  same extension point sysinfo/browser/agent use for their own toggles. */
    getBodyContextMenuItems(): ContextMenuItem[] {
        return [
            {
                label: t("editorModel.wordWrap"),
                type: "checkbox",
                checked: this.wordWrapAtom(),
                click: () => void this.toggleWordWrap(),
            },
            { type: "separator" },
            { label: t("editorEmpty.openRemote"), icon: MENU_ICON.remote, click: () => this.setOpenFromRemote(true) },
        ];
    }

    /** Shows or hides the "Open from remote…" picker. */
    setOpenFromRemote(open: boolean): void {
        this._openFromRemote[1](open);
    }

    /** Opens `path` on `host` (open-from-remote.ts), from the picker. */
    openFromRemote(host: string, path: string): Promise<void> {
        return openRemoteFile(this, host, path);
    }

    /** `width` is the tree's at 100%; `zoom` is the tree's level while it is dragged: the column is drawn at least TREE_WIDTH_MIN wide. */
    setTreeWidth(width: number, zoom = 1): void {
        this._treeWidth[1](clampTreeWidth(width, zoom));
    }

    async commitTreeWidth(): Promise<void> {
        await this.persistMeta({ [META_TREE_WIDTH]: this._treeWidth[0]() });
    }

    editorMode(): EditorMode {
        void this._tabModesVersion[0](); // reactive dependency
        const tabId = this.activeIdAtom();
        if (!tabId) return "source";
        const stored = this._tabModes.get(tabId);
        if (stored !== undefined) return stored;
        return this.activeTabAtom()?.language === "markdown" ? "preview" : "source";
    }

    setEditorMode(mode: EditorMode): void {
        const tabId = this.activeIdAtom();
        if (!tabId) return;
        this._tabModes.set(tabId, mode);
        this._tabModesVersion[1]((v) => v + 1);
    }

    toggleEditorMode(): void {
        this.setEditorMode(this.editorMode() === "preview" ? "source" : "preview");
    }

    setPreviewHeight(height: number): void {
        this._previewHeight[1](clampPreviewHeight(height));
    }

    async commitPreviewHeight(): Promise<void> {
        await this.persistMeta({ [META_PREVIEW_HEIGHT]: this._previewHeight[0]() });
    }

    private async persistMeta(meta: Record<string, unknown>): Promise<void> {
        try {
            await this.ctx.setMeta(meta);
        } catch {
            // Persistence failure isn't fatal — in-memory signal still drives
            // the current pane's behavior. On reopen, the previous persisted
            // value (or default) wins.
        }
    }

    // ── Viewers (SPEC_EDITOR_REVAMP_UNIFIED_VIEWERS_2026_10_15.md §4) ──

    /** The viewer showing the tab in front; "text" until its file is probed. */
    activeViewer(): ViewerId {
        const v = this.activeTabAtom()?.viewer;
        return isViewerId(v) ? v : "text";
    }

    /** "Reopen with…": show `tabId`'s file in `viewer`, and keep that choice.
     *  A text buffer with unsaved changes stays text. */
    reopenWith(tabId: string, viewer: ViewerId): void {
        const tab = snapshot(this.blockId)?.tabs.find((t) => t.id === tabId);
        if (!tab || (tab.viewer ?? "text") === viewer || tab.dirty) return;
        this._contentByTab.delete(tabId);
        this._contentVersion[1]((v) => v + 1);
        dispatch(this.blockId, { type: "SetTabViewer", tabId, viewer, override: true, source: "user" });
    }

    setFollowFolder(tabId: string, follow: boolean): void {
        dispatch(this.blockId, { type: "SetFollowFolder", tabId, follow, source: "user" });
    }

    /** The tab shows another file (follow-folder, `[` / `]`); it reads it. */
    retargetTab(tabId: string, newPath: string): void {
        const events = dispatch(this.blockId, { type: "RetargetTab", tabId, newPath, source: "system" });
        if (events.some((e) => e.type === "TabActivated" && e.tabId === tabId)) this._contentByTab.delete(tabId);
    }

    /** A dropped file with no host path that isn't text: shown from its
     *  bytes (an image, a video), else the info card. */
    async openDroppedFile(file: File): Promise<void> {
        await this.openFile(rememberDropped(file));
    }

    private _loadDroppedIntoTab(tabId: string, path: string, opts?: { skipIfHashMatches?: string }): string | null {
        const file = droppedFileOf(path);
        if (!file) {
            const error = t("editorModel.droppedGone");
            dispatch(this.blockId, { type: "TabContentLoadFailed", tabId, error, source: "system" });
            return null;
        }
        const tab = snapshot(this.blockId)?.tabs.find((t) => t.id === tabId);
        const viewer = viewerForDropped(file.name, file.type, tab?.viewerOverride);
        if (tab?.viewer !== viewer) dispatch(this.blockId, { type: "SetTabViewer", tabId, viewer, source: "system" });
        return this._markViewerLoaded(tabId, `dropped:${file.size}:${file.lastModified}`, opts);
    }

    private _refusalHost() {
        return {
            blockId: this.blockId,
            viewerTabs: this.viewerTabs,
            report: (action: string, e: Error) => this.reportFileOpError(action, e),
            markViewerLoaded: (tabId: string, hash: string, opts?: { skipIfHashMatches?: string }) => this._markViewerLoaded(tabId, hash, opts),
        };
    }

    /** A non-text viewer's tab is loaded once its viewer is chosen: the
     *  viewer fetches the bytes. Read-only, so save never writes it. */
    private _markViewerLoaded(tabId: string, hash: string, opts?: { skipIfHashMatches?: string }): string {
        if (opts?.skipIfHashMatches === hash) return hash;
        this._contentByTab.set(tabId, "");
        this.viewerTabs.bumpRevision(tabId);
        dispatch(this.blockId, { type: "TabContentLoaded", tabId, contentHash: hash, readOnly: true, source: "system" });
        return hash;
    }

    giveFocus(): boolean {
        const cm = this.cmViewRef.current;
        if (cm == null) return false;
        // The pane takes focus when it is clicked: after a click on the tree's toolbar or blank space the keyboard stays there.
        if (!treeHasFocus(this.blockId)) cm.focus();
        return true;
    }

    dispose(): void {
        // Tabs changed in the last moments are still written.
        this._docTabsSaver.flush();
        this._disposeFileDrop();
        this._disposeUnsaved();
        this._unsavedText.dispose(() => paneStillInWindow(this.blockId));
        this._unsubFileChanged();
        this._unsubReconnect();
        this._unsubRenamed();
        this._disposePendingOpenFilesEffect();
        for (const tabId of [...this._watchedPathByTab.keys()]) this._unwatchTab(tabId);
        _instanceHandlers.delete(this._globalHandler);
        this._eventSubscribers.clear();
        this._contentByTab.clear();
        this._encodingByTab.clear();
        // Not the slot of an Editor built for this pane before this one went.
        if (!hasUnsavedEditor(this.blockId)) unregisterEditorPane(this.blockId);
    }
}

function clampPreviewHeight(h: number): number {
    if (!Number.isFinite(h)) return PREVIEW_HEIGHT_DEFAULT;
    return Math.max(PREVIEW_HEIGHT_MIN, Math.min(PREVIEW_HEIGHT_MAX, Math.round(h)));
}
