// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * CrossWindowDragMonitor — Linux
 *
 * On Linux, WebKitGTK reliably delivers `dragend` to the source element even when
 * the drop occurs over a native app. No OLE fallback needed.
 */

import { CrossWindowDragMonitor as CrossWindowDragMonitorCore, type CrossWindowDragPlatform } from "./CrossWindowDragMonitor.core";
import { openTearOffWindow } from "./tear-off-pool-helper";
import { maybeDroppedInAnotherWindow } from "./foreign-drop";
import { getTabGrabOffset } from "@/app/tab/tab-grab-offset";
import type { JSX } from "solid-js";
import { getCurrentDragPayload, setCurrentDragPayload, type DragItemPayload } from "./drag-payload";

// The payload of the drag in progress has one holder for every platform (drag-payload.ts).
export { getCurrentDragPayload, setCurrentDragPayload };
export type { DragItemPayload };

const linuxPlatform: CrossWindowDragPlatform = {
    label: "linux",
    maybeElsewhere: maybeDroppedInAnotherWindow,
    tabsClearHitWindow: false,
    retryWhenMaybeElsewhere: true,
    tearOffPaneOptions: (sourceWindowLabel) => ({ sourceWindowLabel }),
    openTabTearOffWindow: async (api, newWsId, screenX, screenY) => {
        // Tab anchor in DIP — screenX/Y are DOM `e.screenX/Y` (CSS px =
        // DIP), and `getTabGrabOffset()` is also DOM client-space (DIP).
        // Linux CEF Views positions in DIP, so no DPR scale (the win32
        // sibling needs `* dpr` because `get_cursor_point` there returns
        // physical px from `GetCursorPos`).
        const grabOffset = getTabGrabOffset();
        const tabAnchorX = grabOffset ? screenX - grabOffset.x : undefined;
        const tabAnchorY = grabOffset ? screenY - grabOffset.y : undefined;
        await openTearOffWindow(
            api,
            newWsId,
            screenX,
            screenY,
            window.outerWidth,
            window.outerHeight,
            tabAnchorX,
            tabAnchorY,
        );
    },
};

function CrossWindowDragMonitor(): JSX.Element {
    return <CrossWindowDragMonitorCore platform={linuxPlatform} />;
}

export { CrossWindowDragMonitor };
