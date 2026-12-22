// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * CrossWindowDragMonitor — macOS
 *
 * On macOS, WebKit reliably delivers `dragend` to the source element even when
 * the drop occurs over a native app. No OLE fallback needed.
 */

import { CrossWindowDragMonitor as CrossWindowDragMonitorCore, type CrossWindowDragPlatform } from "./CrossWindowDragMonitor.core";
import { openTearOffWindow } from "./tear-off-pool-helper";
import type { JSX } from "solid-js";
import { getCurrentDragPayload, setCurrentDragPayload, type DragItemPayload } from "./drag-payload";

// The payload of the drag in progress has one holder for every platform (drag-payload.ts).
export { getCurrentDragPayload, setCurrentDragPayload };
export type { DragItemPayload };

const darwinPlatform: CrossWindowDragPlatform = {
    label: "darwin",
    maybeElsewhere: () => false,
    tabsClearHitWindow: true,
    retryWhenMaybeElsewhere: false,
    tearOffPaneOptions: () => ({}),
    openTabTearOffWindow: (api, newWsId, screenX, screenY) => openTearOffWindow(api, newWsId, screenX, screenY),
};

function CrossWindowDragMonitor(): JSX.Element {
    return <CrossWindowDragMonitorCore platform={darwinPlatform} />;
}

export { CrossWindowDragMonitor };
