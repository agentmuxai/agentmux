// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The host's process-message lane for the commands the page sends from a gesture.
 *
 * Host commands go over HTTP (`ipc.ts`). The browser panes' rect batch (`browser_panes_set_rects`) goes out once
 * per window per frame while a pane border or the window is dragged, and HTTP cost it 7 to 9 ms and one of the
 * page's six connections every time, so a pane's body trailed the chrome around it. The overlay clip
 * (`browser_panes_set_overlay_clip` — every menu over a pane, and the window-tab switch cover) took the same
 * round trip and the host's own post to its UI thread, which is why a tab switch that left a native page could
 * show that page over the cover for a frame or two (task #49761). The host's renderer puts
 * `window.agentmuxQuery` on an app window's main frame (crates/cef/src/ipc_query.rs): a call is one process
 * message to the host and one back, and the host runs both commands on the UI thread it receives the message on.
 *
 * `invokeFastCommand` uses the lane when the window has it, and HTTP when it doesn't or when the host refuses the
 * command (an older host with no handler for it, a token the host didn't accept): the command still runs, as
 * before, only slower. A command the host has no handler for is remembered by itself, so the lane keeps serving
 * the others.
 */

import { recordIpcRoundtrip } from "@/perf";
import { invokeCommand } from "./ipc";

/** The router's own failure code: no handler took the query. */
const NO_HANDLER = -1;

class QueryFailure extends Error {
    constructor(
        readonly code: number,
        message: string
    ) {
        super(message);
    }
}

/** Commands the host's lane refused with no handler. Each falls back to HTTP from then on, on its own: an older
 *  host may know one of the lane's commands and not the other. */
const noHandler = new Set<string>();

/** The lane, when this window has it. */
function lane(): NonNullable<typeof window.agentmuxQuery> | null {
    const fn = window.agentmuxQuery;
    return typeof fn === "function" ? fn : null;
}

/** Forget that the host refused the lane (tests). */
export function resetQueryLane(): void {
    noHandler.clear();
}

/** Whether the next command would go over the lane. */
export function queryLaneAvailable(): boolean {
    return lane() !== null && !!window.__AGENTMUX_IPC_TOKEN__;
}

/**
 * A command the host answers on the lane only, never over HTTP (the window credential). Null when this window has no lane,
 * or the host refuses the query or has nothing to answer with.
 */
export async function invokeLaneOnly<T = unknown>(cmd: string, args: Record<string, unknown> = {}): Promise<T | null> {
    const query = lane();
    const token = window.__AGENTMUX_IPC_TOKEN__;
    if (!query || !token) return null;
    try {
        const response = await new Promise<string>((resolve, reject) => {
            query({
                request: JSON.stringify({ cmd, token, args }),
                persistent: false,
                onSuccess: resolve,
                onFailure: (code, message) => reject(new QueryFailure(code, message)),
            });
        });
        return JSON.parse(response) as T;
    } catch {
        return null;
    }
}

/**
 * Run a host command over the lane when this window has one, else over HTTP
 * like `invokeCommand`. The host checks the IPC token on both.
 */
export async function invokeFastCommand<T = unknown>(cmd: string, args: Record<string, unknown>): Promise<T> {
    const query = lane();
    const token = window.__AGENTMUX_IPC_TOKEN__;
    if (!query || !token || noHandler.has(cmd)) return invokeCommand<T>(cmd, args);
    const t0 = performance.now();
    try {
        const response = await new Promise<string>((resolve, reject) => {
            query({
                request: JSON.stringify({ cmd, token, args }),
                persistent: false,
                onSuccess: resolve,
                onFailure: (code, message) => reject(new QueryFailure(code, message)),
            });
        });
        recordIpcRoundtrip(cmd, performance.now() - t0);
        return JSON.parse(response) as T;
    } catch (e) {
        if (e instanceof QueryFailure && e.code === NO_HANDLER) noHandler.add(cmd);
        return invokeCommand<T>(cmd, args);
    }
}
