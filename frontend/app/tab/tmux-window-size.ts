// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The size of a mirrored tmux window, as the tab gives it. tmux owns the grid of the panes, so what a terminal fits
 * to its own box is not passed on; instead the tab's area, in cells, goes to tmux (`tmux.window` resize), and tmux
 * lays the panes out in it. The area is what the tab's terminals cover, divided by the size of a character cell.
 * It is sent 150 ms after the area stops changing, as a terminal's size is, and only when it differs from the last
 * one a mirror took. When the link to tmux comes back the mirror is a new tmux client with no size of ours, so the
 * size is sent again.
 */

import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";
import { fireAndForget } from "@/util/util";
import { createEffect, onCleanup } from "solid-js";
import { cellSizeOf, type CellSize } from "../view/term/term-cell-size";
import { tmuxWindowOf } from "./tmux-close-panel";

const DEBOUNCE_MS = 150;
/** A terminal that has not been measured yet is asked again, for a while. */
const RETRY_MS = 300;
const MAX_RETRIES = 20;

/** Whole cells in an area; null when there is no area or no cell to count in. */
export function windowCells(area: { width: number; height: number }, cell: CellSize): { cols: number; rows: number } | null {
    if (!(area.width > 0) || !(area.height > 0) || !(cell.width > 0) || !(cell.height > 0)) return null;
    const cols = Math.floor(area.width / cell.width);
    const rows = Math.floor(area.height / cell.height);
    return cols >= 1 && rows >= 1 ? { cols: Math.min(cols, 1000), rows: Math.min(rows, 1000) } : null;
}

/** The box the tab's terminals cover, in the pixels a terminal measures its cell in (the chrome zoom taken out). */
export function terminalArea(root: HTMLElement): { width: number; height: number } | null {
    const elems = [...root.querySelectorAll<HTMLElement>(".term-connectelem")];
    let left = Infinity;
    let top = Infinity;
    let right = -Infinity;
    let bottom = -Infinity;
    let zoom = 0;
    for (const el of elems) {
        const rect = el.getBoundingClientRect(); // perf:allow-layout-read — the tab was resized, not a keystroke
        if (rect.width <= 0 || rect.height <= 0) continue;
        if (zoom === 0 && el.clientWidth > 0) zoom = rect.width / el.clientWidth;
        left = Math.min(left, rect.left);
        top = Math.min(top, rect.top);
        right = Math.max(right, rect.right);
        bottom = Math.max(bottom, rect.bottom);
    }
    if (!(zoom > 0) || right <= left || bottom <= top) return null;
    return { width: (right - left) / zoom, height: (bottom - top) / zoom };
}

/**
 * Keeps a mirrored tab's window the size of the tab: call it once for a tab, with the element its panes are in.
 * `link` is the tab's `tmux:link`: a change of it starts the sizing over, as does a change of the tab's panes.
 */
export function useTmuxWindowSize(
    tabId: () => string,
    root: () => HTMLElement | undefined,
    blockIds: () => readonly string[],
    link: () => unknown
): void {
    createEffect(() => {
        const el = root();
        const id = tabId();
        const ids = blockIds();
        link();
        const target = tmuxWindowOf(id);
        if (!el || !target) return;
        // What a mirror last took, kept here so it goes with the tab and a new link starts without it.
        let taken = "";
        let timer: ReturnType<typeof setTimeout> | undefined;
        let retries = 0;
        const again = () => {
            if (retries++ < MAX_RETRIES) timer = setTimeout(measure, RETRY_MS);
        };
        const measure = () => {
            const cell = cellSizeOf(ids);
            const area = terminalArea(el);
            const cells = cell && area ? windowCells(area, cell) : null;
            if (!cells) return again();
            const key = `${cells.cols}x${cells.rows}`;
            if (taken === key) return;
            fireAndForget(async () => {
                const result = await RpcApi.TmuxWindowCommand(TabRpcClient, {
                    connection: target.connection,
                    session: target.session,
                    window: target.window,
                    action: "resize",
                    cols: cells.cols,
                    rows: cells.rows,
                });
                // No mirror held the window (the link is down): ask again, the size is not taken yet.
                if (result.sent) taken = key;
                else again();
            });
        };
        const schedule = () => {
            clearTimeout(timer);
            retries = 0;
            timer = setTimeout(measure, DEBOUNCE_MS);
        };
        const observer = new ResizeObserver(schedule);
        observer.observe(el);
        schedule();
        onCleanup(() => {
            observer.disconnect();
            clearTimeout(timer);
        });
    });
}
