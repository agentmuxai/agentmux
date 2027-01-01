// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The page's big in-memory collections, by item count (docs/specs/SPEC_ATTACH_TO_LIVE_INSTANCE_2026_12_19.md, section 10.4).
 *
 * A store that can grow with use says how big it is here: `registerCollection("agent_documents", () => ({ owners, items, largest_owner_items }))`.
 * An attached agent reads the answer in the snapshot's `page` group, so "the page is slow with 40 panes and 9,000 transcript nodes" is
 * a number rather than a guess. A reader returns counts only, and never a key, an id or a value; the name is a fixed word chosen in
 * code. This file imports nothing, so a store can register without a cycle.
 */

export interface CollectionSize {
    /** How many owners hold items (panes, blocks). */
    owners: number;
    /** The items in all (nodes, atoms, entries). */
    items: number;
    /** The most items one owner holds. */
    largest_owner_items: number;
}

const readers = new Map<string, () => CollectionSize>();

/** Names a collection and how to count it. A second registration under the same name replaces the first. */
export function registerCollection(name: string, read: () => CollectionSize): void {
    readers.set(name, read);
}

const count = (v: number): number => (Number.isFinite(v) && v > 0 ? Math.round(v) : 0);

/** The sizes of what is registered, largest first. A reader that throws is left out: reading sizes never breaks the page. */
export function readCollections(): ({ name: string } & CollectionSize)[] {
    const out: ({ name: string } & CollectionSize)[] = [];
    for (const [name, read] of readers) {
        try {
            const s = read();
            out.push({ name, owners: count(s.owners), items: count(s.items), largest_owner_items: count(s.largest_owner_items) });
        } catch {
            // left out
        }
    }
    return out.sort((a, b) => b.items - a.items);
}

/** Test helper: forget every registration. */
export function __clearCollections(): void {
    readers.clear();
}
