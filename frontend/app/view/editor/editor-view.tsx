// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Editor view — file-tree column on the left + CodeMirror on the right.
// Tree visibility (model.treeExpandedAtom): hidden by the first button on the
// tree's toolbar, shown again by the button leading the document bar.
// Spec: docs/specs/SPEC_EDITOR_FILE_TREE_2026-05-26.md

import { createSignal, createUniqueId, onCleanup, onMount, Show, type Accessor, type JSX } from "solid-js";
import { ContextMenu } from "@/app/components/context-menu";
import { ConfirmModal } from "@/app/element/confirm-modal";
import { DocTabStrip } from "@/app/doc-tabs/DocTabStrip";
import type { DocTab } from "@/app/doc-tabs/doc-tabs";
import type { DocTabsModel } from "@/app/doc-tabs/doc-tabs-controller";
import type { EditorBuffer } from "@/app/store/editor-pane-state-store";
import { IconButton } from "@/app/element/ui";
import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";
import { TextViewerSwitch, ViewerHost } from "./viewers/viewer-host";
import { SaveAsInput } from "./editor-save-as-input";
import { TabNameInput, TabRenameLine } from "./editor-tab-name-input";
import { revealMenuItems } from "./editor-tab-reveal";
import { showAsMenuItems } from "./editor-tab-show-as";
import { isDroppedPath } from "./viewers/viewer-tabs";
import { MENU_ICON } from "@/app/util/menu-icons";
import { editorDocTabs } from "./editor-doc-tabs";
import { registerDocTabDropZone } from "@/app/doc-tabs/doc-tab-hosts";
import { FileTree } from "./file-tree";
import { MAIN_PART, zoomPartAttrs } from "@/app/store/zoom-parts";
import { TREE_PART } from "./editor-zoom-parts";
import "./editor-view.scss";
import { keyLabel } from "@/app/keybindings";
import { OpenFromRemoteModal } from "./open-from-remote-modal";
import { EditorEmptyState } from "./EditorEmptyState";
import { EditorDiskConflictPanel } from "./editor-disk-conflict-panel";
import { EditorCloseRefused } from "./editor-close-refused";
import { EditorUnsavedPanel } from "./editor-unsaved-panel";
import { gatedPlaceOf } from "./editor-protected-gate";
import { EditorErrorPanel, EditorLspBanner, EditorProtectedNotice, EditorLspStatusChip, EditorMarkdownPreview, EditorModeToolbar } from "./EditorPanels";
import { lspStatusChipText } from "./editor-lsp-status";
import type { EditorViewModel } from "./editor-model";
import { tip } from "@/app/element/tip";
import type { LspState } from "./lsp/lsp-client";
import type { CmHandle } from "./editor-cm-handle";
import { createPreviewFind } from "./editor-preview-find";
import { CodeMirrorSession } from "./editor-codemirror";
import {
    createNameBoxes,
    focusEditorBody,
    useEditorCommands,
    useEditorKeys,
    useFocusRegion,
    type EditorShows,
    type NameBoxes,
} from "./editor-commands";
import { copyToClipboard, useLspBanner, useTreeMenu, type TreeMenu } from "./editor-tree-state";
import { previewResizeHandler, treeResizeHandler, useEditorZoom } from "./editor-zoom-resize";
import { t } from "@/app/i18n/i18n";
import { useSurfaceTheme } from "@/app/store/surface-theme";

// ── Editor View Component ───────────────────────────────────────────────────

/**
 * The handful of shortcuts worth surfacing on the empty editor, in this
 * platform's notation. Not Save: there is nothing to save until a file is open.
 */
function editorEmptyShortcuts(): { keys: string[]; label: string }[] {
    return [
        { keys: [keyLabel("mod+f")], label: t("editorView.shortcutFind") },
        { keys: [keyLabel("mod+shift+v")], label: t("editorView.shortcutPreview") },
        { keys: [keyLabel("mod+="), keyLabel("mod+-")], label: t("editorView.shortcutZoom") },
    ];
}

/**
 * Load file-tree roots from the backend: $HOME (auto-expanded) plus every
 * reachable drive/mount (sibling roots, collapsed).
 */
function loadTreeRoots(model: EditorViewModel): void {
    void RpcApi.GetEditorRootsCommand(TabRpcClient, {}).then((res) => {
        if (res?.home) {
            void model.treeModel.setRootsAndLoad(res.home, res.drives ?? []);
        }
    });
}

