// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Asks the status bar's Instance panel to show a workspace question: Rename workspace… and Delete workspace… (the
 * logo menu's and the palette's items) are answered in that panel, next to the workspace's name, not in a modal over
 * the window. The request opens the panel if it is closed (the version chip listens) and the panel takes it up.
 */

import { createEffect, createSignal, untrack } from "solid-js";

export type WorkspacePanelRequest = "rename" | "delete";

const [request, setRequest] = createSignal<WorkspacePanelRequest | null>(null);

/** Ask the Instance panel to show `kind`; it opens if it is not open. */
export function requestWorkspacePanel(kind: WorkspacePanelRequest): void {
    setRequest(kind);
    window.dispatchEvent(new Event("agentmux:open-version-panel"));
}

/** In the panel: take up the pending request, and each one that comes while it is open. */
export function useWorkspacePanelRequest(handlers: Record<WorkspacePanelRequest, () => void>): void {
    createEffect(() => {
        const kind = request();
        if (!kind) return;
        setRequest(null);
        untrack(handlers[kind]);
    });
}
