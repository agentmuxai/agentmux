// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * A list that keeps each item's element for as long as its key is in the list.
 *
 * What a store hands out is rebuilt whenever anything in it changes, so an item is a new object each time with the same
 * key. `<For>` follows the object, and would throw away every element and make it again: the element under a pointer
 * that rests on it goes, and with it its tooltip's anchor, its focus and its cursor, and a list of a hundred cards
 * re-mounts every chip of every card on each refresh. Here the element stays and only what it reads from the item changes.
 */

import { createMemo, For, type Accessor, type JSX } from "solid-js";

const sameKeys = (a: readonly string[], b: readonly string[]) => a.length === b.length && a.every((key, i) => key === b[i]);

/**
 * The items with a key each, in order. A key that a second item repeats is made unique (the first keeps it), so a list that
 * repeats one still shows every item, as `<For>` would.
 */
export function withUniqueKeys<T>(items: readonly T[], keyOf: (item: T) => string): Array<readonly [string, T]> {
    const seen = new Map<string, number>();
    return items.map((item) => {
        const key = keyOf(item);
        const n = seen.get(key) ?? 0;
        seen.set(key, n + 1);
        return [n === 0 ? key : `${key}\u0000${n}`, item] as const;
    });
}

/** Whether two objects hold the same values, field by field (a field that is an object or a node counts as changed). */
export function shallowEqual<T extends object>(a: T, b: T): boolean {
    if (a === b) return true;
    const keys = Object.keys(a) as Array<keyof T>;
    return keys.length === Object.keys(b).length && keys.every((k) => a[k] === b[k]);
}

export function ByKeyOf<T>(props: {
    each: readonly T[];
    keyOf: (item: T) => string;
    /** When two objects for one key are the same item, so nothing that reads it runs again. Default: the same object. */
    same?: (a: T, b: T) => boolean;
    /** One item's node: `item()` is the item now, which changes while the node stays. */
    children: (item: Accessor<T>, key: string) => JSX.Element;
}): JSX.Element {
    const keyed = createMemo(() => withUniqueKeys(props.each, props.keyOf));
    const keys = createMemo(() => keyed().map(([key]) => key), [], { equals: sameKeys });
    const byKey = createMemo(() => new Map(keyed()));
    return (
        <For each={keys()}>
            {(key) => {
                // An item that has just gone is read once more before its node does: the last one stands in.
                const item = createMemo<T>((last) => (byKey().has(key) ? byKey().get(key)! : last!), undefined, {
                    equals: (a, b) => (props.same ? props.same(a, b) : a === b),
                });
                return props.children(item, key);
            }}
        </For>
    );
}
