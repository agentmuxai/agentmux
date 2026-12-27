// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// Tear-off Phase 6 — frontend pool-mode helpers.
//
// A "pool window" is a hidden, fully-painted CEF window that the
// host pre-spawns (see crates/cef/src/commands/window_pool.rs) so
// tear-off can promote it instantly with no first-paint flash. The
// pool window's URL carries `?pool=1`; the frontend detects this
// flag and skips the standard initHostNewWindow flow at startup.
// Instead it renders an empty body and waits for the host to emit
// `pool:promote` with a workspace ID — at which point the renderer
// re-runs initHostNewWindow against that workspace.
//
// Spec: docs/specs/SPEC_TAB_TEAR_OFF_SIZE_PRESERVATION_2026_04_26 §4.5

import { markPoolPromoted, showTearOffSnapshot } from "./startup-splash";

/** True when the current renderer was spawned as a tab/new-window pool window. */
export function isPoolMode(): boolean {
    if (typeof window === "undefined") return false;
    return new URLSearchParams(window.location.search).get("pool") === "1";
}

/**
 * Marks a pre-warmed window while it waits to be claimed, so DevTools clients
 * (scripts/verify-shortcuts.mjs, the agent-open benchmark) can tell it from a
 * real window: its title, which the DevTools target list shows, and a
 * `data-pool-window` attribute. Promotion clears both; the window's own title
 * effect sets the real title once it initialises.
 */
export function markPoolWaiting(kind: "window" | "pane"): void {
    document.title = kind === "window" ? "AgentMux (pre-warmed window)" : "AgentMux (pre-warmed pane window)";
    document.documentElement.dataset.poolWindow = kind;
}

function clearPoolWaiting(): void {
    delete document.documentElement.dataset.poolWindow;
    if (document.title.startsWith("AgentMux (pre-warmed")) document.title = "AgentMux";
}

/** True when the current renderer was spawned as a pane pool window. */
export function isPanePoolMode(): boolean {
    if (typeof window === "undefined") return false;
    return new URLSearchParams(window.location.search).get("pane-pool") === "1";
}

/**
 * Wait for the host to assign this pool window — either:
 *   - `pool:promote`  (tab tear-off): injects workspaceId into URL so
 *     initHostNewWindow reattaches an existing workspace.
 *   - `pool:new-window` (Cmd+N / File → New Window): removes pool=1 but
 *     leaves workspaceId absent so initHostNewWindow creates a fresh workspace.
 *
 * Critical: install both listeners BEFORE signalling `pool_window_ready`.
 * The host only enqueues this label after the signal, so by construction no
 * event can fire before both listeners are live — the race window is closed.
 *
 * No client-side timeout: pool windows can sit idle for hours between
 * app start and the user's first action. A timeout would block later promotes
 * from ever bootstrapping. Lifetime is governed host-side.
 */
export async function awaitPoolPromote(): Promise<{ initialView: string | null; initialMeta: Record<string, unknown> | null }> {
    const { getApi } = await import("@/store/global");
    const listenEvent: AppApi["listen"] = (event, callback) => getApi().listen(event, callback);

    return new Promise<{ initialView: string | null; initialMeta: Record<string, unknown> | null }>(async (resolve, reject) => {
        let unsub1: (() => void) | undefined;
        let unsub2: (() => void) | undefined;
        const cleanup = () => { unsub1?.(); unsub2?.(); };

        const parseMeta = (raw: string | null | undefined): Record<string, unknown> | null => {
            if (!raw) return null;
            try { return JSON.parse(raw) as Record<string, unknown>; } catch { return null; }
        };

        // tear-off promote: push workspaceId so initHostNewWindow reattaches.
        unsub1 = await listenEvent<{
            workspaceId: string;
            initialView?: string | null;
            initialMeta?: string | null;
            snapshot?: string | null;
        }>(
            "pool:promote",
            (payload) => {
                cleanup();
                clearPoolWaiting();
                markPoolPromoted();
                // The torn-off tab's picture, until its content reveals.
                if (payload.snapshot) {
                    showTearOffSnapshot(payload.snapshot, () => getApi().setWindowInitStatus("snapshot-shown"), moveThisWindow);
                }
                const url = new URL(window.location.href);
                url.searchParams.set("workspaceId", payload.workspaceId);
                url.searchParams.delete("pool");
                window.history.replaceState({}, "", url.toString());
                resolve({ initialView: payload.initialView ?? null, initialMeta: parseMeta(payload.initialMeta) });
            },
        );

        // new-window promote: no workspaceId → initHostNewWindow creates fresh workspace.
        unsub2 = await listenEvent<{ initialView?: string | null; initialMeta?: string | null }>(
            "pool:new-window",
            (payload) => {
                cleanup();
                clearPoolWaiting();
                markPoolPromoted();
                const url = new URL(window.location.href);
                url.searchParams.delete("pool");
                window.history.replaceState({}, "", url.toString());
                resolve({ initialView: payload.initialView ?? null, initialMeta: parseMeta(payload.initialMeta) });
            },
        );

        // Both listeners installed — safe to signal the host.
        try {
            const label = await getApi().getWindowLabel();
            await getApi().windows.poolWindowReady(label);
        } catch (e) {
            cleanup();
            reject(new Error(`pool_window_ready signal failed: ${e}`));
        }
    });
}

