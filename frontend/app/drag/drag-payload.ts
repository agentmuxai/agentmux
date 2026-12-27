// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * What the drag in progress carries to the cross-window monitor: set by the drag's start (a pane, a window tab,
 * a pane's tab), read and cleared by whoever handles its end. One holder for every platform's monitor
 * (CrossWindowDragMonitor.{win32,darwin,linux}.tsx), which re-export the two functions below.
 */

import type { LayoutNode } from "@/layout/lib/types";
import type { PaneTabDragPayload } from "./pane-tab-tearoff";

export type DragItemPayload =
    // sourceTabId: the tab the tile drag originated in — consumed by the
    // in-window pane->tab drop path (droppable-tab.tsx) to build the
    // cross-tab redock call. Optional: cross-window consumers don't use it.
    // selfRelease: released over its own pane, so it tears off wherever the pointer is (pane-self-release.ts).
    | { kind: "tile"; node: LayoutNode; sourceTabId?: string; selfRelease?: boolean }
    | { kind: "tab"; tabId: string; workspaceId: string }
    // One Pane Tab pill (PaneTabStrip) — torn off on its own, never via
    // the "tab" (whole window tab) path. pane-tab-tearoff.ts.
    | PaneTabDragPayload;

// Module-level, so a drag's start can set it before `dragend` fires.
let currentDragPayload: DragItemPayload | null = null;

export function setCurrentDragPayload(payload: DragItemPayload | null): void {
    currentDragPayload = payload;
}

export function getCurrentDragPayload(): DragItemPayload | null {
    return currentDragPayload;
}

/** Stub. */
export function holdTabInWindow(): void {}
