// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * A floating pane's border follows the pointer whatever its body costs. A floater is a window of its own, and its edge
 * resize is driven by its page (floating-pane-workspace.tsx): the page hears each pointer move and asks the host for the
 * window's next rect. Each new window size also lays the page out again, and a heavy body (a long Kanban board, an agent
 * transcript) made that layout late, so the page was late to the next pointer move and the border moved in steps. This is
 * the same cure tiled panes have in pane-body-hold.ts: while an edge is dragged the page keeps the size it had at the
 * press, pinned to the corner or edge that does not move on screen and clipped by the window, so the border follows the
 * pointer and nothing lays out; on release the hold is dropped and the body lays out once at the final size.
 *
 * Not a floater with a browser pane: its page is a native window that follows the pane's rect, which a held page would
 * leave at the old size (it settles as it did, and its border is already free).
 *
 * The drag also logs one `[perf] floater-border-drag` line (frame lags as the pane border does, host calls made, long
 * page tasks), so an installed build says whether a border waited for its page, with or without the hold.
 */

import { createDragLag, MIN_MOVES, PERF_LOG_PREFIX } from "@/app/element/ui/drag-lag";

/** Set on the floater's page root while it is held; floating-pane-workspace.scss pins the page by it. */
export const HOLD_ATTR = "data-floater-hold";
export const HOLD_W_VAR = "--floater-hold-w";
export const HOLD_H_VAR = "--floater-hold-h";
/** Which sides of the window do not move on screen during the drag: the page is pinned to them. */
export const HOLD_X_ATTR = "data-floater-hold-x";
export const HOLD_Y_ATTR = "data-floater-hold-y";

/** Views whose floater is never held: a native window follows the pane's rect. */
const NEVER_HELD_VIEWS: ReadonlySet<string> = new Set(["browser"]);

/** `localStorage["agentmux:floater-edge-hold"] = "off"` turns the hold off, to compare a drag with and without it. */
export const HOLD_OFF_KEY = "agentmux:floater-edge-hold";

function holdTurnedOff(): boolean {
    try {
        return globalThis.localStorage?.getItem(HOLD_OFF_KEY) === "off";
    } catch {
        return false; // No storage: the usual behaviour.
    }
}

/** Whether a floater whose panes show `views` is held during an edge resize. */
export function holdsFloaterDuringResize(views: readonly (string | undefined)[]): boolean {
    return !views.some((v) => v !== undefined && NEVER_HELD_VIEWS.has(v));
}

/**
 * The sides the page is pinned to for edge `dir` (the WMSZ-ordered codes of floating-pane-workspace.tsx: 1 left, 2 right,
 * 3 top, 4 top-left, 5 top-right, 6 bottom, 7 bottom-left, 8 bottom-right). The side being dragged moves, so the page is
 * pinned to the one opposite it, and a page that is held keeps its place on screen.
 */
export function holdAnchors(dir: number): { x: "left" | "right"; y: "top" | "bottom" } {
    const left = dir === 1 || dir === 4 || dir === 7;
    const top = dir === 3 || dir === 4 || dir === 5;
    return { x: left ? "right" : "left", y: top ? "bottom" : "top" };
}

/** Pins the page at `width` x `height` CSS px to the sides `holdAnchors(dir)` names. */
export function applyFloaterHold(root: HTMLElement, dir: number, width: number, height: number): void {
    const { x, y } = holdAnchors(dir);
    const style = root.style;
    style.setProperty(HOLD_W_VAR, `${width}px`);
    style.setProperty(HOLD_H_VAR, `${height}px`);
    root.setAttribute(HOLD_X_ATTR, x);
    root.setAttribute(HOLD_Y_ATTR, y);
    root.setAttribute(HOLD_ATTR, "");
}

/** Lets the page follow the window again: it lays out once at the size the window has now. */
export function releaseFloaterHold(root: HTMLElement): void {
    root.removeAttribute(HOLD_ATTR);
    root.removeAttribute(HOLD_X_ATTR);
    root.removeAttribute(HOLD_Y_ATTR);
    root.style.removeProperty(HOLD_W_VAR);
    root.style.removeProperty(HOLD_H_VAR);
}

