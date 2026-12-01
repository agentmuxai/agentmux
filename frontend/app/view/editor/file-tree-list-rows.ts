// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// The editor tree's rows as the shared TreeList wants them. A path is the row's name, but the same path can be shown
// twice: when `/` is opened down to HOME, HOME's folders appear under HOME and again under `/`. Each occurrence gets
// an id of its own, so the list keeps both (and each its level and place); the first keeps the path itself as its id,
// so everything keyed by a path (the tab stop, the row to scroll to) means the first.

import type { TreeListRow } from "@/app/element/ui/TreeList";
import type { TreeRow } from "./tree-keyboard";

const SEP = "\u0000";

/** The path a list id stands for. */
export function pathOfId(id: string): string {
    const i = id.indexOf(SEP);
    return i < 0 ? id : id.slice(0, i);
}

export function listRows(rows: readonly TreeRow[]): TreeListRow<TreeRow>[] {
    const seen = new Map<string, number>();
    return rows.map((r) => {
        const n = seen.get(r.path) ?? 0;
        seen.set(r.path, n + 1);
        return {
            id: n === 0 ? r.path : `${r.path}${SEP}${n}`,
            attr: r.path,
            label: r.name,
            depth: r.depth,
            expanded: r.isDir ? r.expanded : undefined,
            data: r,
        };
    });
}
