// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Editor pane state store — slice #10 of the frontend reducer roadmap.
 *
 * The Editor's open files are document tabs
 * (docs/specs/SPEC_DOCUMENT_TABS_2026_10_02.md §6.1): the tab list, the
 * active tab, preview tabs, the order and the reopen list are the shared
 * model in `frontend/app/doc-tabs/doc-tabs.ts`, changed only through its
 * commands. What this slice adds is the Editor's own state per tab (the
 * buffer's path, language, load state and scratch identity: `EditorBuffer`,
 * the tab's payload), its command and event vocabulary, the dirty-close
 * confirmation, and the audit ring.
 *
 * The state carries the shared model (`doc`) plus a projection of it in the
 * shape the editor has always read: `tabs` (flat `EditorTab`s),
 * `activeTabId` and `recentlyClosed`. The projection is rebuilt only when
 * `doc` changes and reuses unchanged tabs' objects, so Solid sees the same
 * references for tabs that didn't change.
 *
 * Per-tab CodeMirror state lives OUTSIDE this cell (the view holds it in a
 * Map keyed by tabId — it's not serializable and shouldn't be in the audit
 * ring).
 *
 * Pattern matches slice #4 (`agent-pane-state-store.ts`) and slice #9
 * (`browser-pane-state-store.ts`) — same `update(state, command) →
 * { state, events }` shape, same slot lifecycle, same `recordDispatch`
 * audit integration, same "throw on unregistered dispatch" rule.
 */

import {
    activateDoc,
    attachDoc,
    closeDoc,
    detachDoc,
    type DocDropAt,
    type DocTab,
    type DocTabsState,
    emptyDocTabs,
    MAX_CLOSED,
    moveDoc,
    moveDocTo,
    newDocTabId,
    openDoc,
    promoteDoc,
    setPinned,
    updateDoc,
} from "@/app/doc-tabs/doc-tabs";
import { pickHandler } from "@/util/handler-map";
import { type CommandSource, recordDispatch } from "./command-source";
import { registerRecycleBlocker } from "./recycle-blockers";

// ─────────────────────────────────────────────────────────────────────
// Types
// ─────────────────────────────────────────────────────────────────────

/** The Editor's own state for one tab: the document tab's payload. */
export interface EditorBuffer {
    /** Canonicalized absolute path (see `canonicalizePath`). */
    filePath: string;
    /** Derived from extension at open time. */
    language: string;
    /** Set when content-load returns read-only. */
    readOnly: boolean;
    /** sha256 of last-loaded content; `""` before load resolves. */
    contentHash: string;
    /** Error message from the most recent load attempt; null when fine. */
    loadError: string | null;
    /** Transient — true once the lazy fetch resolved. Not persisted. */
    contentLoaded: boolean;
    /** Scratch/untitled buffer — backed by a cache file in
     *  ~/.agentmux/cache/scratch/. True while the file hasn't been
     *  promoted to a real user-chosen path via Save As. */
    isScratch?: boolean;
    /** UUID of the backing scratch cache file. Set iff isScratch is true. */
    scratchId?: string;
    /** Label to show in the tab instead of the bare filename. Used for
     *  scratch buffers ("Untitled-1") and may be set by pane.open callers. */
    displayName?: string;
    /** The viewer showing the file ("text", "image", "media", "info"),
     *  chosen from the file's probe when it loads; absent until then, which
     *  the view reads as text. Not persisted: a restore probes again.
     *  docs/specs/SPEC_EDITOR_REVAMP_UNIFIED_VIEWERS_2026_10_15.md §4.1. */
    viewer?: string;
    /** "Reopen with…": the viewer the user chose for this tab. Persisted. */
    viewerOverride?: string;
    /** An image or video tab follows newer matching files in its folder
     *  (the retired Media pane's behaviour, §4.9). Persisted. */
    followFolder?: boolean;
}

/** One tab as the editor reads it: the document tab, flattened. */
export interface EditorTab extends EditorBuffer {
    /** Stable for the tab's life. Survives reorders. */
    id: string;
    /** True between first change and save. */
    dirty: boolean;
    /** Preview tab — at most one per pane. A single-click in the tree
     *  opens into the preview slot (replacing the current preview's file).
     *  Double-click opens as pinned. Editing or explicit pin promotes a
     *  preview to pinned. Matches VS Code semantics. */
    isPreview: boolean;
}

interface ClosedTab {
    filePath: string;
}

export interface EditorPaneState {
    /** The shared document-tab model: the source of truth. */
    readonly doc: DocTabsState<EditorBuffer>;
    /** Projection of `doc.tabs`, in display order. */
    readonly tabs: EditorTab[];
    readonly activeTabId: string | null;
    /** Oldest first, at most MAX_RECENTLY_CLOSED (Ctrl+Shift+T). */
    readonly recentlyClosed: ClosedTab[];
}

export const MAX_RECENTLY_CLOSED = MAX_CLOSED;

// Projection cache: an unchanged document tab keeps its EditorTab object.
const projected = new WeakMap<DocTab<EditorBuffer>, EditorTab>();

function projectTab(t: DocTab<EditorBuffer>): EditorTab {
    let e = projected.get(t);
    if (!e) {
        e = { ...t.payload, id: t.id, dirty: !!t.dirty, isPreview: t.preview };
        projected.set(t, e);
    }
    return e;
}

