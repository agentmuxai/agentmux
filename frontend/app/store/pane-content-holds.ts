// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Whether a pane's first content is in place yet, per block, so a hidden
 * window tab can be shown without its panes visibly loading
 * (docs/analysis/ANALYSIS_WINDOW_TAB_SWITCH_PAINT_2026_09_30.md §9).
 *
 * A pane counts once it has mounted (`registerPaneMounted`, block.tsx), its
 * view has declared that it reports its own loading (`trackPaneContent`),
 * and no hold is outstanding for it. Holds come from the pane's loading
 * cover (`createPaneReadiness`'s `holdFor`, released when the cover is gone)
 * and from views whose first data arrives outside it (sysinfo's history,
 * swarm's first list).
 *
 * Opt-in on purpose (Codex on #4132): a view that loads asynchronously
 * without reporting it (toolchain's probes, say) must not count as settled
 * just because it mounted. A pane whose view doesn't track its content is
 * never settled, so a tab holding one keeps its first reveal gated.
 *
 * A pane that is shown again may also cover itself while it redraws
 * (`holdPaneShow`): only a wait that asks for it counts those.
 *
 * Plain counters, read by polling (tab-content-settled.ts): nothing renders
 * off them.
 */

const mountedCount = new Map<string, number>();
const trackedCount = new Map<string, number>();
const holdCount = new Map<string, number>();
let showHolds = 0;

const bump = (m: Map<string, number>, id: string, by: number) => {
    const n = (m.get(id) ?? 0) + by;
    if (n > 0) m.set(id, n);
    else m.delete(id);
};

/** Note `blockId`'s pane as mounted; call the returned function on unmount. */
export function registerPaneMounted(blockId: string): () => void {
    bump(mountedCount, blockId, 1);
    let done = false;
    return () => {
        if (done) return;
        done = true;
        bump(mountedCount, blockId, -1);
    };
}

/**
 * Declare that `blockId`'s view reports its own loading through holds, so the
 * pane can count as settled. Call the returned function on unmount.
 */
export function trackPaneContent(blockId: string): () => void {
    bump(trackedCount, blockId, 1);
    let done = false;
    return () => {
        if (done) return;
        done = true;
        bump(trackedCount, blockId, -1);
    };
}

/** Hold `blockId`'s content as still loading; the returned release is idempotent. */
export function holdPaneContent(blockId: string): () => void {
    bump(holdCount, blockId, 1);
    let released = false;
    return () => {
        if (released) return;
        released = true;
        bump(holdCount, blockId, -1);
    };
}

/** A pane is covered while it redraws after being shown again; the returned release is idempotent. */
export function holdPaneShow(): () => void {
    showHolds++;
    let released = false;
    return () => {
        if (released) return;
        released = true;
        showHolds--;
    };
}

/**
 * Whether what a cover waits for is in place: the tab's panes (`expected`, null while its layout is not loaded) are
 * all mounted, none that reports its own loading still holds its content, and, with `waitShows`, none is redrawing
 * behind a cover of its own.
 */
export function tabContentReady(expected: string[] | null, mounted: ReadonlySet<string>, waitShows: boolean): boolean {
    return (
        expected != null &&
        !(waitShows && showHolds > 0) &&
        expected.every((id) => mounted.has(id)) &&
        expected.every((id) => !paneContentTracked(id) || paneContentSettled(id))
    );
}

/** Mounted, tracked by its view, and with nothing still holding its content. */
export function paneContentSettled(blockId: string): boolean {
    return mountedCount.has(blockId) && trackedCount.has(blockId) && !holdCount.has(blockId);
}

/**
 * Whether the pane's view reports its own loading (opt-in, `trackPaneContent`). A pane that does not is never
 * "settled"; a wait that can only end at its cap (the tab-switch cover, task #49750) must not wait on one.
 */
export function paneContentTracked(blockId: string): boolean {
    return mountedCount.has(blockId) && trackedCount.has(blockId);
}
