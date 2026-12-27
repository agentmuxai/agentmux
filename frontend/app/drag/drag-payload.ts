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
    // noTearOff: released off the tab strip but not out of the window (`holdTabInWindow`).
    | { kind: "tab"; tabId: string; workspaceId: string; noTearOff?: boolean }
    // One Pane Tab pill (PaneTabStrip) — torn off on its own, never via
    // the "tab" (whole window tab) path. pane-tab-tearoff.ts.
    | PaneTabDragPayload;

// Module-level, so a drag's start can set it before `dragend` fires.
let currentDragPayload: DragItemPayload | null = null;
let tabBarTearsOff = false;

export function setCurrentDragPayload(payload: DragItemPayload | null): void {
    if (payload) tabBarTearsOff = false;
    currentDragPayload = payload;
}

export function getCurrentDragPayload(): DragItemPayload | null {
    return currentDragPayload;
}

/**
 * The window tab was released off its strip but not out of its window: the window's drag monitor still gets the drag
 * (it may join a window lying under the pointer, and it releases the mouse), and tears nothing off.
 */
export function holdTabInWindow(): void {
    if (currentDragPayload?.kind === "tab") currentDragPayload = { ...currentDragPayload, noTearOff: true };
}

export function isTabHeldInWindow(payload: DragItemPayload): boolean {
    return payload.kind === "tab" && !!payload.noTearOff;
}

// A release the window's tab bar took to tear a tab off. The drag monitor hears the drag's dragend next, with
// nothing left to drag, and must leave the picture up: it says where the new window opens.
export function tearOffFromTabBar(): void {
    tabBarTearsOff = true;
}

/** Whether the tab bar took the release that just ended; asked once. */
export function takeTabBarTearOff(): boolean {
    const taken = tabBarTearsOff;
    tabBarTearsOff = false;
    return taken;
}