/** The state for a document-tab model. */
function fromDocTabs(doc: DocTabsState<EditorBuffer>): EditorPaneState {
    return {
        doc,
        tabs: doc.tabs.map(projectTab),
        activeTabId: doc.activeId,
        recentlyClosed: [...doc.closed].reverse().map((t) => ({ filePath: t.payload.filePath })),
    };
}

export const initialState = (): EditorPaneState => fromDocTabs(emptyDocTabs<EditorBuffer>());

// Hydration shapes — input to bulk-restore commands. Note these don't
// carry transient fields; the reducer reconstructs full tabs with
// `contentLoaded: false`.
interface HydratedTab {
    id: string;
    filePath: string;
    language?: string;
    readOnly?: boolean;
}

// ─────────────────────────────────────────────────────────────────────
// Commands
// ─────────────────────────────────────────────────────────────────────

/**
 * Optional `source` tag on every command — the echo-loop guard hook. The
 * view dispatches CodeMirror updates with `source: "cm-update"`; `"hydrate"`
 * marks the initial doc the view writes back to CodeMirror after a restore.
 * See slice #2 convention.
 */
type EditorCommandSource = "user" | "system" | "cm-update" | "hydrate";

export type EditorPaneCommand =
    | {
          type: "OpenFile";
          path: string;
          language?: string;
          /** "preview" (default for tree single-click) → replaces the
           *  current preview tab if any, else creates a new preview.
           *  "pinned" (tree double-click, programmatic open) → always
           *  adds a non-preview tab. Activating an already-open tab
           *  is unchanged regardless of mode. */
          mode?: "preview" | "pinned";
          source?: EditorCommandSource;
      }
    | {
          type: "OpenScratch";
          /** Real path of the backing cache file (in ~/.agentmux/cache/scratch/). */
          filePath: string;
          scratchId: string;
          displayName: string;
          language?: string;
          source?: EditorCommandSource;
      }
    | {
          type: "PromoteScratch";
          /** Scratch tab to promote. */
          tabId: string;
          /** The user-chosen real path the scratch was moved to. */
          newPath: string;
          source?: EditorCommandSource;
      }
    | { type: "CloseTab"; tabId: string; force?: boolean; source?: EditorCommandSource }
    | {
          /** The viewer the tab's probe chose (`override` unset), or the
           *  user's "Reopen with…" choice (`override` true: kept, and the
           *  tab reads its file again in that viewer). */
          type: "SetTabViewer";
          tabId: string;
          viewer: string;
          override?: boolean;
          /** Drop the user's earlier choice (it can't show the file). */
          clearOverride?: boolean;
          source?: EditorCommandSource;
      }
    | { type: "SetFollowFolder"; tabId: string; follow: boolean; source?: EditorCommandSource }
    | {
          /** Follow-folder: the tab now shows a newer file from its folder
           *  (same tab id). A tab already showing that file is activated
           *  instead, and this one left as it is. */
          type: "RetargetTab";
          tabId: string;
          newPath: string;
          source?: EditorCommandSource;
      }
    | { type: "PinTab"; tabId: string; source?: EditorCommandSource }
    /** The tab menu's Pin and Unpin (`setPinned`): a pinned tab stays at the left and is spared by Close Others. */
    | { type: "SetTabPinned"; tabId: string; pinned: boolean; source?: EditorCommandSource }
    | { type: "SwitchTab"; tabId: string; source?: EditorCommandSource }
    | { type: "CycleTab"; delta: number; source?: EditorCommandSource }
    | { type: "ReorderTab"; tabId: string; toIndex: number; source?: EditorCommandSource }
    /** A tab dragged to just before or after another (`moveDocTo`). */
    | { type: "MoveTabTo"; tabId: string; targetId: string; position: "before" | "after"; source?: EditorCommandSource }
    /** A tab leaving for another Editor pane (`detachDoc`): gone from this
     *  pane without the reopen list or a dirty check (its text goes with it). */
    | { type: "DetachTab"; tabId: string; source?: EditorCommandSource }
    /** A tab arriving from another Editor pane (`attachDoc`), keeping its id. */
    | { type: "AttachTab"; tab: DocTab<EditorBuffer>; at?: DocDropAt; source?: EditorCommandSource }
    | { type: "MarkDirty"; tabId: string; source?: EditorCommandSource }
    | { type: "ClearDirty"; tabId: string; source?: EditorCommandSource }
    | {
          type: "TabContentLoaded";
          tabId: string;
          contentHash: string;
          readOnly?: boolean;
          source?: EditorCommandSource;
      }
    /** The tab's file is asked for again: an earlier failure to load it no longer shows. */
    | { type: "TabLoadStarted"; tabId: string; source?: EditorCommandSource }
    | { type: "TabContentLoadFailed"; tabId: string; error: string; source?: EditorCommandSource }
    | { type: "ReopenLastClosed"; source?: EditorCommandSource }
    | {
          type: "HydrateFromMeta";
          tabs: HydratedTab[];
          activeTabId: string | null;
          source?: EditorCommandSource;
      }
    | {
          type: "HydrateFromDefaults";
          tabs: HydratedTab[];
          activeTabId: string | null;
          source?: EditorCommandSource;
      }
    | {
          /** Restore a pane's tabs from its block's `doctabs` record
           *  (SPEC_DOCUMENT_TABS §5.3), already rebuilt by `hydrateDocTabs`. */
          type: "RestoreDocTabs";
          doc: DocTabsState<EditorBuffer>;
          source?: EditorCommandSource;
      }
    | {
          /** The file behind a tab has a new name. `language` is the mapped
           *  language of the new path (a changed extension); the tab keeps
           *  its own when omitted. */
          type: "RenameFile";
          oldPath: string;
          newPath: string;
          language?: string;
          source?: EditorCommandSource;
      };

