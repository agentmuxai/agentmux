// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Tearing a whole pane out of its window into a floating window: the sequence the three per-platform
 * `CrossWindowDragMonitor`s share. What differs by platform is passed in: whether the host is told the source
 * window, and on Windows the pane's picture and a diagnostic step.
 *
 * `TearOffBlock` moves the pane's blocks into a fresh backend workspace and tab; the floating window attaches to
 * it. The window is opened FIRST and the layout changed only on success: with the layout node gone up front, a
 * refused window (a pane still closing, or any other error) would leave the pane with no node and no window.
 */

import { askBeforeMoving } from "@/app/view/editor/editor-unsaved-reveal";
import { WorkspaceService } from "@/app/store/services";
import { getLayoutModelForStaticTab } from "@/layout/lib/layoutModelHooks";
import { paneLeft } from "@/app/util/pane-gone-delay";
import { Logger } from "@/util/logger";
import { openFloatingPaneWindow } from "./floating-pane-open";
import { removeTornOffPane, rollBackPaneTearOff, type PaneTearOff } from "./pane-tearoff";
import { measureSourcePaneSize } from "./tear-off-pool-helper";

export interface PaneTearOffRequest {
    pane: PaneTearOff;
    sourceTabId: string;
    sourceWsId: string;
    /** Where the floating window opens, in screen coordinates. */
    screenX: number;
    screenY: number;
    /** The window the pane leaves, for the host. Left out where the host takes none (macOS). */
    sourceWindowLabel?: string | null;
    /** The pane's picture for the floating window (Windows). Started before the move, so any wait for it overlaps the move. */
    takeSnapshot?: () => Promise<unknown>;
    /** Runs between the move and the window's opening (Windows logs the host's pane state there). */
    beforeOpen?: () => Promise<void>;
}

/** `rolled-back`: the window did not open and the pane is back in its tab. `failed`: nothing moved, or the pane could not be put back. */
type PaneTearOffResult = "torn-off" | "rolled-back" | "failed";

export async function tearOffPane(req: PaneTearOffRequest): Promise<PaneTearOffResult> {
    const { pane, sourceTabId, sourceWsId } = req;
    if (!(await askBeforeMoving(pane.members))) return "failed"; // nothing moved
    // Measured BEFORE TearOffBlock: that move takes the pane's element out of the page.
    const { width, height } = measureSourcePaneSize(pane.blockId);
    const snapshotTaken = req.takeSnapshot?.();
    const newWsId = await WorkspaceService.TearOffBlock(pane.blockId, sourceTabId, sourceWsId, true, pane.members);
    if (!newWsId) {
        Logger.error("dnd:cross", "TearOffBlock returned no workspace id", { blockId: pane.blockId });
        return "failed";
    }
    const snapshot = await snapshotTaken;
    await req.beforeOpen?.();

    const opened = await openFloatingPaneWindow({
        pane_id: pane.blockId,
        workspace_id: newWsId,
        x: req.screenX,
        y: req.screenY,
        width,
        height,
        ...(req.sourceWindowLabel !== undefined ? { source_window_label: req.sourceWindowLabel } : {}),
        ...(req.takeSnapshot ? { snapshot } : {}),
    });
    if (!opened) {
        return (await rollBackPaneTearOff(pane, newWsId, sourceTabId, sourceWsId)) ? "rolled-back" : "failed";
    }
    Logger.info("dnd:cross", "floating pane spawned", {
        blockId: pane.blockId,
        newWsId,
        screenX: req.screenX,
        screenY: req.screenY,
        width,
        height,
    });
    // The window shows the pane now: drop it from the source layout, so it is not drawn twice. Every tab of the
    // pane left with it, so each goes (stack-safe, the pane with the last).
    const layoutModel = getLayoutModelForStaticTab();
    if (layoutModel) removeTornOffPane(layoutModel, pane.members);
    paneLeft(pane.members);
    return "torn-off";
}