/** A page task this long, in ms, is a long task (the platform's own bar). */
const LONG_TASK_MS = 50;

interface FloaterResizeMeter {
    /** One `windows.setRect` call went out. */
    rectSent(): void;
    /** The first pointer move of the drag. Nothing when one is on already. */
    begin(held: boolean): void;
    /** The release: logs the line. */
    end(log?: (line: string) => void): void;
}

/** The numbers of one floater edge resize: frame lags, host calls and the gaps between them, long page tasks. */
function createFloaterResizeMeter(): FloaterResizeMeter {
    const lag = createDragLag("floater-border-drag");
    let on = false;
    let held = false;
    let sentAt: number[] = [];
    let longTasks = 0;
    let longTaskMs = 0;
    let observer: PerformanceObserver | null = null;
    return {
        rectSent() {
            if (on) sentAt.push(performance.now());
        },
        begin(h) {
            if (on) return;
            on = true;
            held = h;
            sentAt = [];
            longTasks = 0;
            longTaskMs = 0;
            lag.begin();
            try {
                observer = new PerformanceObserver((list) => {
                    for (const e of list.getEntries()) {
                        if (e.duration < LONG_TASK_MS) continue;
                        longTasks++;
                        longTaskMs += e.duration;
                    }
                });
                observer.observe({ entryTypes: ["longtask"] });
            } catch {
                observer = null; // No long task entries here: the line says 0.
            }
        },
        end(log = (line) => console.warn(line)) {
            if (!on) return;
            on = false;
            observer?.disconnect();
            observer = null;
            lag.end(log);
            if (sentAt.length < MIN_MOVES) return;
            const gaps = sentAt.slice(1).map((t, i) => t - sentAt[i]).sort((a, b) => a - b);
            const at = (q: number): number => Math.round(gaps[Math.min(gaps.length - 1, Math.floor(gaps.length * q))] ?? 0);
            log(
                `${PERF_LOG_PREFIX} floater-border-drag-host held=${held} set-rect=${sentAt.length} gap p50=${at(0.5)}ms p95=${at(0.95)}ms worst=${at(1)}ms long-tasks(>${LONG_TASK_MS}ms)=${longTasks} long-task-total=${Math.round(longTaskMs)}ms`
            );
        },
    };
}

interface FloaterEdgeHold {
    /** A `windows.setRect` call went out (counted in the drag's line). */
    rectSent(): void;
    /** The first move of an edge drag: holds the page when its panes allow it, and starts the meter. Nothing when on. */
    begin(dir: number): void;
    /** The release: the page lays out once at the window's size, and the drag's line is logged. */
    end(log?: (line: string) => void): void;
}

const ROOT_SELECTOR = ".floating-pane-workspace";

/**
 * The hold and the meter of one floater's edge drags. `views` are the views its panes show now; `ended` hears each drag's
 * end, once the hold is gone.
 */
export function createFloaterEdgeHold(views: () => (string | undefined)[], ended?: () => void): FloaterEdgeHold {
    const meter = createFloaterResizeMeter();
    let on = false;
    let held: HTMLElement | null = null;
    return {
        rectSent: () => meter.rectSent(),
        begin(dir) {
            if (on || typeof document === "undefined") return;
            on = true;
            const root = document.querySelector<HTMLElement>(ROOT_SELECTOR);
            const box = root?.getBoundingClientRect();
            if (root && box && box.width > 0 && box.height > 0 && !holdTurnedOff() && holdsFloaterDuringResize(views())) {
                applyFloaterHold(root, dir, box.width, box.height);
                held = root;
            }
            meter.begin(held !== null);
        },
        end(log) {
            if (!on) return;
            on = false;
            if (held) releaseFloaterHold(held);
            held = null;
            meter.end(log);
            ended?.();
        },
    };
}