// ─────────────────────────────────────────────────────────────────────
// Events
// ─────────────────────────────────────────────────────────────────────

export type EditorPaneEvent =
    | { type: "TabOpened"; tabId: string; filePath: string; atIndex: number }
    | { type: "TabClosed"; tabId: string; filePath: string }
    | { type: "TabActivated"; tabId: string; filePath: string }
    | {
          type: "TabsRestored";
          tabIds: string[];
          activeTabId: string | null;
          fromDefaults: boolean;
      }
    | { type: "TabDirtied"; tabId: string }
    | { type: "TabSaved"; tabId: string }
    | { type: "TabContentChanged"; tabId: string }
    | {
          type: "RequestDirtyConfirm";
          tabId: string;
          originalCommand: EditorPaneCommand;
      }
    | {
          type: "GlobalDefaultTabsChanged";
          tabs: { filePath: string }[];
          activeTabId: string | null;
      };

interface ReducerResult {
    state: EditorPaneState;
    events: EditorPaneEvent[];
}

// ─────────────────────────────────────────────────────────────────────
// Helpers
// ─────────────────────────────────────────────────────────────────────

/**
 * Canonicalize a filesystem path so `C:/x` and `C:\x` resolve to the
 * same tab (cheap, deterministic, no I/O):
 *   - strip Windows' `\\?\` extended-length ("verbatim") prefix
 *   - normalize backslashes to forward slashes
 *   - collapse repeated slashes
 *   - lowercase the Windows drive letter
 *   - strip a trailing slash (except for a bare "/" or drive root)
 *
 * **The `\\?\` strip closes a real live-reload bug**, confirmed by live
 * repro (2026-08-22): `EditorFileWatcher`'s published `editor:file_changed`
 * MPS event carries a path produced by Rust's `Path::canonicalize()`,
 * which on Windows unconditionally prepends `\\?\` (`\\?\UNC\` for a
 * network share) — well-documented std behavior, and something this
 * backend's own comments already flag in two other places
 * (`editor_file_watcher.rs`, `media_file_watcher.rs`) for the backend's
 * OWN internal path matching. Nothing on the frontend ever produces that
 * prefix for the same file (a tab's `filePath` is derived from whatever
 * path was originally requested to open it), so without stripping it
 * here, `_handleExternalFileChanged`'s `canonicalizePath(rawPath) !==
 * canonicalizePath(tab.filePath)` comparison NEVER matches — live-reload
 * silently never fires for any tab, on Windows, unconditionally.
 *
 * Symlink resolution is intentionally out of scope — that requires
 * filesystem I/O which can't sit inside a pure reducer.
 */
export function canonicalizePath(path: string): string {
    if (!path) return path;
    let p = path;
    if (p.startsWith("\\\\?\\UNC\\")) {
        p = "\\\\" + p.slice(8); // \\?\UNC\server\share\... -> \\server\share\...
    } else if (p.startsWith("\\\\?\\")) {
        p = p.slice(4); // \\?\C:\... -> C:\...
    }
    p = p.replace(/\\/g, "/");
    // codex P2 on PR #2739: a UNC path's leading "//" (the authority
    // marker distinguishing \\server\share from a current-drive-rooted
    // path) must survive the doubled-slash collapse below, or the
    // \\?\UNC\ strip above is pointless — the result would compare equal
    // between panes, but be unusable as an actual path to watch/read.
    const isUnc = p.startsWith("//");
    p = p.replace(/\/{2,}/g, "/");
    if (isUnc) p = "/" + p;
    // Windows drive letter — lowercase for stable equality.
    if (/^[A-Za-z]:\//.test(p)) {
        p = p[0].toLowerCase() + p.slice(1);
    }
    // Strip trailing slash unless this is the root.
    if (p.length > 1 && p.endsWith("/") && !/^[a-z]:\/$/.test(p)) {
        p = p.slice(0, -1);
    }
    return p;
}

/** Derive a language id from a file extension. A fallback label: the
 *  model passes its own mapped language (`detectLanguage`) on open. */
function deriveLanguage(path: string): string {
    const m = /\.([A-Za-z0-9]+)$/.exec(path);
    if (!m) return "text";
    return m[1].toLowerCase();
}

function baseName(path: string): string {
    const i = Math.max(path.lastIndexOf("/"), path.lastIndexOf("\\"));
    return i >= 0 ? path.slice(i + 1) : path;
}

/** A tab's title in the strip: a scratch buffer's name, else the file's. */
function editorTabTitle(b: Pick<EditorBuffer, "filePath" | "displayName">): string {
    return b.displayName || baseName(b.filePath);
}

