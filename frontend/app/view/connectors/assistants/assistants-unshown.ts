// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** Connection ids whose token was dropped before anyone saw it. The token itself is never kept. */

import { createRoot, createSignal } from "solid-js";

const dropped = createRoot(() => {
    const [ids, setIds] = createSignal<ReadonlySet<string>>(new Set());
    return {
        ids,
        note(id: string) {
            if (id === "" || ids().has(id)) return;
            const next = new Set(ids());
            next.add(id);
            setIds(next);
        },
        reset() {
            setIds(new Set<string>());
        },
    };
});

/** Remember a connection whose token was not shown. Pass the connection id only. */
export function noteTokenUnshown(id: string): void {
    dropped.note(id);
}

/** True when this connection's token was dropped before it was shown. */
export function tokenUnshown(id: string): boolean {
    return dropped.ids().has(id);
}

/** The ids, so the list can be read again when one is added. */
export function unshownTokenIds(): ReadonlySet<string> {
    return dropped.ids();
}

/** Tests start from an empty set, as a fresh launch does. */
export function resetUnshownTokens(): void {
    dropped.reset();
}
