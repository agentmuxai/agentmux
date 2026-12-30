// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Sensitive operations that were under way and may have happened or not: srv publishes
 * `sensitive:unknown` with `open` true, again at each start, until the person answers that they saw
 * it or it is known after all; then with `open` false. The events are global, so one subscription
 * serves every pane that shows them.
 */

import { createSignal, type Accessor } from "solid-js";
import { onMuxEvent } from "@/app/store/mps";
import { WpsEvent } from "@/app/store/mps-events";
import { readMuxEventHistory } from "@/app/store/mps-history";
import type { SensitiveUnknownEvent } from "@/types/rpc/SensitiveUnknownEvent";

/** How many of the events srv keeps for a window that opens later. */
const REPLAY_EVENTS = 64;

export interface SensitiveNote {
    request_id: string;
    /** What to say, srv's own words. */
    text: string;
}

/** The notes after one more event: a new one is added, one that is no longer open goes. Anything else changes nothing. */
export function withEvent(notes: SensitiveNote[], data: unknown): SensitiveNote[] {
    const e = data as Partial<SensitiveUnknownEvent> | null;
    if (!e || typeof e.request_id !== "string" || typeof e.open !== "boolean") return notes;
    const id = e.request_id;
    const known = notes.some((n) => n.request_id === id);
    if (!e.open) return known ? notes.filter((n) => n.request_id !== id) : notes;
    return known || typeof e.text !== "string" || !e.text ? notes : [...notes, { request_id: id, text: e.text }];
}

const [notes, setNotes] = createSignal<SensitiveNote[]>([]);
let users = 0;
let stop: (() => void) | null = null;

function begin(): () => void {
    // What the live events said of a request stands: a history read that lands later doesn't change it.
    const live = new Set<string>();
    let disposed = false;
    const unsub = onMuxEvent(WpsEvent.SensitiveUnknown, (e) => {
        if (typeof e?.request_id === "string") live.add(e.request_id);
        setNotes((list) => withEvent(list, e));
    });
    void readMuxEventHistory(WpsEvent.SensitiveUnknown, "", REPLAY_EVENTS)
        .catch(() => [])
        .then((history) => {
            if (disposed) return;
            const earlier = history.filter((e) => !live.has(e.request_id));
            setNotes((list) => earlier.reduce<SensitiveNote[]>(withEvent, list));
        });
    return () => {
        unsub();
        disposed = true;
        setNotes([]);
    };
}

/** The notes to show now. Call once per component that shows them; the returned `release` goes in its cleanup. */
export function useSensitiveNotes(): { notes: Accessor<SensitiveNote[]>; release: () => void } {
    if (users++ === 0) stop = begin();
    let released = false;
    return {
        notes,
        release: () => {
            if (released) return;
            released = true;
            if (--users === 0) {
                stop?.();
                stop = null;
            }
        },
    };
}
