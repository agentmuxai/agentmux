// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Which gestures are in progress in this window: the one place to ask.
 *
 * Nothing is kept here. Each gesture has its own state already (the drag session, a layout's pane drag and its
 * staged resize, the window's resize burst) and names it as a source; this reads them. So a gesture cannot be
 * on here and over there, and what waits for "no gesture" asks one question whatever the gesture is.
 */

import { createEffect, createMemo, createRoot, createSignal, on, type Accessor } from "solid-js";
import { session } from "./drag-session";

/**
 * - `drag`: an in-app drag, from its start to the end of its session (drag-session.ts): a pane, a tab of any
 *   kind, a list entry. A drag of files from outside the app is not one: it is the file-drop controller's.
 * - `pane-drag`: a layout shows a pane dragged over it (`LayoutModel.activeDrag`). It ends with the source's
 *   release, before the session does.
 * - `splitter`: a layout has pane sizes staged (`LayoutModel.isSplitterDragging`): a border is dragged, or a
 *   window edge is with Shift held.
 * - `window-resize`: the window is being resized, until it settles (window-resize.ts).
 */
export type GestureKind = "drag" | "pane-drag" | "splitter" | "window-resize";
export const GESTURE_KINDS: readonly GestureKind[] = ["drag", "pane-drag", "splitter", "window-resize"];

/** The kinds whose state is named with `gestureSource`; `drag` is read from the session. */
export type SourcedGestureKind = Exclude<GestureKind, "drag">;

interface Source {
    kind: SourcedGestureKind;
    on: Accessor<boolean>;
}

const [sources, setSources] = createSignal<readonly Source[]>([]);

/**
 * Name the state of a `kind` gesture: `on` is true while one is in progress. Several may be named for a kind
 * (one per layout); the kind is on while any is. Returns what takes it away again.
 */
export function gestureSource(kind: SourcedGestureKind, on: Accessor<boolean>): () => void {
    const source: Source = { kind, on };
    setSources((all) => [...all, source]);
    return () => setSources((all) => all.filter((s) => s !== source));
}

function dragOn(): boolean {
    const s = session();
    return s != null && s.kind !== "files";
}

/** Whether a `kind` gesture is in progress; with no kind, whether any gesture is. Reactive. */
export function gestureOn(kind?: GestureKind): boolean {
    if (kind === "drag") return dragOn();
    if (kind === undefined && dragOn()) return true;
    return sources().some((s) => (kind === undefined || s.kind === kind) && s.on());
}

/** The kinds in progress now. Reactive. */
export function gesturesOn(): GestureKind[] {
    return GESTURE_KINDS.filter((kind) => gestureOn(kind));
}

/**
 * Calls `listener` when a `kind` gesture begins (true) and when the last one in progress ends (false); with no
 * kind, for any gesture. For what is not reactive. Returns what stops it.
 */
export function onGesture(kind: GestureKind | undefined, listener: (on: boolean) => void): () => void {
    return createRoot((dispose) => {
        const now = createMemo(() => gestureOn(kind));
        createEffect(on(now, (value) => listener(value), { defer: true }));
        return dispose;
    });
}
