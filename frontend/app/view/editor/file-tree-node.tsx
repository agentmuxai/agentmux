// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// What goes inside one row of the editor file tree. The shared TreeList (app/element/ui) draws the treeitem around
// it; this is the row's line (chevron, icon, name or the rename input, symlink mark) and, after an open folder's
// row, its loading or error line and the new-entry input.

import { createMemo, Show, type Accessor, type JSX } from "solid-js";
import { fileIcon } from "./file-icons";
import type { FileTreeModel } from "./file-tree-model";
import { InlineInput } from "./file-tree-inline-input";
import { isOpenFile, type TreeRow } from "./tree-keyboard";
import { tip } from "@/app/element/tip";

/** How long a new entry's box holds on to the focus after it appears (the menu that opened it is closing). */
const NEW_ENTRY_KEEP_FOCUS_MS = 400;

/** What every row of the tree reads: the tree's model and callbacks, the same for each row. */
export interface TreeNodeProps {
    model: FileTreeModel;
    activeFilePath: string;
    onFileClick: (path: string) => void;
    onFileDblClick?: (path: string) => void;
    onContextMenu?: (path: string | null, isDir: boolean, e: MouseEvent) => void;
    renamingPath?: string | null;
    onRenameConfirm?: (path: string, newName: string) => void;
    onRenameCancel?: () => void;
    newEntry?: { parentPath: string; kind: "file" | "dir" } | null;
    onNewEntryConfirm?: (parentPath: string, name: string, kind: "file" | "dir") => void;
    onNewEntryCancel?: () => void;
}

/** What a row derives from the model and the tree's props, and what its clicks do. */
function createRowState(props: TreeNodeProps, row: Accessor<TreeRow>) {
    const isOpen = createMemo(() => !row().isDir && isOpenFile(row().path, props.activeFilePath));
    const isSelected = createMemo(() => props.model.selectedPath() === row().path);
    const isRenaming = createMemo(() => props.renamingPath === row().path);
    const icon = createMemo(() => fileIcon(row().name, row().isDir, row().expanded));

    const handleClick = (e: MouseEvent) => {
        e.stopPropagation();
        if (row().isDir) {
            void props.model.toggleExpand(row().path);
        } else {
            props.onFileClick(row().path);
        }
    };

    const handleDblClick = (e: MouseEvent) => {
        if (row().isDir) return;
        e.stopPropagation();
        props.onFileDblClick?.(row().path);
    };

    const handleContextMenu = (e: MouseEvent) => {
        if (props.onContextMenu) {
            e.preventDefault();
            e.stopPropagation();
            props.onContextMenu(row().path, row().isDir, e);
        }
    };

    return { isOpen, isSelected, isRenaming, icon, handleClick, handleDblClick, handleContextMenu };
}

/** The row's own line: chevron, icon and name (or the rename input), and the symlink mark. */
export function NodeRow(props: { p: TreeNodeProps; row: Accessor<TreeRow> }): JSX.Element {
    const p = props.p;
    const row = props.row;
    const n = createRowState(p, row);
    return (
        <div
            class="file-tree-row"
            classList={{
                "file-tree-row--open": n.isOpen(),
                "file-tree-row--selected": n.isSelected(),
                "file-tree-row--dir": row().isDir,
                "file-tree-row--renaming": n.isRenaming(),
            }}
            style={{ "padding-left": `${4 + row().depth * 16}px` }}
            onClick={n.isRenaming() ? undefined : n.handleClick}
            onDblClick={n.handleDblClick}
            onContextMenu={n.handleContextMenu}
            {...tip(n.isRenaming() ? undefined : row().path)}
        >
            <Show when={row().isDir} fallback={<span class="file-tree-chevron-spacer" />}>
                <i class={`fa fa-chevron-${row().expanded ? "down" : "right"} file-tree-chevron`} />
            </Show>
            <Show
                when={!n.isRenaming()}
                fallback={
                    <InlineInput
                        initialValue={row().name}
                        onConfirm={(v) => p.onRenameConfirm?.(row().path, v)}
                        onCancel={() => p.onRenameCancel?.()}
                    />
                }
            >
                <i class={`${n.icon().icon} file-tree-icon file-tree-icon--${n.icon().tone}`} aria-hidden="true" />
                <span class="file-tree-label">{row().name}</span>
                <Show when={row().isSymlink}>
                    <span class="file-tree-symlink" aria-label="symlink">
                        ↗
                    </span>
                </Show>
            </Show>
        </div>
    );
}

/** After an open folder's row: its loading or error line, and the new-entry input if it is the parent. */
export function NodeAfter(props: { p: TreeNodeProps; row: Accessor<TreeRow> }): JSX.Element {
    const p = props.p;
    const row = props.row;
    const phase = () => (row().isDir && row().expanded ? p.model.getNodeData(row().path) : undefined);
    const pad = () => ({ "padding-left": `${4 + (row().depth + 1) * 16}px` });
    return (
        <Show when={row().isDir && row().expanded}>
            <Show when={phase()?.phase === "loading"}>
                <div class="file-tree-loading" style={pad()}>
                    Loading…
                </div>
            </Show>
            <Show when={phase()?.phase === "error"}>
                <div class="file-tree-error" style={pad()}>
                    ⚠ {phase()?.error}
                </div>
            </Show>
            {/* New-entry placeholder: rendered right after the folder it will be made in */}
            <Show when={p.newEntry?.parentPath === row().path}>
                <NewEntryRow p={p} depth={row().depth + 1} />
            </Show>
        </Show>
    );
}

/** The inline input for a new file or folder, shown inside the folder it will be made in. */
function NewEntryRow(props: { p: TreeNodeProps; depth: number }): JSX.Element {
    const p = props.p;
    return (
        <div class="file-tree-row file-tree-row--new-entry" style={{ "padding-left": `${4 + props.depth * 16}px` }}>
            <span class="file-tree-chevron-spacer" />
            <i
                class={(() => {
                    const { icon, tone } = fileIcon("", p.newEntry?.kind === "dir");
                    return `${icon} file-tree-icon file-tree-icon--${tone}`;
                })()}
                aria-hidden="true"
            />
            <InlineInput
                initialValue=""
                placeholder={p.newEntry?.kind === "dir" ? "folder name" : "file name"}
                keepFocusMs={NEW_ENTRY_KEEP_FOCUS_MS}
                onConfirm={(v) => {
                    if (p.newEntry) {
                        p.onNewEntryConfirm?.(p.newEntry.parentPath, v, p.newEntry.kind);
                    }
                }}
                onCancel={() => p.onNewEntryCancel?.()}
            />
        </div>
    );
}
