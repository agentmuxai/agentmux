// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The demo remembers a visitor. What they change is kept in their browser's local storage, so it is there after a
 * refresh or on a later visit, in the home page's frame and at /demo/ alike. Nothing is sent anywhere. Open pages do
 * not follow each other live: each reads the save when it loads.
 */

import { createStore, type DemoStore, finishStory } from "./answer";
import {
    AGENTS,
    DEMO,
    seedAgentLines,
    seedEditorFile,
    seedKanban,
    seedNeutralAgentLines,
    seedObjects,
    STORY_DONE,
} from "./seed";
import { shellText } from "./shell";
import { settle, type TurnState } from "./turns";

export const SAVE_KEY = "agentmux-demo-state";
/** Raise when what is saved changes shape; the demo's own content is told apart by its fingerprint. */
const SAVE_FORMAT = 1;
export const SAVE_DELAY_MS = 300;

type Obj = Record<string, unknown>;
type SavedTurn = Omit<TurnState, "seen"> & { seen: string[] };

type State = {
    objects: Obj[];
    made: DemoStore["made"];
    settings: Obj;
    saved: DemoStore["saved"];
    shells: DemoStore["shells"];
    story: DemoStore["story"];
    logs: DemoStore["logs"];
    turns: Record<string, SavedTurn>;
    statusVersion: number;
};

/**
 * `at` is when the visitor last clicked or typed in the page that wrote it, not when it was written: a page that is only
 * still playing a reply must not count as newer than what the visitor has just done elsewhere. `state` is null once the
 * visitor has reset the demo: a page left open from before must not put theirs back.
 */
type Save = { version: string; by: string; at: number; state: State | null };

/** A new demo with different content starts visitors fresh instead of showing them a mix of the two. */
export function demoVersion(): string {
    const answered = { paymentProvider: "Stripe", movedCard: false, phase: STORY_DONE };
    const content = JSON.stringify([
        [...seedObjects()],
        seedAgentLines(0),
        AGENTS.map((agent) => seedNeutralAgentLines(0, agent.blockId)),
        // What the asking agent says after the answer.
        seedNeutralAgentLines(0, DEMO.askerBlock, answered),
        seedKanban(0),
        [seedEditorFile(DEMO.editorFile), seedEditorFile(DEMO.productFile)],
        shellText(),
        createStore("seed").settings,
    ]);
    let hash = 0x811c9dc5;
    for (let i = 0; i < content.length; i++) hash = Math.imul(hash ^ content.charCodeAt(i), 0x01000193);
    return `${SAVE_FORMAT}-${(hash >>> 0).toString(36)}`;
}

function snapshot(store: DemoStore): State {
    const turns = Object.entries(store.turns).map(([slug, turn]) => [slug, { ...turn, seen: [...turn.seen] }]);
    return {
        objects: store.list(),
        made: store.made,
        settings: store.settings,
        saved: store.saved,
        shells: store.shells,
        story: store.story,
        logs: store.logs,
        turns: Object.fromEntries(turns),
        statusVersion: store.statusVersion,
    };
}

function apply(store: DemoStore, state: State): void {
    for (const obj of state.objects) store.put(obj);
    Object.assign(store.made, state.made);
    Object.assign(store.settings, state.settings);
    Object.assign(store.saved, state.saved);
    Object.assign(store.shells, state.shells);
    Object.assign(store.story, state.story);
    Object.assign(store.logs, state.logs);
    for (const [slug, turn] of Object.entries(state.turns)) store.turns[slug] = { ...turn, seen: new Set(turn.seen) };
    store.statusVersion = state.statusVersion;
}

export type DemoMemory = ReturnType<typeof createMemory>;

export function createMemory(storage: Storage, version = demoVersion()) {
    const me = Math.random().toString(36).slice(2);
    let touched = 0;
    let written = "";
    let timer: ReturnType<typeof setTimeout> | undefined;
    let pending: DemoStore | null = null;
    let kept = false;
    let off = false;
    let tell = () => {};

    const read = (): Save | null => {
        try {
            const save = JSON.parse(storage.getItem(SAVE_KEY) ?? "null") as Save | null;
            return save?.version === version ? save : null;
        } catch {
            return null;
        }
    };
    const put = (state: State | null, at: number): boolean => {
        try {
            storage.setItem(SAVE_KEY, JSON.stringify({ version, by: me, at, state } satisfies Save));
            return true;
        } catch {
            // Storage is full or blocked: the demo carries on without remembering.
            return false;
        }
    };

    function flush(): void {
        clearTimeout(timer);
        timer = undefined;
        const store = pending;
        pending = null;
        if (off || !store) return;
        const held = read();
        // Another page saved after the visitor last did anything here: theirs is newer than what this page holds.
        if (held && held.by !== me && held.at > touched) return;
        const state = snapshot(store);
        const body = JSON.stringify(state);
        if (body === written || !put(state, touched)) return;
        written = body;
        kept = true;
        tell();
    }

    return {
        /** Puts the visitor's save into a fresh store. False when there is none that fits; throws on a broken one. */
        load(store: DemoStore): boolean {
            const save = read();
            if (!save?.state) return false;
            apply(store, save.state);
            // The page's timers did not survive: what was still playing is written out now.
            finishStory(store);
            settle(store);
            written = JSON.stringify(snapshot(store));
            // Keep what was just written, or the next load would write it differently. The same `at`: the visitor did nothing.
            if (written !== JSON.stringify(save.state)) put(snapshot(store), save.at);
            kept = true;
            return true;
        },
        /** The visitor pressed or clicked something. Until they have, this page saves nothing. */
        touch(): void {
            touched = Date.now();
        },
        /** Something in the store may have changed. */
        changed(store: DemoStore): void {
            if (off || !touched) return;
            pending = store;
            timer ??= setTimeout(flush, SAVE_DELAY_MS);
        },
        flush,
        /** Calls back now if something is kept, and again whenever more is. */
        onKept(listener: () => void): void {
            tell = listener;
            if (kept) tell();
        },
        /** Drops what is kept: the next load is the demo as it ships. */
        forget(): void {
            off = true;
            clearTimeout(timer);
            // A reset is the newest thing the visitor did, wherever else the demo is open.
            put(null, Date.now());
        },
    };
}

/** The visitor's memory for this page, or null where there should be none: an automated run, or no storage. */
export function openMemory(win: Window = window): DemoMemory | null {
    const query = new URLSearchParams(win.location.search);
    if (query.get("mode") === "empty" || query.has("tour") || query.has("report")) return null;
    let storage: Storage;
    try {
        storage = win.localStorage;
    } catch {
        return null;
    }
    const memory = createMemory(storage);
    for (const gesture of ["pointerdown", "keydown", "drop"]) win.addEventListener(gesture, () => memory.touch(), true);
    // Leaving for the full-screen tab, or closing: whatever waits is written first.
    win.addEventListener("pagehide", () => memory.flush());
    win.document.addEventListener("visibilitychange", () => memory.flush());
    return memory;
}
