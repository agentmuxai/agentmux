// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * A row's height in CSS pixels as a ResizeObserver reports it, without reading layout.
 *
 * The observers of the document list used to read `getBoundingClientRect().height / zoom` for each entry. A read after something
 * in the same round wrote (another pane's observer, or an effect an earlier callback set off) makes the browser lay the page out
 * on the spot, and with dozens of panes that was 0.5 to 0.7 s a callback in the operator's log. The entry already carries the
 * border-box height, in the same unzoomed CSS pixels the division gave (`entry-height.layout.test.ts` checks that in a real
 * browser, under a zoomed ancestor), so reading it costs nothing.
 */

/** The border-box height of the observed element in unzoomed CSS pixels. */
export function entryCssHeight(entry: ResizeObserverEntry, zoom: number): number {
    const box = entry.borderBoxSize;
    const size = box && box.length > 0 ? box[0] : undefined;
    if (size) return size.blockSize;
    // A report that carries no box size (an older webview, a test double): read it, as before.
    return entry.target.getBoundingClientRect().height / (zoom || 1); // perf:allow-layout-read — fallback only: the entry has no borderBoxSize
}
