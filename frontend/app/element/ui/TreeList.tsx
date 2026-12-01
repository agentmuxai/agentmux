// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// TreeList: a tree drawn as one flat list of rows (the WAI-ARIA tree pattern: role=tree, each row a treeitem with
// aria-level, -posinset, -setsize and -expanded, one row in the Tab order). It draws no row itself: the host gives
// rows as plain data and `renderRow` draws what is inside each item, so a file tree, a settings tree or any other
// can share the markup, the roving tab stop and the row bookkeeping. The keys, the data and what a click does stay
// with the host. It imports nothing from app/fs or a view.
// docs/specs/SPEC_FILE_BROWSER_PANE_2026_10_01.md section 12 (phase 4).

import { createMemo, For, onCleanup, type Accessor, type JSX } from "solid-js";

/** One visible row, in display order. */
export interface TreeListRow<T = unknown> {
    /** Names the row among the rows shown: no two share one. */
    id: string;
    /** What the id attribute carries, when that is not the id itself (two rows may stand for one thing). */
    attr?: string;
    /** The row's accessible name. */
    label: string;
    /** 0 for a top-level row. */
    depth: number;
    /** Undefined for a row that cannot open; else whether it is open. */
    expanded?: boolean;
    /** What the host draws it from. */
    data: T;
}

/** A row's place among the rows with the same parent: its number from 1, and how many there are. */
export interface TreePlace {
    pos: number;
    size: number;
}

/** Each row's place among its siblings (the rows of one parent, which are next to each other at one depth). */
export function placesIn(rows: readonly { id: string; depth: number }[]): Map<string, TreePlace> {
    const places = new Map<string, TreePlace>();
    const open: { depth: number; members: TreePlace[] }[] = [];
    const all: TreePlace[][] = [];
    for (const row of rows) {
        while (open.length > 0 && open[open.length - 1].depth > row.depth) open.pop();
        let group = open[open.length - 1];
        if (!group || group.depth < row.depth) {
            group = { depth: row.depth, members: [] };
            open.push(group);
            all.push(group.members);
        }
        const place: TreePlace = { pos: group.members.length + 1, size: 0 };
        group.members.push(place);
        places.set(row.id, place);
    }
    for (const members of all) for (const place of members) place.size = members.length;
    return places;
}

export interface TreeListProps<T> {
    rows: readonly TreeListRow<T>[];
    /** The tree's accessible name. */
    label: string;
    /** Draws what is inside a row's item. The row is an accessor: an item stays when its row changes. */
    renderRow: (row: Accessor<TreeListRow<T>>) => JSX.Element;
    /** Drawn after a row's item, outside it (a folder's loading line, an input for a new entry). */
    renderAfter?: (row: Accessor<TreeListRow<T>>) => JSX.Element;
    /** The row in the Tab order. */
    tabStop: string | null;
    /** The selected row, by id: aria-selected. */
    isSelected?: (id: string) => boolean;
    /** The attribute that carries a row's id on its item (default `data-id`). */
    idAttr?: string;
    class?: string;
    itemClass?: string;
    ref?: (el: HTMLDivElement) => void;
    /** Called as an item mounts (true) and unmounts (false), so the host can focus a row by id. */
    registerItem?: (id: string, el: HTMLElement, mounted: boolean) => void;
    onKeyDown?: (e: KeyboardEvent) => void;
    onFocusIn?: (e: FocusEvent) => void;
    onContextMenu?: (e: MouseEvent) => void;
}

const sameIds = (a: string[], b: string[]): boolean => a.length === b.length && a.every((id, i) => id === b[i]);

export function TreeList<T>(props: TreeListProps<T>): JSX.Element {
    // Items are kept by id, not by row object: a row's object changes whenever the tree does, and an item that were
    // rebuilt each time would lose the focus the keyboard is on.
    const ids = createMemo(() => props.rows.map((r) => r.id), [], { equals: sameIds });
    const byId = createMemo(() => new Map(props.rows.map((r) => [r.id, r] as const)));
    const places = createMemo(() => placesIn(props.rows));
    const idAttr = () => props.idAttr ?? "data-id";

    return (
        <div
            ref={props.ref}
            class={props.class}
            role="tree"
            aria-label={props.label}
            onKeyDown={props.onKeyDown}
            onFocusIn={props.onFocusIn}
            onContextMenu={props.onContextMenu}
        >
            <For each={ids()}>
                {(id) => {
                    const row = createMemo<TreeListRow<T>>((prev) => byId().get(id) ?? prev, byId().get(id) as TreeListRow<T>);
                    const place = () => places().get(id);
                    return (
                        <>
                            <div
                                ref={(el) => {
                                    props.registerItem?.(id, el, true);
                                    onCleanup(() => props.registerItem?.(id, el, false));
                                }}
                                class={props.itemClass}
                                role="treeitem"
                                {...{ [idAttr()]: row().attr ?? id }}
                                tabIndex={props.tabStop === id ? 0 : -1}
                                aria-label={row().label}
                                aria-level={row().depth + 1}
                                aria-posinset={place()?.pos}
                                aria-setsize={place()?.size}
                                aria-expanded={row().expanded}
                                aria-selected={props.isSelected?.(id) ? true : undefined}
                            >
                                {props.renderRow(row)}
                            </div>
                            {props.renderAfter?.(row)}
                        </>
                    );
                }}
            </For>
        </div>
    );
}