/** A buffer that hasn't been read yet. */
function freshBuffer(path: string, language?: string): EditorBuffer {
    const canon = canonicalizePath(path);
    return {
        filePath: canon,
        language: language ?? deriveLanguage(canon),
        readOnly: false,
        contentHash: "",
        loadError: null,
        contentLoaded: false,
    };
}

/** A buffer as it is after a restart or a reopen: not read yet. */
function unloaded(b: EditorBuffer): EditorBuffer {
    return { ...b, contentHash: "", loadError: null, contentLoaded: false };
}

function tabById(doc: DocTabsState<EditorBuffer>, id: string): DocTab<EditorBuffer> | undefined {
    return doc.tabs.find((t) => t.id === id);
}

function same(state: EditorPaneState): ReducerResult {
    return { state, events: [] };
}

/** The state after `doc` changed (the same state when it didn't). */
function next(state: EditorPaneState, doc: DocTabsState<EditorBuffer>, events: EditorPaneEvent[] = []): ReducerResult {
    return { state: doc === state.doc ? state : fromDocTabs(doc), events };
}

function patchBuffer(doc: DocTabsState<EditorBuffer>, id: string, patch: Partial<EditorBuffer>): DocTabsState<EditorBuffer> {
    const tab = tabById(doc, id);
    if (!tab) return doc;
    const payload = { ...tab.payload, ...patch };
    return updateDoc(doc, id, {
        payload,
        key: payload.filePath,
        title: editorTabTitle(payload),
    });
}

function activated(doc: DocTabsState<EditorBuffer>): EditorPaneEvent[] {
    const tab = doc.activeId ? tabById(doc, doc.activeId) : undefined;
    return tab ? [{ type: "TabActivated", tabId: tab.id, filePath: tab.payload.filePath }] : [];
}

function opened(doc: DocTabsState<EditorBuffer>, id: string): EditorPaneEvent[] {
    const atIndex = doc.tabs.findIndex((t) => t.id === id);
    const tab = doc.tabs[atIndex];
    return [{ type: "TabOpened", tabId: id, filePath: tab.payload.filePath, atIndex }];
}

function hydrate(tabs: HydratedTab[], activeTabId: string | null): DocTabsState<EditorBuffer> {
    const docTabs: DocTab<EditorBuffer>[] = tabs.map((t) => {
        const payload = { ...freshBuffer(t.filePath, t.language), readOnly: t.readOnly ?? false };
        // Restored tabs are never previews: the user committed to them
        // by leaving them open across the restart.
        return { id: t.id, key: payload.filePath, title: editorTabTitle(payload), preview: false, pinned: false, payload };
    });
    const active = docTabs.some((t) => t.id === activeTabId) ? activeTabId : (docTabs[0]?.id ?? null);
    return { tabs: docTabs, activeId: active, mru: active ? [active] : [], closed: [] };
}

// ─────────────────────────────────────────────────────────────────────
// Reducer
// ─────────────────────────────────────────────────────────────────────

// Commands: one function each, picked by `update` through `HANDLERS`.

function onOpenFile(state: EditorPaneState, command: Cmd<"OpenFile">): ReducerResult {
    const doc = state.doc;
    const buffer = freshBuffer(command.path, command.language);
    const mode = command.mode ?? "pinned";
    const existing = doc.tabs.find((t) => t.key === buffer.filePath);
    if (existing) {
        // A pinned open of the file in preview pins it (tree
        // double-click on the previewed file).
        const pinned = existing.preview && mode === "pinned" ? promoteDoc(doc, existing.id) : doc;
        const d = pinned === doc && doc.activeId === existing.id ? doc : activateDoc(pinned, existing.id);
        return next(state, d, [
            { type: "TabActivated", tabId: existing.id, filePath: existing.payload.filePath },
        ]);
    }
    const preview = mode === "preview" ? doc.tabs.find((t) => t.preview) : undefined;
    const args = { key: buffer.filePath, title: editorTabTitle(buffer), payload: buffer, preview: mode === "preview" };
    if (preview) {
        // The preview slot shows the new file, keeping its tab id:
        // the view's state for other tabs is untouched, and the
        // reset buffer makes the model read the new file.
        const d = openDoc(doc, args, preview.id);
        return next(state, d, [{ type: "TabActivated", tabId: preview.id, filePath: buffer.filePath }]);
    }
    const id = newDocTabId();
    const d = openDoc(doc, args, id);
    return next(state, d, opened(d, id));
}

function onPinTab(state: EditorPaneState, command: Cmd<"PinTab">): ReducerResult {
    const doc = state.doc;
    const tab = tabById(doc, command.tabId);
    if (!tab?.preview) return same(state);
    return next(state, promoteDoc(doc, tab.id));
}

function onSetTabPinned(state: EditorPaneState, command: Cmd<"SetTabPinned">): ReducerResult {
    const doc = state.doc;
    const tab = tabById(doc, command.tabId);
    if (!tab || tab.pinned === command.pinned) return same(state);
    return next(state, setPinned(doc, tab.id, command.pinned));
}