export function EditorViewComponent(props: { model: EditorViewModel }): JSX.Element {
    const model = props.model;
    // Reactive ref: the markdown preview seeds `liveDoc` from the tab-change
    // effect, which guards on the container being mounted. On first open the
    // container mounts only AFTER content finishes loading (the body <Show>
    // gates on !loadingAtom), so a plain `let` ref left the effect early-
    // returning before the container existed → blank preview until a manual
    // Source/Preview toggle. A signal makes the effect re-run when the
    // container mounts, seeding the preview reliably.
    const [containerRef, setContainerRef] = createSignal<HTMLDivElement>();
    let rootRef: HTMLDivElement | undefined;
    const root = () => rootRef;
    const cm: CmHandle = { view: null };

    const emptyShortcuts = editorEmptyShortcuts;

    // Live CodeMirror doc text for the active tab — the markdown preview binds to this, NOT
    // model.contentAtom(): that memo only recomputes on file load / tab change (onContentChange
    // deliberately doesn't bump it on keystrokes), so it would render stale pre-edit text. It is
    // seeded whenever CM is (re)built or restored, and updated on every doc change.
    const [liveDoc, setLiveDoc] = createSignal("");
    // Markdown's preview, and CodeMirror itself, belong to the text viewer:
    // an image or a PDF tab shows its own viewer (viewers/viewer-host.tsx).
    const showsText = (): boolean => model.activeViewer() === "text";
    const isMarkdown = (): boolean => showsText() && model.languageAtom() === "markdown";
    const { contentZoomed, mainZoom, treeZoom } = useEditorZoom(model, cm, root);
    const shows: EditorShows = { showsText, isMarkdown, previewFind: createPreviewFind(mainZoom) };

    // The pane's tabs on the shared strip and keys (PLAN_EDITOR_ON_SHARED_DOC_TABS).
    const docTabs = editorDocTabs(model);
    const names = createNameBoxes(model, () => focusEditorBody(model, cm, root, shows));
    const focus = useFocusRegion(root);
    const runEditorCommand = useEditorCommands({ model, cm, root, docTabs, ...shows, focusRegion: focus.focusRegion, triggerSaveAs: names.triggerSaveAs, startRename: () => names.startRename() });
    useEditorKeys(root, docTabs, runEditorCommand);

    const surfaceTheme = useSurfaceTheme();
    const session = new CodeMirrorSession({ model, cm, root, container: containerRef, setLiveDoc, runEditorCommand });
    session.watchPolarity(surfaceTheme);
    session.provideStates();
    onMount(() => loadTreeRoots(model));
    session.mountInitial();
    session.useLiveEffects();

    // An Editor tab from another pane, dropped anywhere on this one, joins it.
    onMount(() => {
        if (rootRef) onCleanup(registerDocTabDropZone(rootRef, "editor", model.blockId));
    });
    session.watchTabClose();

    const tree = useTreeMenu(model);
    const banner = useLspBanner(session.lsp.lspState);
    const showTreeButton = () => !model.treeExpandedAtom() && !model.connection();

    return (
        <div
            ref={(el) => { rootRef = el; }}
            class="editor-view"
            classList={{ "editor-view--tree-collapsed": !model.treeExpandedAtom() }}
            onFocusIn={focus.trackFocusRegion}
            onFocusOut={focus.leaveFocusRegion}
        >
            <Show when={model.openFromRemoteAtom() && rootRef}>
                <OpenFromRemoteModal
                    blockRef={{ current: rootRef! }}
                    anchorRef={{ current: rootRef! }}
                    current={model.connection()}
                    onOpen={(host, path) => model.openFromRemote(host, path)}
                    onClose={() => model.setOpenFromRemote(false)}
                />
            </Show>
            <Show when={model.treeExpandedAtom()}>
                <EditorTreeColumn
                    model={model}
                    tree={tree}
                    focusRegion={focus.focusRegion}
                    treeZoom={treeZoom}
                    onResize={treeResizeHandler(model, treeZoom)}
                    onFocusEditor={() => focusEditorBody(model, cm, root, shows)}
                />
            </Show>
            <EditorMainColumn
                model={model}
                docTabs={docTabs}
                names={names}
                shows={shows}
                focusRegion={focus.focusRegion}
                mainZoom={mainZoom}
                contentZoomed={contentZoomed}
                lspState={session.lsp.lspState}
                banner={banner}
                liveDoc={liveDoc}
                setContainerRef={setContainerRef}
                emptyShortcuts={emptyShortcuts}
                showTreeButton={showTreeButton}
                onPreviewResize={previewResizeHandler(model, mainZoom)}
            />
            <EditorDialogs tree={tree} />
        </div>
    );
}

