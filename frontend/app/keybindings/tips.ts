// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// The Help pane's hidden tips: gestures that aren't plain keys in the
// shortcut table (defaults.ts), such as modifier + mouse, double- and
// middle-click, drag and drop, and keys a pane handles itself.
// docs/specs/SPEC_HELP_HIDDEN_TIPS_2026_10_10.md. Each row anchors to the
// code it describes; tips.test.ts fails when that code changes, so a tip
// can't quietly go out of date.

import { t } from "@/app/i18n/i18n";
import { formatKey, type KeyPlatform } from "./keys";

export type TipArea = "Panes" | "Window" | "Tabs" | "Terminal" | "Editor" | "Files" | "Media" | "Agent" | "Find" | "Browser" | "Memory" | "Atlas" | "Drone";

export interface TipRow {
    id: string;
    area: TipArea;
    /**
     * The gesture, as "+"-joined tokens: modifiers (`shift`, `ctrl`, `alt`,
     * `mod` = ⌘ on macOS, Ctrl elsewhere), pointer words (`click`, `dblclick`,
     * `tripleclick`, `middleclick`, `rightclick`, `drag`, `wheel`, `drop`, `hold`), or a key
     * (`key:Space`). Alternatives are separated by " / ".
     */
    gesture: string;
    /** What it does. A key inside it is written `{key:mod+z}` (the shortcut
     *  table's syntax), so it shows as ⌘Z on macOS and Ctrl+Z elsewhere. The
     *  dictionary's text has a `{{name}}` there and the row fills it in, so a
     *  translation never touches the key. */
    label: string;
    /** Where to do it: "on a pane border", "over an image". */
    where?: string;
    /** Only on these operating systems; all when absent. */
    os?: ("win32" | "darwin" | "linux")[];
    /** The code the tip describes: `anchor` must appear in `file` (tips.test.ts). */
    source: { file: string; anchor: string };
}