function onSetTabViewer(state: EditorPaneState, command: Cmd<"SetTabViewer">): ReducerResult {
    const doc = state.doc;
    const tab = tabById(doc, command.tabId);
    if (!tab) return same(state);
    if (!command.override) {
        const clear = command.clearOverride && tab.payload.viewerOverride !== undefined;
        if (tab.payload.viewer === command.viewer && !clear) return same(state);
        return next(state, patchBuffer(doc, tab.id, { viewer: command.viewer, ...(clear ? { viewerOverride: undefined } : {}) }));
    }
    // Reopen with: the tab reads its file again, in that viewer.
    return next(
        state,
        patchBuffer(doc, tab.id, {
            viewer: command.viewer,
            viewerOverride: command.viewer,
            contentLoaded: false,
            contentHash: "",
            loadError: null,
            readOnly: false,
        }),
        [{ type: "TabActivated", tabId: tab.id, filePath: tab.payload.filePath }]
    );
}

function onSetFollowFolder(state: EditorPaneState, command: Cmd<"SetFollowFolder">): ReducerResult {
    const doc = state.doc;
    const tab = tabById(doc, command.tabId);
    if (!tab || !!tab.payload.followFolder === command.follow) return same(state);
    return next(state, patchBuffer(doc, tab.id, { followFolder: command.follow || undefined }));
}

function onRetargetTab(state: EditorPaneState, command: Cmd<"RetargetTab">): ReducerResult {
    const doc = state.doc;
    const tab = tabById(doc, command.tabId);
    if (!tab) return same(state);
    const canon = canonicalizePath(command.newPath);
    if (tab.payload.filePath === canon) return same(state);
    const other = doc.tabs.find((t) => t.key === canon);
    if (other) {
        const d = activateDoc(doc, other.id);
        return next(state, d, activated(d));
    }
    return next(
        state,
        patchBuffer(doc, tab.id, { filePath: canon, language: deriveLanguage(canon), contentLoaded: false, contentHash: "" }),
        doc.activeId === tab.id ? [{ type: "TabActivated", tabId: tab.id, filePath: canon }] : []
    );
}

function onCloseTab(state: EditorPaneState, command: Cmd<"CloseTab">): ReducerResult {
    const doc = state.doc;
    const tab = tabById(doc, command.tabId);
    // Closing an already-closed tab is benign (double-click on the
    // ×, stale IPC).
    if (!tab) return same(state);
    if (tab.dirty && !command.force) {
        // The view asks; on confirm it re-dispatches with `force`.
        return { state, events: [{ type: "RequestDirtyConfirm", tabId: tab.id, originalCommand: command }] };
    }
    const d = closeDoc(doc, tab.id);
    const events: EditorPaneEvent[] = [{ type: "TabClosed", tabId: tab.id, filePath: tab.payload.filePath }];
    if (doc.activeId === tab.id) events.push(...activated(d));
    return next(state, d, events);
}

function onSwitchTab(state: EditorPaneState, command: Cmd<"SwitchTab">): ReducerResult {
    const doc = state.doc;
    if (!tabById(doc, command.tabId) || doc.activeId === command.tabId) return same(state);
    const d = activateDoc(doc, command.tabId);
    return next(state, d, activated(d));
}

function onCycleTab(state: EditorPaneState, command: Cmd<"CycleTab">): ReducerResult {
    const doc = state.doc;
    if (doc.tabs.length < 2) return same(state);
    const at = Math.max(0, doc.tabs.findIndex((t) => t.id === doc.activeId));
    const target = doc.tabs[(((at + command.delta) % doc.tabs.length) + doc.tabs.length) % doc.tabs.length];
    return update(state, { type: "SwitchTab", tabId: target.id, source: command.source });
}

function onReorderTab(state: EditorPaneState, command: Cmd<"ReorderTab">): ReducerResult {
    const doc = state.doc;
    const idx = doc.tabs.findIndex((t) => t.id === command.tabId);
    if (idx < 0) return same(state);
    const to = Math.max(0, Math.min(doc.tabs.length - 1, command.toIndex));
    return next(state, moveDoc(doc, command.tabId, to - idx));
}

function onMoveTabTo(state: EditorPaneState, command: Cmd<"MoveTabTo">): ReducerResult {
    const doc = state.doc;
    const moved = moveDocTo(doc, command.tabId, command.targetId, command.position);
    return moved === doc ? same(state) : next(state, moved);
}

function onDetachTab(state: EditorPaneState, command: Cmd<"DetachTab">): ReducerResult {
    const doc = state.doc;
    const out = detachDoc(doc, command.tabId);
    if (!out) return same(state);
    // TabClosed: the model and view release what they held for it.
    const events: EditorPaneEvent[] = [{ type: "TabClosed", tabId: out.tab.id, filePath: out.tab.payload.filePath }];
    if (doc.activeId === out.tab.id) events.push(...activated(out.state));
    return next(state, out.state, events);
}

function onAttachTab(state: EditorPaneState, command: Cmd<"AttachTab">): ReducerResult {
    const doc = state.doc;
    const open = doc.tabs.find((t) => t.key === command.tab.key);
    const d = attachDoc(doc, command.tab, command.at);
    if (open) return d === doc ? same(state) : next(state, d, activated(d));
    return next(state, d, opened(d, command.tab.id));
}