/** The file tree beside the document, and the handle that resizes it. */
function EditorTreeColumn(props: {
    model: EditorViewModel;
    tree: TreeMenu;
    focusRegion: Accessor<"tree" | "body" | null>;
    treeZoom: Accessor<number>;
    onResize: (e: MouseEvent) => void;
    onFocusEditor: () => void;
}): JSX.Element {
    const { model, tree } = props;
    return (
        <>
            <div
                class="editor-tree-column editor-region"
                classList={{ "editor-region--focused": props.focusRegion() === "tree" }}
                // The stored width is the tree's at 100%: it is drawn that much wider at a higher level.
                style={{
                    width: `${model.treeWidthAtom() * props.treeZoom()}px`,
                    flex: `0 1 ${model.treeWidthAtom() * props.treeZoom()}px`,
                }}
            >
                {/* The tree's part of the pane: its own zoom (`editor:tree_zoom`), never the chrome's. */}
                <div class="editor-tree-zoom" tabindex="-1" {...zoomPartAttrs(TREE_PART)} data-zoom-scope="pane" style={{ zoom: props.treeZoom(), "--editor-tree-zoom": props.treeZoom() } as JSX.CSSProperties}>
                <FileTree
                    model={model.treeModel}
                    activeFilePath={gatedPlaceOf(model) ? "" : model.filePathAtom()}
                    showHidden={model.showHiddenAtom()}
                    onFileClick={(path) => void model.openFilePreview(path)}
                    onFileDblClick={(path) => void model.openFile(path)}
                    onToggleHidden={() => void model.toggleShowHidden()}
                    onHideTree={() => void model.toggleTreeExpanded()}
                    onContextMenu={tree.handleTreeContextMenu}
                    renamingPath={tree.renamingPath()}
                    onRenameConfirm={(path, name) => void tree.handleRenameConfirm(path, name)}
                    onRenameCancel={() => tree.setRenamingPath(null)}
                    newEntry={tree.newEntry()}
                    onNewEntryConfirm={(parent, name, kind) => void tree.handleNewEntryConfirm(parent, name, kind)}
                    onNewEntryCancel={() => tree.setNewEntry(null)}
                    onStartRename={(path) => tree.setRenamingPath(path)}
                    onFocusEditor={props.onFocusEditor}
                />
                </div>
            </div>
            <div
                class="editor-tree-resize-handle"
                onMouseDown={props.onResize}
                {...tip(t("editorView.resizeTree"), { label: true })}
            />
        </>
    );
}

