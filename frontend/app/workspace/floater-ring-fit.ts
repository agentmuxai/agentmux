// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * On Windows a floating pane's ring was missing on its right and bottom sides. Chromium lays a page out in whole DIPs,
 * so the page can be a device pixel larger than its window, and Windows 11 draws its own border over the window's
 * outermost pixels. So the page is fitted to what the window shows: the window's size in device pixels less that border
 * on each side, and the ring is a whole number of device pixels wide, so every side of it paints the same.
 */

import { HOLD_ATTR } from "./floater-edge-hold";

/** Set on the floater's page root while it is fitted; floating-pane-workspace.scss sizes it by the variables. */
export const FIT_ATTR = "data-floater-fit";
export const FIT_EDGE_VAR = "--floater-fit-edge";
export const FIT_W_VAR = "--floater-fit-w";
export const FIT_H_VAR = "--floater-fit-h";
export const FIT_RING_VAR = "--floater-fit-ring";

/** The pane ring's width in CSS px at 100% (PaneChrome.scss `--pane-ring-width`). */
const RING_CSS_PX = 2;

const ROOT_SELECTOR = ".floating-pane-workspace";

/**
 * A window event that asks for the fit again. A window a device pixel wider or narrower can keep the page's CSS size,
 * which fires no `resize`, so an edge drag asks when it has ended.
 */
export const REFIT_REQUEST = "agentmux-floater-refit";

export function refitFloater(): void {
    window.dispatchEvent(new Event(REFIT_REQUEST));
}

/** A window as the host measures it, in device pixels. `border` is what Windows draws over each of its edges. */
export interface FloaterWindowSize {
    width: number;
    height: number;
    border?: number;
}

/** Sizes `root` to what a window of `size` shows at `dpr`; a size that says nothing leaves the page as it was. */
export function fitFloaterRoot(root: HTMLElement, size: FloaterWindowSize, dpr: number): void {
    const edge = size.border ?? 0;
    const width = size.width - 2 * edge;
    const height = size.height - 2 * edge;
    if (!(width > 0 && height > 0 && dpr > 0)) return;
    const css = (devicePx: number): string => `${devicePx / dpr}px`;
    root.style.setProperty(FIT_EDGE_VAR, css(edge));
    root.style.setProperty(FIT_W_VAR, css(width));
    root.style.setProperty(FIT_H_VAR, css(height));
    root.style.setProperty(FIT_RING_VAR, css(Math.round(RING_CSS_PX * dpr)));
    root.setAttribute(FIT_ATTR, "");
}

/**
 * Keeps the floater's page fitted as its window changes size or scale. One question to the host is out at a time: a
 * resize heard meanwhile asks once more when it is answered. Nothing is asked or written while an edge drag holds the
 * page at its own size: the release asks. Returns what stops it.
 */
export function installFloaterRingFit(windowSize: () => Promise<FloaterWindowSize>): () => void {
    let asking = false;
    let again = false;
    let stopped = false;
    const held = (): boolean => document.querySelector(ROOT_SELECTOR)?.hasAttribute(HOLD_ATTR) === true;
    const fit = async (): Promise<void> => {
        if (held()) return;
        if (asking) {
            again = true;
            return;
        }
        asking = true;
        do {
            again = false;
            const size = await windowSize().catch(() => null);
            const root = document.querySelector<HTMLElement>(ROOT_SELECTOR);
            if (!stopped && size && root && !held()) fitFloaterRoot(root, size, window.devicePixelRatio || 1);
        } while (again && !stopped);
        asking = false;
    };
    const onChange = (): void => void fit();
    const events = ["resize", REFIT_REQUEST];
    for (const type of events) window.addEventListener(type, onChange);
    onChange();
    return () => {
        stopped = true;
        for (const type of events) window.removeEventListener(type, onChange);
    };
}