function onMarkDirty(state: EditorPaneState, command: Cmd<"MarkDirty">): ReducerResult {
    const doc = state.doc;
    const tab = tabById(doc, command.tabId);
    // Already dirty → no event re-emission.
    if (!tab || tab.dirty) return same(state);
    // Editing a preview tab promotes it (VS Code: once you've
    // started editing, the tab survives the next preview open).
    const d = promoteDoc(updateDoc(doc, tab.id, { dirty: true }), tab.id);
    return next(state, d, [{ type: "TabDirtied", tabId: tab.id }]);
}

function onClearDirty(state: EditorPaneState, command: Cmd<"ClearDirty">): ReducerResult {
    const doc = state.doc;
    const tab = tabById(doc, command.tabId);
    if (!tab?.dirty) return same(state);
    return next(state, updateDoc(doc, tab.id, { dirty: false }), [{ type: "TabSaved", tabId: tab.id }]);
}

function onTabContentLoaded(state: EditorPaneState, command: Cmd<"TabContentLoaded">): ReducerResult {
    const doc = state.doc;
    const tab = tabById(doc, command.tabId);
    if (!tab) return same(state);
    return next(
        state,
        patchBuffer(doc, tab.id, {
            contentLoaded: true,
            contentHash: command.contentHash,
            loadError: null,
            readOnly: command.readOnly ?? tab.payload.readOnly,
        })
    );
}

function onTabLoadStarted(state: EditorPaneState, command: Cmd<"TabLoadStarted">): ReducerResult {
    const tab = tabById(state.doc, command.tabId);
    if (!tab || tab.payload.contentLoaded || tab.payload.loadError == null) return same(state);
    return next(state, patchBuffer(state.doc, tab.id, { loadError: null }));
}

function onTabContentLoadFailed(state: EditorPaneState, command: Cmd<"TabContentLoadFailed">): ReducerResult {
    const doc = state.doc;
    // contentLoaded stays as it was: for operational failures (a
    // failed save) the buffer the view holds is still valid, and the
    // centered error panel must NOT replace CodeMirror; the small
    // top banner picks the error up via the loadError accessor.
    if (!tabById(doc, command.tabId)) return same(state);
    return next(state, patchBuffer(doc, command.tabId, { loadError: command.error }));
}

function onReopenLastClosed(state: EditorPaneState): ReducerResult {
    const doc = state.doc;
    const [last, ...rest] = doc.closed;
    if (!last) return same(state);
    const buffer = unloaded(last.payload);
    const trimmed = { ...doc, closed: rest };
    // Open again (a tab still open on that file just activates).
    const existing = doc.tabs.find((t) => t.key === buffer.filePath);
    if (existing) {
        const d = activateDoc(trimmed, existing.id);
        return next(state, d, activated(d));
    }
    const id = newDocTabId();
    const d = openDoc(trimmed, { key: buffer.filePath, title: editorTabTitle(buffer), payload: buffer }, id);
    return next(state, d, opened(d, id));
}

function onHydrate(state: EditorPaneState, command: Cmd<"HydrateFromMeta" | "HydrateFromDefaults">): ReducerResult {
    const doc = state.doc;
    const d = { ...hydrate(command.tabs, command.activeTabId), closed: doc.closed };
    return next(state, d, [
        {
            type: "TabsRestored",
            tabIds: d.tabs.map((t) => t.id),
            activeTabId: d.activeId,
            fromDefaults: command.type === "HydrateFromDefaults",
        },
    ]);
}

function onRestoreDocTabs(state: EditorPaneState, command: Cmd<"RestoreDocTabs">): ReducerResult {
    const doc = state.doc;
    const d: DocTabsState<EditorBuffer> = {
        ...command.doc,
        tabs: command.doc.tabs.map((t) => ({ ...t, preview: false, dirty: false, payload: unloaded(t.payload) })),
        closed: doc.closed,
    };
    return next(state, d, [{ type: "TabsRestored", tabIds: d.tabs.map((t) => t.id), activeTabId: d.activeId, fromDefaults: false }]);
}

function onOpenScratch(state: EditorPaneState, command: Cmd<"OpenScratch">): ReducerResult {
    const doc = state.doc;
    const canon = canonicalizePath(command.filePath);
    // A scratch tab on this file already: just activate it.
    const existing = doc.tabs.find((t) => t.key === canon && t.payload.isScratch);
    if (existing) {
        const d = activateDoc(doc, existing.id);
        return next(state, d, [{ type: "TabActivated", tabId: existing.id, filePath: existing.payload.filePath }]);
    }
    const buffer: EditorBuffer = {
        ...freshBuffer(command.filePath, command.language ?? "markdown"),
        isScratch: true,
        scratchId: command.scratchId,
        displayName: command.displayName,
    };
    const id = newDocTabId();
    const d = openDoc(doc, { key: canon, title: editorTabTitle(buffer), payload: buffer }, id);
    return next(state, d, opened(d, id));
}

function onPromoteScratch(state: EditorPaneState, command: Cmd<"PromoteScratch">): ReducerResult {
    const doc = state.doc;
    const tab = tabById(doc, command.tabId);
    if (!tab) return same(state);
    const d = patchBuffer(updateDoc(doc, tab.id, { dirty: false }), tab.id, {
        filePath: canonicalizePath(command.newPath),
        language: deriveLanguage(command.newPath),
        isScratch: false,
        scratchId: undefined,
        displayName: undefined,
    });
    return next(state, d, [{ type: "TabSaved", tabId: tab.id }]);
}