/** The document column: the tab bar, the notices, and the body (CodeMirror, a viewer or the empty state). */
function EditorMainColumn(props: {
    model: EditorViewModel;
    docTabs: DocTabsModel<EditorBuffer>;
    names: NameBoxes;
    shows: EditorShows;
    focusRegion: Accessor<"tree" | "body" | null>;
    mainZoom: Accessor<number>;
    contentZoomed: Accessor<boolean>;
    lspState: Accessor<LspState | null>;
    banner: ReturnType<typeof useLspBanner>;
    liveDoc: Accessor<string>;
    setContainerRef: (el: HTMLDivElement) => void;
    emptyShortcuts: () => { keys: string[]; label: string }[];
    showTreeButton: () => boolean;
    onPreviewResize: (e: MouseEvent) => void;
}): JSX.Element {
    const { model, docTabs, banner } = props;
    const { showsText, isMarkdown } = props.shows;
    const lspState = props.lspState;
    const statusChipText = (): string => lspStatusChipText(lspState(), model.languageAtom());
    const statusChipKind = (): string => {
        const s = lspState();
        return s?.kind ?? "none";
    };
    return (
        <>
            {/* The focus line only says something beside the tree. */}
            <div
                class="editor-main-column"
                classList={{
                    "editor-region": model.treeExpandedAtom(),
                    "editor-region--focused": model.treeExpandedAtom() && props.focusRegion() === "body",
                }}
            >
                {/* The document's part of the pane: the pane's own zoom (`term:zoom`). A PDF's tab strip and
                    viewer bar follow chrome zoom, as before (`data-zoom-scope`). */}
                <div
                    class="editor-main-zoom"
                    {...zoomPartAttrs(MAIN_PART)}
                    data-zoom-scope={props.contentZoomed() ? "chrome" : undefined}
                    style={{ zoom: props.mainZoom(), "--editor-main-zoom": props.mainZoom() } as JSX.CSSProperties}
                >
                <EditorTabBar model={model} docTabs={docTabs} names={props.names} showTreeButton={props.showTreeButton} />

                <Show when={isMarkdown() && model.tabsAtom().length > 0}>
                    <EditorModeToolbar model={model} />
                </Show>

                <Show when={model.loadingAtom()}>
                    <div class="editor-loading">{t("editorView.loading")}</div>
                </Show>

                {/* Full-pane error panel when a file failed to load (invalid path, permission
                    denied, binary): replaces the CodeMirror body for the active tab while the
                    error sticks. Errors with content already loaded (save failures) still show
                    in the top banner below. */}
                <Show when={model.errorAtom() && model.activeTabAtom() && !model.activeTabAtom()?.contentLoaded}>
                    <EditorErrorPanel model={model} />
                </Show>

                {/* A restored tab in a folder macOS asks about waits here for the person's Open. */}
                <Show when={gatedPlaceOf(model)}>
                    <EditorProtectedNotice model={model} />
                </Show>

                <Show when={model.errorAtom() && model.activeTabAtom()?.contentLoaded}>
                    <div class="editor-error">{model.errorAtom()}</div>
                </Show>

                {/* LSP install banner — appears when the language server's binary
                    isn't on PATH. Dismissable per session via the X button. */}
                <Show when={banner.lspBannerVisible()}>
                    <EditorLspBanner state={lspState} onDismiss={banner.dismissBanner} onCopy={copyToClipboard} />
                </Show>

                <EditorUnsavedPanel question={model.unsavedQuestion} />
                <EditorCloseRefused blockId={model.blockId} />
                <Show when={model.diskConflicts.has(model.activeIdAtom() ?? undefined) || model.diskConflicts.isGone(model.activeIdAtom() ?? undefined)}>
                    <EditorDiskConflictPanel model={model} />
                </Show>

                <EditorBody
                    model={model}
                    shows={props.shows}
                    liveDoc={props.liveDoc}
                    setContainerRef={props.setContainerRef}
                    emptyShortcuts={props.emptyShortcuts}
                    showTreeButton={props.showTreeButton}
                    onPreviewResize={props.onPreviewResize}
                />

                {/* LSP status chip — bottom-of-pane indicator. Only shown when
                    there's an active client (i.e. an LSP-supported file is open). */}
                <Show when={showsText() && lspState() && lspState()?.kind !== "disposed"}>
                    <EditorLspStatusChip kind={statusChipKind()} text={statusChipText()} />
                </Show>
                </div>
            </div>
        </>
    );
}

/**
 * The document tab bar; while the tree is hidden, the button that shows it leads the bar. A
 * double-click on a tab, its menu or F2 opens the tab's name box: a file is renamed, an Untitled
 * document saved under the name (SPEC_EDITOR_TAB_RENAME). The line under the bar belongs to that box.
 */
function EditorTabBar(props: {
    model: EditorViewModel;
    docTabs: DocTabsModel<EditorBuffer>;
    names: NameBoxes;
    showTreeButton: () => boolean;
}): JSX.Element {
    const { model, docTabs } = props;
    const { saveAs, rename, startRename, renameOnDoubleClick } = props.names;
    const lineId = createUniqueId();
    const [lineLeft, setLineLeft] = createSignal(0);
    const naming = (tabId: string): boolean => rename.tabId() === tabId;
    const menuItems = (tab: DocTab<EditorBuffer>): ContextMenuItem[] => {
        const why = rename.refusal(tab.payload);
        return [
            {
                label: tab.payload.isScratch ? t("editorView.saveAs") : t("editorTreeMenu.rename"),
                icon: tab.payload.isScratch ? MENU_ICON.saveAs : MENU_ICON.rename,
                enabled: !why,
                sublabel: why ?? undefined,
                // Once the menu has closed: it must not take the keyboard back from the box.
                click: () => void setTimeout(() => startRename(tab.id), 0),
            },
            ...revealMenuItems(model, tab),
            ...showAsMenuItems(model, tab),
        ];
    };
    return (
        <>
            <DocTabStrip
                ctl={docTabs}
                docType="editor"
                zoomScope="chrome"
                blockId={model.blockId}
                show={() => props.showTreeButton() || docTabs.tabs().length > 0}
                leading={
                    // While the tree is hidden, the button that shows it
                    // leads the document bar (the tree's own toolbar hides
                    // it). An editor on a remote host has no tree.
                    <Show when={props.showTreeButton()}>
                        <IconButton
                            icon="folder-tree"
                            label={t("editorView.showTree")}
                            density="compact"
                            class="editor-tree-toggle"
                            onClick={() => void model.toggleTreeExpanded()}
                        />
                    </Show>
                }
                tooltipOf={(t) => t.payload.filePath}
                pathOf={(t) => (t.payload.isScratch || isDroppedPath(t.payload.filePath) ? undefined : t.payload.filePath || undefined)}
                // Not while one of its boxes is open: the path would sit on the line under the box.
                tooltipOff={(t) => saveAs.saveAsTabId() === t.id || naming(t.id)}
                addTitle={t("editorView.newScratch", { keys: keyLabel("ctrl+t") })}
                // Not while one of its boxes is open: the drag would take
                // the box's text selection.
                canDrag={(t) => saveAs.saveAsTabId() !== t.id && !naming(t.id)}
                tabClass={(t) => ({ "editor-tab--saveas": saveAs.saveAsTabId() === t.id || naming(t.id) })}
                renderLabel={(t) =>
                    saveAs.saveAsTabId() === t.id ? (
                        <SaveAsInput onConfirm={(path) => void saveAs.handleSaveAsConfirm(path)} onCancel={() => saveAs.setSaveAsTabId(null)} />
                    ) : naming(t.id) ? (
                        <TabNameInput rename={rename} lineId={lineId} onPlaced={setLineLeft} />
                    ) : undefined
                }
                onRename={(t) => renameOnDoubleClick(t.id)}
                menuItems={menuItems}
            />
            <TabRenameLine rename={rename} id={lineId} left={lineLeft} />
        </>
    );
}