export const TIPS: TipRow[] = [
    // ── Panes ──
    {
        id: "pane:border:shiftDrag",
        area: "Panes",
        gesture: "shift+drag",
        get where() {
            return t("tips.where.onAPaneBorder");
        },
        get label() {
            return t("tips.row.paneBorderShiftDrag");
        },
        source: { file: "frontend/layout/lib/TileLayout.win32.tsx", anchor: "clientY, event.shiftKey" },
    },
    {
        id: "pane:header:dblclick",
        area: "Panes",
        gesture: "dblclick",
        get where() {
            return t("tips.where.onAPanesHeader");
        },
        get label() {
            return t("tips.row.paneHeaderDblclick");
        },
        source: { file: "frontend/app/block/blockframe.tsx", anchor: "onDblClick={() => props.nodeModel.toggleMagnify()}" },
    },
    {
        id: "pane:header:drag",
        area: "Panes",
        gesture: "drag",
        get where() {
            return t("tips.where.aPaneByItsHeader");
        },
        get label() {
            return t("tips.row.paneHeaderDrag");
        },
        source: { file: "frontend/layout/lib/TileLayout.core.tsx", anchor: "Extra veto for canDrag" },
    },
    {
        id: "pane:history:sidebutton",
        area: "Panes",
        gesture: "sidebutton",
        get label() {
            return t("tips.row.paneHistorySidebutton");
        },
        source: { file: "frontend/app/store/side-button-rules.ts", anchor: "SIDE_BUTTON_BACK" },
    },
    {
        id: "pane:numbers",
        area: "Panes",
        gesture: "hold:ctrl+shift",
        get label() {
            return t("tips.row.paneNumbers", { first: "{key:ctrl+shift+1}", last: "{key:ctrl+shift+9}" });
        },
        source: { file: "frontend/app/store/keymodel-dispatch.ts", anchor: "export function registerControlShiftTracking" },
    },
    {
        id: "pane:zoom:wheel",
        area: "Panes",
        gesture: "mod+wheel",
        get where() {
            return t("tips.where.overAPane");
        },
        get label() {
            return t("tips.row.paneZoomWheel");
        },
        source: { file: "frontend/app/store/chrome-zoom-target.ts", anchor: "export function isOverChrome(target: HTMLElement): boolean" },
    },
    {
        id: "pane:zoom:allPanes",
        area: "Panes",
        gesture: "mod+shift+wheel",
        get where() {
            return t("tips.where.overAPane");
        },
        get label() {
            return t("tips.row.paneZoomAllPanes");
        },
        source: { file: "frontend/app/app.tsx", anchor: "const AppAllPanesZoomHandler = () => {" },
    },
    {
        id: "pane:dropOnTab",
        area: "Panes",
        gesture: "drag",
        get where() {
            return t("tips.where.aPaneOntoAWindowTab");
        },
        get label() {
            return t("tips.row.paneDropOnTab");
        },
        source: { file: "frontend/app/tab/droppable-tab.tsx", anchor: "onDrop: () => {" },
    },
    {
        id: "pane:tearOff",
        area: "Panes",
        gesture: "drag",
        get where() {
            return t("tips.where.aPaneOrPaneTabOutOfTheWindow");
        },
        get label() {
            return t("tips.row.paneTearOff");
        },
        source: { file: "frontend/app/drag/pane-tab-tearoff.ts", anchor: "an in-window drop never tears off" },
    },
    {
        id: "pane:tearOffInPlace",
        area: "Panes",
        gesture: "drag",
        get where() {
            return t("tips.where.aPaneByItsHeaderReleasedOverThePaneItself");
        },
        get label() {
            return t("tips.row.paneTearOffInPlace");
        },
        source: { file: "frontend/layout/lib/tilelayout-shared.tsx", anchor: "Released over the dragged pane itself" },
    },

    // ── Window ──
    {
        id: "window:edge:shiftDrag",
        area: "Window",
        gesture: "shift+drag",
        get where() {
            return t("tips.where.theWindowByItsEdge");
        },
        get label() {
            return t("tips.row.windowEdgeShiftDrag");
        },
        os: ["win32"],
        source: { file: "crates/cef/src/client/wndproc.rs", anchor: "GetAsyncKeyState(VK_SHIFT" },
    },
    {
        id: "window:titlebar:dblclick",
        area: "Window",
        gesture: "dblclick",
        get where() {
            return t("tips.where.onEmptySpaceInTheTitleBar");
        },
        get label() {
            return t("tips.row.windowTitlebarDblclick");
        },
        source: { file: "frontend/app/hook/useWindowDrag.win32.ts", anchor: '"dblclick",' },
    },

    // ── Tabs ──
    {
        id: "tab:rename:dblclick",
        area: "Tabs",
        gesture: "dblclick",
        get where() {
            return t("tips.where.onAWindowTabsName");
        },
        get label() {
            return t("tips.row.tabRenameDblclick");
        },
        source: { file: "frontend/app/tab/tab.tsx", anchor: "requestTabRename(props.id);" },
    },
    {
        id: "tab:rightclick",
        area: "Tabs",
        gesture: "rightclick",
        get where() {
            return t("tips.where.onAWindowTab");
        },
        get label() {
            return t("tips.row.tabRightclick");
        },
        source: { file: "frontend/app/tab/tab.tsx", anchor: "onContextMenu" },
    },
    {
        id: "tab:strip:wheel",
        area: "Tabs",
        gesture: "wheel",
        get where() {
            return t("tips.where.overTheTabStrip");
        },
        get label() {
            return t("tips.row.tabStripWheel");
        },
        source: { file: "frontend/app/tab/tab-reorder.ts", anchor: "mouse-wheel horizontal scroll" },
    },
    {
        id: "tab:dragOut",
        area: "Tabs",
        gesture: "drag",
        get where() {
            return t("tips.where.aWindowTabBelowTheStrip");
        },
        get label() {
            return t("tips.row.tabDragOut");
        },
        source: { file: "frontend/app/tab/tab-reorder.ts", anchor: "Escape-to-abort" },
    },
    {
        id: "tab:middleclick",
        area: "Tabs",
        gesture: "middleclick",
        get where() {
            return t("tips.where.onAPaneDocumentOrEditorTab");
        },
        get label() {
            return t("tips.row.tabMiddleclick");
        },
        source: { file: "frontend/app/element/pane-tab-pill.tsx", anchor: "e.button === 1" },
    },
    {
        id: "tab:preview:dblclick",
        area: "Tabs",
        gesture: "dblclick",
        get where() {
            return t("tips.where.onAPreviewTabItalic");
        },
        get label() {
            return t("tips.row.tabPreviewDblclick");
        },
        source: { file: "frontend/app/doc-tabs/DocTabStrip.tsx", anchor: "(preview, double-click to keep)" },
    },
    {
        // SPEC_EDITOR_TAB_RENAME_2026_11_14.md §3.
        id: "editor:tab:rename",
        area: "Editor",
        gesture: "dblclick",
        get where() {
            return t("tips.where.onADocumentTabInTheEditor");
        },
        get label() {
            return t("tips.row.editorTabRename");
        },
        source: { file: "frontend/app/view/editor/editor-view.tsx", anchor: "onRename={(t) => renameOnDoubleClick(t.id)}" },
    },

    // ── Terminal ──
    {
        id: "term:url:click",
        area: "Terminal",
        gesture: "click",
        get where() {
            return t("tips.where.onAURLInATerminal");
        },
        get label() {
            return t("tips.row.termUrlClick");
        },
        source: { file: "frontend/app/view/term/termwrap.ts", anchor: "new WebLinksAddon(" },
    },
    {
        id: "term:path:click",
        area: "Terminal",
        gesture: "click",
        get where() {
            return t("tips.where.onAFilePathInATerminal");
        },
        get label() {
            return t("tips.row.termPathClick");
        },
        source: { file: "frontend/app/view/term/filelinkprovider.ts", anchor: "provideLinks" },
    },
    {
        id: "term:drop",
        area: "Terminal",
        gesture: "drop",
        get where() {
            return t("tips.where.filesOntoATerminal");
        },
        get label() {
            return t("tips.row.termDrop");
        },
        source: { file: "frontend/app/view/term/term.tsx", anchor: "No working directory for this terminal" },
    },
    // Library defaults (xterm), checked by hand on macOS and Linux (#4651)
    // and Windows (spec §10).
    {
        id: "term:altClick",
        area: "Terminal",
        gesture: "alt+click",
        get where() {
            return t("tips.where.onThePromptLine");
        },
        get label() {
            return t("tips.row.termAltClick");
        },
        source: { file: "frontend/app/view/term/termwrap.ts", anchor: "this.terminal = new Terminal({" },
    },
    {
        id: "term:shiftClick",
        area: "Terminal",
        gesture: "shift+click",
        get where() {
            return t("tips.where.inATerminal");
        },
        get label() {
            return t("tips.row.termShiftClick");
        },
        source: { file: "frontend/app/view/term/termwrap.ts", anchor: "this.terminal = new Terminal({" },
    },
    {
        id: "term:shiftRightClick",
        area: "Terminal",
        gesture: "shift+rightclick",
        get where() {
            return t("tips.where.inATerminalWhoseProgramUsesTheMouseTmuxWithMouseOnVim");
        },
        get label() {
            return t("tips.row.termShiftRightClick");
        },
        source: { file: "frontend/app/block/blockframe-hooks.ts", anchor: "keepsRightClick?.(e)" },
    },
    {
        id: "term:select",
        area: "Terminal",
        gesture: "dblclick / tripleclick",
        get where() {
            return t("tips.where.inATerminal");
        },
        get label() {
            return t("tips.row.termSelect");
        },
        source: { file: "frontend/app/view/term/termwrap.ts", anchor: "this.terminal = new Terminal({" },
    },
    {
        id: "term:ctrlF",
        area: "Terminal",
        gesture: "ctrl+shift+key:F",
        get label() {
            return t("tips.row.termCtrlF", { key: "{key:ctrl+f}" });
        },
        os: ["win32", "linux"],
        source: { file: "frontend/app/keybindings/defaults.ts", anchor: 'other: ["ctrl+shift+f"], when: "terminalFocus"' },
    },

    // ── Editor ──
    {
        id: "editor:tree:click",
        area: "Editor",
        gesture: "click / dblclick",
        get where() {
            return t("tips.where.onAFileInTheEditorsFileTree");
        },
        get label() {
            return t("tips.row.editorTreeClick");
        },
        source: { file: "frontend/app/view/editor/file-tree-node.tsx", anchor: "onDblClick={n.handleDblClick}" },
    },
    {
        // SPEC_EDITOR_TREE_KEYBOARD_ICONS_AND_CLICK_ZOOM_2026_10_16.md §5.2.
        id: "editor:tree:keys",
        area: "Editor",
        gesture: "key:↑ / key:↓ / key:Enter / key:Space / key:Escape",
        get where() {
            return t("tips.where.inTheEditorsFileTree");
        },
        get label() {
            return t("tips.row.editorTreeKeys");
        },
        source: { file: "frontend/app/view/editor/file-tree-state.ts", anchor: "const move = treeMove(list, current, e.key, pageSize());" },
    },
    {
        id: "editor:tree:zoom",
        area: "Editor",
        gesture: "mod+wheel",
        get where() {
            return t("tips.where.overTheEditorsFileTree");
        },
        get label() {
            return t("tips.row.editorTreeZoom");
        },
        source: { file: "frontend/app/view/editor/editor-view.tsx", anchor: 'class="editor-tree-zoom"' },
    },

    // Library defaults (CodeMirror basicSetup), checked by hand on macOS,
    // Linux (#4651) and Windows (spec §10). Not code folding: the gutter is
    // hidden on purpose (editor-view.scss, #1427).
    {
        id: "editor:multiCursor",
        area: "Editor",
        gesture: "mod+click",
        get where() {
            return t("tips.where.inAnEditor");
        },
        get label() {
            return t("tips.row.editorMultiCursor");
        },
        source: { file: "frontend/app/view/editor/editor-codemirror.ts", anchor: "basicSetup," },
    },
    {
        id: "editor:blockSelect",
        area: "Editor",
        gesture: "alt+drag",
        get where() {
            return t("tips.where.inAnEditor");
        },
        get label() {
            return t("tips.row.editorBlockSelect");
        },
        source: { file: "frontend/app/view/editor/editor-codemirror.ts", anchor: "basicSetup," },
    },
    {
        id: "editor:nextMatch",
        area: "Editor",
        gesture: "mod+key:D",
        get where() {
            return t("tips.where.inAnEditor");
        },
        get label() {
            return t("tips.row.editorNextMatch");
        },
        source: { file: "frontend/app/view/editor/editor-codemirror.ts", anchor: "basicSetup," },
    },

    // ── Files ──
    {
        id: "files:select",
        area: "Files",
        gesture: "mod+click / shift+click",
        get where() {
            return t("tips.where.onRowsInTheFilesPane");
        },
        get label() {
            return t("tips.row.filesSelect");
        },
        source: { file: "frontend/app/view/files/files-view-pointer.ts", anchor: "e.shiftKey" },
    },
    {
        // Not on macOS: Spotlight takes ⌘Space and the input-source switch ⌃Space
        // by default, so the key never reaches the page (Masty's macOS check, #4631).
        id: "files:toggleFocused",
        area: "Files",
        gesture: "ctrl+key:Space",
        get where() {
            return t("tips.where.inTheFilesList");
        },
        get label() {
            return t("tips.row.filesToggleFocused");
        },
        os: ["win32", "linux"],
        source: { file: "frontend/app/view/files/files-view-keys.ts", anchor: 'e.key === " " && isMod(e)' },
    },
    {
        id: "files:keys",
        area: "Files",
        gesture: "key:Space / key:/ / key:Backspace",
        get where() {
            return t("tips.where.inTheFilesList");
        },
        get label() {
            return t("tips.row.filesKeys");
        },
        source: { file: "frontend/app/view/files/files-view-state.ts", anchor: "new TypeAhead()" },
    },
    {
        id: "files:folder:middleclick",
        area: "Files",
        gesture: "middleclick",
        get where() {
            return t("tips.where.onAFolderInTheFilesPane");
        },
        get label() {
            return t("tips.row.filesFolderMiddleclick");
        },
        source: { file: "frontend/app/view/files/files-view-parts.tsx", anchor: "Middle-click a folder: open it in a new tab." },
    },
    {
        id: "files:path:dblclick",
        area: "Files",
        gesture: "dblclick",
        get where() {
            return t("tips.where.onTheFilesPanesFolderPath");
        },
        get label() {
            return t("keys.files.editPath");
        },
        source: { file: "frontend/app/view/files/files-view-state.ts", anchor: "startEditingPath" },
    },
    {
        id: "files:drag",
        area: "Files",
        gesture: "drag / drop",
        get where() {
            return t("tips.where.filesRowsOntoAPaneOrFilesOntoTheList");
        },
        get label() {
            return t("tips.row.filesDrag");
        },
        source: { file: "frontend/app/view/files/files-view-drag.ts", anchor: "registerFileDropTarget(model.blockId" },
    },
    {
        id: "files:column:resize",
        area: "Files",
        gesture: "drag / dblclick",
        get where() {
            return t("tips.where.onTheRightEdgeOfAColumnHeader");
        },
        get label() {
            return t("tips.row.filesColumnResize");
        },
        source: { file: "frontend/app/view/files/files-column-resizer.tsx", anchor: "props.columns.reset(props.colKey)" },
    },
    {
        id: "files:places:zoom",
        area: "Files",
        gesture: "mod+wheel",
        get where() {
            return t("tips.where.overTheFilesPanesPlacesList");
        },
        get label() {
            return t("tips.row.filesPlacesZoom");
        },
        source: { file: "frontend/app/view/files/files-view-parts.tsx", anchor: 'class="files-zoom files-zoom-places"' },
    },

    // ── Editor viewers ──
    {
        id: "editor:image",
        area: "Editor",
        gesture: "click / alt+click / drag / wheel",
        get where() {
            return t("tips.where.onAnImageInTheEditor");
        },
        get label() {
            return t("tips.row.editorImage");
        },
        source: { file: "frontend/app/view/editor/viewers/image/image-viewer-state.ts", anchor: "isZoomOutModifier(e) ? -1 : 1" },
    },
    {
        // Not on macOS, where Ctrl+click is a right-click.
        id: "editor:image:ctrlClick",
        area: "Editor",
        gesture: "ctrl+click",
        get where() {
            return t("tips.where.onAnImageInTheEditor");
        },
        get label() {
            return t("tips.row.editorImageCtrlClick");
        },
        os: ["win32", "linux"],
        source: { file: "frontend/app/view/editor/viewers/image/image-viewer-state.ts", anchor: "e.altKey || (e.ctrlKey && !isMacOS())" },
    },

    // ── Agent ──
    {
        id: "agent:esc",
        area: "Agent",
        gesture: "key:Escape",
        get where() {
            return t("tips.where.inTheAgentsMessageBox");
        },
        get label() {
            return t("tips.row.agentEsc", { undo: "{key:mod+z}" });
        },
        source: { file: "frontend/app/view/agent/components/composer-keys.ts", anchor: "empty, send SIGINT" },
    },
    {
        id: "agent:up",
        area: "Agent",
        gesture: "key:↑",
        get where() {
            return t("tips.where.inAnEmptyMessageBox");
        },
        get label() {
            return t("tips.row.agentUp");
        },
        source: { file: "frontend/app/view/agent/components/composer-context.ts", anchor: "ArrowUp when the composer is empty" },
    },
    {
        id: "agent:suggestion",
        area: "Agent",
        gesture: "key:Tab / key:→",
        get where() {
            return t("tips.where.inAnEmptyMessageBox");
        },
        get label() {
            return t("tips.row.agentSuggestion");
        },
        source: { file: "frontend/app/view/agent/components/composer-keys.ts", anchor: "Ghost-text next-prompt suggestion" },
    },
    {
        id: "agent:slash",
        area: "Agent",
        gesture: "key:/ / key:!",
        get where() {
            return t("tips.where.atTheStartOfAMessage");
        },
        get label() {
            return t("tips.row.agentSlash");
        },
        source: { file: "frontend/app/view/agent/bang-command.ts", anchor: 'trimmed.startsWith("!")' },
    },
    {
        id: "agent:attach",
        area: "Agent",
        gesture: "drop",
        get where() {
            return t("tips.where.filesOntoAnAgentPaneOrPasteThem");
        },
        get label() {
            return t("tips.row.agentAttach");
        },
        source: { file: "frontend/app/view/agent/hooks/useAgentDropAttach.ts", anchor: "Drop file(s) onto an agent pane" },
    },
    {
        id: "agent:search",
        area: "Agent",
        gesture: "mod+key:F",
        get where() {
            return t("tips.where.inAnAgentPane");
        },
        get label() {
            return t("tips.row.agentSearch", { key: "{key:shift+Enter}" });
        },
        source: { file: "frontend/app/view/agent/hooks/useAgentKeyboard.ts", anchor: 'isModKey(e) && e.key === "f"' },
    },
    {
        id: "agent:permission",
        area: "Agent",
        gesture: "key:Enter / shift+key:Enter / key:O·S·P·G",
        get where() {
            return t("tips.where.inAPermissionPrompt");
        },
        get label() {
            return t("tips.row.agentPermission");
        },
        source: { file: "frontend/app/view/agent/components/decision-panel-actions.ts", anchor: "shiftHeld" },
    },
    {
        id: "agent:link:middleclick",
        area: "Agent",
        gesture: "middleclick",
        get where() {
            return t("tips.where.onALinkInAnAgentPane");
        },
        get label() {
            return t("tips.row.agentLinkMiddleclick");
        },
        source: { file: "frontend/app/element/link-open.ts", anchor: "if (e.button !== 1) return;" },
    },

    // ── Find ──
    {
        id: "find:enter",
        area: "Find",
        gesture: "key:Enter / shift+key:Enter",
        get where() {
            return t("tips.where.inAFindBar");
        },
        get label() {
            return t("tips.row.findEnter");
        },
        source: { file: "frontend/app/element/search-state.ts", anchor: "shiftKey" },
    },

    // ── Browser ──
    {
        id: "browser:keys",
        area: "Browser",
        gesture: "mod+key:L / mod+key:R / alt+key:← / alt+key:→",
        get where() {
            return t("tips.where.inABrowserPane");
        },
        get label() {
            return t("tips.row.browserKeys");
        },
        source: { file: "crates/cef/src/client/pane_shortcuts.rs", anchor: "Alt+Left — back" },
    },
    {
        id: "browser:tabs",
        area: "Browser",
        gesture: "mod+key:T / mod+key:W",
        get where() {
            return t("tips.where.inABrowserPane");
        },
        get label() {
            return t("tips.row.browserTabs");
        },
        source: { file: "crates/cef/src/client/pane_shortcuts.rs", anchor: "Ctrl+W — close this tab" },
    },
    {
        id: "browser:sidebutton",
        area: "Browser",
        gesture: "ctrl+sidebutton",
        get where() {
            return t("tips.where.overABrowserPane");
        },
        get label() {
            return t("tips.row.browserSidebutton");
        },
        source: { file: "crates/cef/src/browser_pane/hwnd.rs", anchor: "WM_XBUTTONUP" },
    },

    // ── Memory ──
    {
        id: "memory:divider",
        area: "Memory",
        gesture: "drag / dblclick / key:↑ / key:↓",
        get where() {
            return t("tips.where.onTheLineBetweenAnOpenEntrysToolbarAndItsText");
        },
        get label() {
            return t("tips.row.memoryDivider");
        },
        source: { file: "frontend/app/view/memory-editor/PinnedEditorLayout.tsx", anchor: "onDblClick={resetSplit}" },
    },

    // ── Atlas ──
    {
        id: "atlas:zoom",
        area: "Atlas",
        gesture: "wheel",
        get where() {
            return t("tips.where.overTheMap");
        },
        get label() {
            return t("tips.row.atlasZoom");
        },
        source: { file: "frontend/app/view/atlas/atlas-pan-zoom.ts", anchor: "wheelFactor(e)" },
    },
    {
        id: "atlas:pan",
        area: "Atlas",
        gesture: "drag",
        get where() {
            return t("tips.where.onTheMapsEmptyBackground");
        },
        get label() {
            return t("tips.row.atlasPan");
        },
        source: { file: "frontend/app/view/atlas/atlas-pan-zoom.ts", anchor: "viewport?.setPointerCapture(e.pointerId)" },
    },

    // ── Drone ──
    {
        id: "drone:zoom",
        area: "Drone",
        gesture: "wheel",
        get where() {
            return t("tips.where.overTheGraph");
        },
        get label() {
            return t("tips.row.droneZoom");
        },
        source: { file: "frontend/app/view/drone/drone-view.tsx", anchor: "const zoom = clampZoom(v.zoom * (e.deltaY < 0 ? 1.1 : 1 / 1.1));" },
    },
    {
        id: "drone:pan",
        area: "Drone",
        gesture: "drag / middleclick+drag",
        get where() {
            return t("tips.where.theGraphsEmptyBackgroundOrAnywhereWithTheMiddleButton");
        },
        get label() {
            return t("tips.row.dronePan");
        },
        source: { file: "frontend/app/view/drone/drone-view.tsx", anchor: "e.button === 1 || (e.button === 0 && isBackground(s, t))" },
    },
    {
        id: "drone:delete",
        area: "Drone",
        gesture: "key:Delete / key:Backspace",
        get where() {
            return t("tips.where.withANodeSelected");
        },
        get label() {
            return t("tips.row.droneDelete");
        },
        source: { file: "frontend/app/view/drone/drone-view.tsx", anchor: 'e.key === "Delete" || e.key === "Backspace"' },
    },
];