/** Move this window with the held button (the host's move loop, which goes on as the content arrives). Its label is
 *  read at the press: a promoted pane window is renamed. */
function moveThisWindow(): void {
    void import("@/store/global")
        .then(async ({ getApi }) => getApi().windows.startDrag(await getApi().getWindowLabel()))
        .catch((e) => console.warn("[tearoff] the new window could not be moved", e));
}

/**
 * Wait for the host's `pool:pane-promote` event.
 *
 * Injects `floatingPaneId` and `workspaceId` into the URL and removes
 * `pane-pool=1`, then resolves. `initHostNewWindow` reattaches the workspace
 * (workspaceId present) and the wave renderer mounts `FloatingPaneWorkspace`
 * because `floatingPaneId` is in the URL — same code path as the cold-start
 * floating pane URL `?floatingPaneId=X&workspaceId=Y`.
 *
 * Race contract: both listeners are installed before `pane_pool_window_ready`
 * signals the host, so the promote event cannot arrive before we are ready.
 */
export async function awaitPanePoolPromote(): Promise<void> {
    const { getApi } = await import("@/store/global");
    const listenEvent: AppApi["listen"] = (event, callback) => getApi().listen(event, callback);

    return new Promise<void>(async (resolve, reject) => {
        let unsub: (() => void) | undefined;
        const cleanup = () => { unsub?.(); };

        unsub = await listenEvent<{ paneId: string; workspaceId: string; windowLabel?: string; snapshot?: string | null }>(
            "pool:pane-promote",
            (payload) => {
                cleanup();
                clearPoolWaiting();
                markPoolPromoted(() => getApi().setWindowInitStatus("revealed"));
                // The source's picture of the pane, until its content reveals.
                if (payload.snapshot) {
                    showTearOffSnapshot(payload.snapshot, () => getApi().setWindowInitStatus("snapshot-shown"), moveThisWindow);
                }
                const url = new URL(window.location.href);
                url.searchParams.set("floatingPaneId", payload.paneId);
                // Match cold-path contract: omit workspaceId when empty so
                // initHostNewWindow's `if (tearOffWsId)` guard is not triggered
                // with a blank value. In practice workspaceId is always present
                // for a pane tear-off, but guard defensively.
                if (payload.workspaceId) {
                    url.searchParams.set("workspaceId", payload.workspaceId);
                }
                // The host renames floating-pool-<uuid> → floating-<uuid> on
                // promotion (SPEC_FLOATING_PANE_POOL_RELABEL_2026_06_30). Adopt
                // the new label so every ?windowLabel=-derived reader and
                // label-addressed IPC from this renderer targets the host's
                // current browser key — otherwise the renderer keeps addressing
                // the dead pool label. Guarded: only the Windows promote path
                // carries `windowLabel` today.
                if (payload.windowLabel) {
                    url.searchParams.set("windowLabel", payload.windowLabel);
                    // If the socket is already open, tell it the new label (reconnect before srv reports this window).
                    window.globalWS?.updateWindowLabel?.(payload.windowLabel);
                }
                url.searchParams.delete("pane-pool");
                window.history.replaceState({}, "", url.toString());
                resolve();
            },
        );

        try {
            const label = await getApi().getWindowLabel();
            await getApi().windows.panePoolWindowReady(label);
        } catch (e) {
            cleanup();
            reject(new Error(`pane_pool_window_ready signal failed: ${e}`));
        }
    });
}