/** The document body: CodeMirror or a viewer with the Markdown preview beside it, or the empty state. */
function EditorBody(props: {
    model: EditorViewModel;
    shows: EditorShows;
    liveDoc: Accessor<string>;
    setContainerRef: (el: HTMLDivElement) => void;
    emptyShortcuts: () => { keys: string[]; label: string }[];
    showTreeButton: () => boolean;
    onPreviewResize: (e: MouseEvent) => void;
}): JSX.Element {
    const { model } = props;
    const { showsText, isMarkdown } = props.shows;
    return (
        <Show
            when={
                model.filePathAtom() &&
                !model.loadingAtom() &&
                !gatedPlaceOf(model) &&
                // Don't render CodeMirror when the active tab failed
                // to load — the centered error panel takes the body.
                !(model.errorAtom() && model.activeTabAtom() && !model.activeTabAtom()?.contentLoaded)
            }
            fallback={<EditorEmptyState shortcuts={props.emptyShortcuts} onOpenFromRemote={() => model.setOpenFromRemote(true)} showTreeHint={props.showTreeButton} />}
        >
            <div class="editor-body-wrap">
                <Show when={!showsText()} fallback={<TextViewerSwitch model={model} />}>
                    <ViewerHost model={model} />
                </Show>
                <div
                    class="editor-codemirror"
                    ref={props.setContainerRef}
                    style={{
                        display: !showsText() || (isMarkdown() && model.editorMode() === "preview") ? "none" : undefined,
                    }}
                />
                <Show when={isMarkdown() && model.editorMode() === "split"}>
                    <div
                        class="editor-preview-divider"
                        onMouseDown={props.onPreviewResize}
                        {...tip(t("editorView.resizePreview"), { label: true })}
                    />
                </Show>
                <Show when={isMarkdown() && model.editorMode() !== "source"}>
                    <EditorMarkdownPreview model={model} text={props.liveDoc} find={props.shows.previewFind} />
                </Show>
            </div>
        </Show>
    );
}

/** The file tree's context menu and the confirmation dialog, above everything. */
function EditorDialogs(props: { tree: TreeMenu }): JSX.Element {
    const { tree } = props;
    return (
        <>
            {/* File-tree context menu — rendered via Portal above everything */}
            <Show when={tree.ctxMenu()}>
                {(menu) => (
                    <ContextMenu
                        items={menu().items}
                        x={menu().x}
                        y={menu().y}
                        onClose={() => tree.setCtxMenu(null)}
                    />
                )}
            </Show>

            {/* Delete confirmation modal — replaces window.confirm() */}
            <Show when={tree.deleteConfirm()}>
                {(dc) => (
                    <ConfirmModal
                        open={true}
                        scope="pane"
                        title={dc().title}
                        description={dc().message}
                        confirmLabel={dc().confirmLabel ?? t("vault.entries.delete")}
                        destructive
                        onConfirm={() => { dc().onConfirm(); tree.setDeleteConfirm(null); }}
                        onCancel={() => tree.setDeleteConfirm(null)}
                    />
                )}
            </Show>
        </>
    );
}
