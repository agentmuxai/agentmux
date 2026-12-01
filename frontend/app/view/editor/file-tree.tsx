// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Editor file-tree explorer — recursive tree + toolbar.
// State lives in FileTreeModel (file-tree-model.ts); this file is rendering.
//
// Tooltips use the `data-tip` CSS pattern (pure :hover::after, instant — no
// JS, no delay). SCSS rules in editor-view.scss scope `[data-tip]:hover::after`
// to the file-tree-toolbar so they don't leak to the rest of the editor.
//
// Keyboard (the WAI-ARIA tree pattern: roles, one tab stop, arrows over the
// visible rows), icons and the open file's mark:
// docs/specs/SPEC_EDITOR_TREE_KEYBOARD_ICONS_AND_CLICK_ZOOM_2026_10_16.md §3–§6.
// The key logic is pure, in tree-keyboard.ts.
//
// Spec: docs/specs/SPEC_EDITOR_FILE_TREE_2026-05-26.md
// Context menu: docs/specs/SPEC_FILE_TREE_CONTEXT_MENU_2026_06_14.md

import { mergeProps, Show, type JSX } from "solid-js";
import { IconButton } from "@/app/element/ui";
import { TreeList, type TreeListRow } from "@/app/element/ui/TreeList";
import { FileTreeModel } from "./file-tree-model";
import { createFileTreeState, type FileTreeProps } from "./file-tree-state";
import { NodeAfter, NodeRow, type TreeNodeProps } from "./file-tree-node";
import type { TreeRow } from "./tree-keyboard";

/** A row as the shared list wants it: its id is the path, and the row itself is what the Editor draws it from. */
const listRow = (r: TreeRow): TreeListRow<TreeRow> => ({
    id: r.path,
    label: r.name,
    depth: r.depth,
    expanded: r.isDir ? r.expanded : undefined,
    data: r,
});

export function FileTree(props: FileTreeProps): JSX.Element {
    const s = createFileTreeState(props);
    // What each row reads: the tree's props, with a click on a file previewing it and a double-click keeping it.
    const rowProps: TreeNodeProps = mergeProps(props, { onFileClick: s.preview, onFileDblClick: s.keep });

    return (
        <div class="file-tree">
            <FileTreeToolbar
                model={props.model}
                showHidden={props.showHidden}
                onToggleHidden={props.onToggleHidden}
                onHideTree={props.onHideTree}
            />
            <TreeList
                ref={s.setTreeRef}
                class="file-tree-body"
                itemClass="file-tree-item"
                idAttr="data-path"
                label="Files"
                rows={s.rows().map(listRow)}
                tabStop={s.tabStop()}
                isSelected={(path) => props.model.selectedPath() === path}
                registerItem={s.registerRow}
                renderRow={(row) => <NodeRow p={rowProps} row={() => row().data} />}
                renderAfter={(row) => <NodeAfter p={rowProps} row={() => row().data} />}
                onKeyDown={s.handleKeyDown}
                // Focus and selection go together: a click or Tab that lands
                // on a row selects it.
                // The new-entry input sits after its folder's item, not in one: focusing it selects that folder.
                onFocusIn={(e) => {
                    const target = e.target as HTMLElement;
                    const item = target.closest<HTMLElement>("[role=treeitem]");
                    if (item?.dataset.path) props.model.setSelectedPath(item.dataset.path);
                    else if (props.newEntry && target.closest(".file-tree-row--new-entry")) {
                        props.model.setSelectedPath(props.newEntry.parentPath);
                    }
                }}
                onContextMenu={s.handleBackgroundContextMenu}
            />
        </div>
    );
}

interface FileTreeToolbarProps {
    model: FileTreeModel;
    showHidden: boolean;
    onToggleHidden: () => void;
    onHideTree?: () => void;
}

function FileTreeToolbar(props: FileTreeToolbarProps): JSX.Element {
    return (
        <div class="file-tree-toolbar" data-zoom-scope="chrome">
            {/* The tree's own hide button; the editor's document bar has the
                one that shows it again. */}
            <Show when={props.onHideTree}>
                <IconButton
                    icon="angles-left"
                    label="Hide file tree"
                    density="compact"
                    onClick={() => props.onHideTree?.()}
                />
            </Show>
            <IconButton
                icon={props.showHidden ? "eye" : "eye-slash"}
                label={props.showHidden ? "Hide hidden files" : "Show hidden files"}
                density="compact"
                pressed={props.showHidden}
                onClick={props.onToggleHidden}
            />
            <IconButton
                icon="square-minus"
                label="Collapse all folders"
                density="compact"
                onClick={() => props.model.collapseAll()}
            />
            <IconButton
                icon="arrows-rotate"
                label="Refresh tree"
                density="compact"
                onClick={() => props.model.refresh()}
            />
        </div>
    );
}
