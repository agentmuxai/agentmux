// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Whether a window that isn't the main one should bring back the last window
 * closed (SPEC_WORKSPACES_2026_10_23.md §2) instead of opening the default
 * panes.
 *
 * With "Keep running in the tray" (`app:runinbackground`) on, closing the
 * last window doesn't quit: srv keeps running with no window, and that
 * window stays open in the workspace, its contents kept. The window the tray
 * (or a second launch, or the macOS dock) opens next is a new window, not
 * "main", so without this it got the default panes, and the next save
 * replaced the workspace's window with them. It asks srv to restore the
 * workspace instead, as the main window does at a launch; srv checks again
 * that no window is open, and waits briefly for a close still on its way.
 *
 * "No window open" is the host's answer when it has one: right after the
 * last window closes, srv can still list it (the host sends that close on
 * its own thread), and judging by srv's list alone would open the default
 * panes (#5363).
 *
 * Only a plain new window: one opened onto given contents (a tear-off, a
 * closed window reopening, a toast's pane), or with a pane of its own (a
 * widget's "Open in New Window", an approval page), opens what it was asked
 * for; and a reload keeps its own window.
 */
export function restoresLastWindow(opts: {
    /** `Client.windowids` as this window found it. */
    windowIds: string[] | null | undefined;
    /** How many other windows the host has open; `null` when it couldn't say. */
    otherLiveWindows?: number | null;
    /** The contents it was opened onto (`workspaceId` in its URL), if any. */
    workspaceId: string;
    /** The pane it was opened with, from the pool's promote or its URL. */
    view: string | null | undefined;
    /** A reload found its own window again. */
    reattached: boolean;
    /** This page is reloading, even when its old row is already gone. */
    reloading?: boolean;
}): boolean {
    const open = opts.otherLiveWindows ?? opts.windowIds?.length ?? 0;
    return (
        !opts.reattached &&
        !opts.reloading &&
        !opts.workspaceId &&
        !opts.view &&
        open === 0
    );
}

/** The host's open windows that count as one beside `own`: not a floating pane, which stays open after the
 *  window it was torn from has closed. */
export function otherMainWindows<T extends { label: string }>(windows: T[], own: string): T[] {
    return windows.filter((w) => w.label !== own && !w.label.startsWith("floating-"));
}