/**
 * The file behind a tab was renamed: the tab keeps its id, its unsaved mark
 * and everything else, and takes the new path (so its key and title) and,
 * when given, the new language. A closed tab on the old path follows too, so
 * reopening it finds the file. A pane that already has a tab on the new path
 * leaves this one where it is: two tabs can't share a key.
 */
function onRenameFile(state: EditorPaneState, command: Cmd<"RenameFile">): ReducerResult {
    const canonOld = canonicalizePath(command.oldPath);
    const canonNew = canonicalizePath(command.newPath);
    const patch: Partial<EditorBuffer> = { filePath: canonNew, ...(command.language ? { language: command.language } : {}) };
    let doc = state.doc;
    if (doc.closed.some((t) => t.key === canonOld)) {
        const renamed = (t: DocTab<EditorBuffer>): DocTab<EditorBuffer> => {
            const payload = { ...t.payload, ...patch };
            return { ...t, payload, key: canonNew, title: editorTabTitle(payload) };
        };
        doc = { ...doc, closed: doc.closed.map((t) => (t.key === canonOld ? renamed(t) : t)) };
    }
    const tab = doc.tabs.find((t) => t.key === canonOld);
    if (!tab || doc.tabs.some((t) => t.id !== tab.id && t.key === canonNew)) return next(state, doc);
    return next(state, patchBuffer(doc, tab.id, patch));
}

/** The command of type `T`, from the union. */
type Cmd<T extends EditorPaneCommand["type"]> = Extract<EditorPaneCommand, { type: T }>;

/** One handler per command type; the compiler rejects a command type without one. */
type Handlers = {
    [T in EditorPaneCommand["type"]]: (state: EditorPaneState, command: Cmd<T>) => ReducerResult;
};

const HANDLERS: Handlers = {
    OpenFile: onOpenFile,
    PinTab: onPinTab,
    SetTabPinned: onSetTabPinned,
    SetTabViewer: onSetTabViewer,
    SetFollowFolder: onSetFollowFolder,
    RetargetTab: onRetargetTab,
    CloseTab: onCloseTab,
    SwitchTab: onSwitchTab,
    CycleTab: onCycleTab,
    ReorderTab: onReorderTab,
    MoveTabTo: onMoveTabTo,
    DetachTab: onDetachTab,
    AttachTab: onAttachTab,
    MarkDirty: onMarkDirty,
    ClearDirty: onClearDirty,
    TabContentLoaded: onTabContentLoaded,
    TabLoadStarted: onTabLoadStarted,
    TabContentLoadFailed: onTabContentLoadFailed,
    ReopenLastClosed: onReopenLastClosed,
    HydrateFromMeta: onHydrate,
    HydrateFromDefaults: onHydrate,
    RestoreDocTabs: onRestoreDocTabs,
    OpenScratch: onOpenScratch,
    PromoteScratch: onPromoteScratch,
    RenameFile: onRenameFile,
};

/**
 * Pure reducer. Returns the next state plus any events to emit. Never
 * throws; defensive no-ops (e.g. SwitchTab on a missing id) return the
 * input state with an empty events array.
 *
 * Invariants enforced:
 *   1. `activeTabId` points to a tab in `tabs[]` or is null when
 *      `tabs[]` is empty.
 *   2. Tab `id`s are unique within a pane, and one file has one tab
 *      (opening an open path activates its tab).
 *   3. `recentlyClosed.length <= MAX_RECENTLY_CLOSED`.
 *   4. `MarkDirty` / `ClearDirty` emit their events only on actual
 *      transitions (idempotent).
 */
export function update(state: EditorPaneState, command: EditorPaneCommand): ReducerResult {
    const handle = pickHandler("editor-pane", HANDLERS, command.type) as
        | ((state: EditorPaneState, command: EditorPaneCommand) => ReducerResult)
        | undefined;
    if (!handle) return same(state);
    return handle(state, command);
}

// ── Persistence (SPEC_DOCUMENT_TABS §5.3) ────────────────────────────────

/** What a tab keeps in the block's `doctabs` record: where its file is,
 *  and a scratch buffer's identity. Never the buffer's content. */
export function serializeEditorBuffer(b: EditorBuffer): unknown {
    return {
        path: b.filePath,
        language: b.language,
        ...(b.isScratch && b.scratchId ? { scratchId: b.scratchId, displayName: b.displayName } : {}),
        ...(b.viewerOverride ? { viewer: b.viewerOverride } : {}),
        ...(b.followFolder ? { followFolder: true } : {}),
    };
}

export function deserializeEditorBuffer(state: unknown): EditorBuffer | null {
    const s = state as {
        path?: unknown;
        language?: unknown;
        scratchId?: unknown;
        displayName?: unknown;
        viewer?: unknown;
        followFolder?: unknown;
    } | null;
    if (!s || typeof s.path !== "string" || !s.path) return null;
    const b = freshBuffer(s.path, typeof s.language === "string" ? s.language : undefined);
    if (typeof s.viewer === "string" && s.viewer) b.viewerOverride = s.viewer;
    if (s.followFolder === true) b.followFolder = true;
    if (typeof s.scratchId === "string") {
        b.isScratch = true;
        b.scratchId = s.scratchId;
        if (typeof s.displayName === "string") b.displayName = s.displayName;
    }
    return b;
}