const MOD_LABEL: Record<string, [mac: string, other: string]> = {
    mod: ["⌘", "Ctrl"],
    ctrl: ["⌃", "Ctrl"],
    shift: ["⇧", "Shift"],
    alt: ["⌥", "Alt"],
};

const POINTER_LABEL: Record<string, () => string> = {
    click: () => t("tips.gesture.click"),
    dblclick: () => t("tips.gesture.dblclick"),
    tripleclick: () => t("tips.gesture.tripleclick"),
    middleclick: () => t("tips.gesture.middleclick"),
    rightclick: () => t("tips.gesture.rightclick"),
    drag: () => t("tips.gesture.drag"),
    wheel: () => t("tips.gesture.wheel"),
    drop: () => t("tips.gesture.drop"),
    sidebutton: () => t("tips.gesture.sidebutton"),
};

/** One gesture alternative ("shift+drag") as key-cap labels: ["Shift", "drag"], or ["⇧", "drag"] on macOS. */
function tokenLabels(alt: string, platform: KeyPlatform): string[] {
    const hold = alt.startsWith("hold:");
    const parts = (hold ? alt.slice(5) : alt).split("+").map((token) => {
        const mod = MOD_LABEL[token];
        if (mod) return platform === "mac" ? mod[0] : mod[1];
        if (token.startsWith("key:")) return token.slice(4);
        return POINTER_LABEL[token]?.() ?? token;
    });
    return hold ? [t("tips.gesture.hold"), ...parts] : parts;
}

/** A tip's gesture, per alternative, as key-cap labels for this platform. */
export function gestureLabels(tip: TipRow, platform: KeyPlatform): string[][] {
    return tip.gesture.split(" / ").map((alt) => tokenLabels(alt.trim(), platform));
}

/** A tip's label for this platform: each `{key:…}` shown as the Help pane shows keys. */
export function tipLabel(tip: TipRow, platform: KeyPlatform): string {
    return tip.label.replace(/\{key:([^}]+)\}/g, (_m, spec: string) => formatKey(spec, platform));
}

/** The tips that apply on `os`, in table order. */
export function tipsFor(os: NodeJS.Platform): TipRow[] {
    return TIPS.filter((tip) => !tip.os || tip.os.includes(os as "win32" | "darwin" | "linux"));
}