// ─────────────────────────────────────────────────────────────────────
// Slot store
// ─────────────────────────────────────────────────────────────────────

interface Slot {
    state: EditorPaneState;
}

const slots = new Map<string, Slot>();

/**
 * Event sink — installed once by the editor model (editor-model.ts fans it
 * out to every pane). The default is a no-op so tests run without DOM. The
 * sink receives the events array from a single dispatch call, so a pane can
 * act on a batch (a close plus the activation it caused) at once.
 */
type EventSink = (events: EditorPaneEvent[]) => void;
let eventSink: EventSink | null = null;

export function setEventSink(sink: EventSink | null): void {
    eventSink = sink;
}

/**
 * Register an editor pane. Call SYNCHRONOUSLY from the model's
 * constructor so subsequent dispatches see a live slot. Re-registering
 * an existing blockId is a no-op (the slot keeps its state — see
 * `agent-pane-state-store.ts`'s comment on idempotency for hot-reload
 * paths).
 */
export function registerEditorPane(blockId: string): void {
    if (slots.has(blockId)) return;
    slots.set(blockId, { state: initialState() });
}

export function unregisterEditorPane(blockId: string): void {
    if (slots.delete(blockId)) slotsChanged();
}

const slotListeners = new Set<() => void>();

/** Called after any pane's state changes or a pane goes. Returns the stop. */
export function onEditorSlotsChanged(listener: () => void): () => void {
    slotListeners.add(listener);
    return () => void slotListeners.delete(listener);
}

function slotsChanged(): void {
    for (const listener of slotListeners) listener();
}

/** How many open files, over all panes, hold unsaved text. */
export function unsavedFileCount(): number {
    let count = 0;
    for (const slot of slots.values()) count += slot.state.tabs.filter((tab) => tab.dirty).length;
    return count;
}

/**
 * Apply a command. Throws on unregistered blockId — silent drops would
 * defeat the reducer's audit value (same rule as the other slices).
 */
export function dispatch(
    blockId: string,
    command: EditorPaneCommand,
    source: CommandSource = "system",
): EditorPaneEvent[] {
    const slot = slots.get(blockId);
    if (!slot) {
        throw new Error(
            `[editor-pane] dispatch for unregistered pane ${blockId.slice(0, 7)} (cmd=${command.type}). registerEditorPane must be called synchronously in the EditorViewModel constructor.`,
        );
    }
    const prev = slot.state;
    const result = update(prev, command);
    slot.state = result.state;

    // Call the sink whenever STATE changed, even if no semantic events were
    // emitted (e.g. TabContentLoaded mutates the tab record but doesn't
    // currently emit an event). Subscribers use this as the cue to re-read
    // their projections; without it, view-side derivations bound to slice
    // state (active-tab `contentLoaded`, `loadError`, etc.) silently miss
    // the update and the UI looks frozen. The empty-events case is a no-op
    // for code that iterates `events` and a wake-up for code that doesn't.
    if (eventSink && result.state !== prev) {
        eventSink(result.events);
    }
    if (result.state !== prev) slotsChanged();

    recordDispatch({
        slice: "editor-pane",
        key: blockId,
        command,
        events: result.events,
        source,
        at: Date.now(),
    });

    return result.events;
}

/**
 * Soft-dispatch variant. Returns an empty event array if the slot is
 * already gone instead of throwing. Use ONLY from async contexts
 * (RAF / setTimeout / await continuations / subscription handlers)
 * where a normal dispatch can race against the pane's onCleanup
 * unregistering the slot. Synchronous component-body dispatches MUST
 * continue to use `dispatch` — a missing slot there is a registration-
 * order bug and the throw is the right signal.
 */
export function dispatchIfRegistered(
    blockId: string,
    command: EditorPaneCommand,
    source: CommandSource = "system",
): EditorPaneEvent[] {
    if (!slots.has(blockId)) return [];
    return dispatch(blockId, command, source);
}

/** Snapshot — diagnostics + tests only. */
export function snapshot(blockId: string): EditorPaneState | null {
    return slots.get(blockId)?.state ?? null;
}

// A reload keeps unsaved text (editor-unsaved-text.ts) but not its undo history, so none is started over it.
registerRecycleBlocker(() => {
    for (const slot of slots.values()) {
        if (slot.state.tabs.some((tab) => tab.dirty)) return "an editor has unsaved changes";
    }
    return null;
});

/** Return the scratchId of every scratch tab currently open across ALL editor panes. */
export function getAllActiveScratchIds(): string[] {
    const ids: string[] = [];
    for (const slot of slots.values()) {
        for (const tab of slot.state.tabs) {
            if (tab.isScratch && tab.scratchId) ids.push(tab.scratchId);
        }
    }
    return ids;
}

/** Test/dev helper — clears every slot AND resets the event sink. */
export function resetAllSlots(): void {
    slots.clear();
    eventSink = null;
}
