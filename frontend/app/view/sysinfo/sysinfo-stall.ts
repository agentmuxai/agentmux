// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Names why a sysinfo chart that should be drawing is not (#49327).
 *
 * A chart takes new samples only while nothing holds it back: the window is not being resized, the pane
 * is not paused, its tab is shown, no history load is in flight (it drops live samples), and srv's
 * samples keep arriving. A headless AgentMux's chart once stopped plotting for a while and then drew
 * fully again with nobody touching it, and no log said which of those held it. This watches the
 * pane while it is shown and unpaused and writes ONE `[sysinfo]` line when it has been held back for
 * `STALL_LOG_MS`, with the state of each, and one when it recovers.
 */

/** How long a pane that should be drawing may be held back before a line is written. */
export const STALL_LOG_MS = 10_000;

/** What a tick of the chart timer knew. */
export interface ChartTick {
    /** The window is being resized: the chart skips its redraw. */
    resizing: boolean;
    /** The person paused the chart. */
    paused: boolean;
    /** The pane's tab is shown (the model's gate for live samples and redraws). */
    visible: boolean;
    /** A history load is in flight: live samples are dropped meanwhile. */
    loading: boolean;
    /** The browser's own `document.visibilityState`, for the line (a throttled background tab). */
    pageVisible: string;
    /** Milliseconds since the last live sample arrived, or `null` before the first. */
    sampleAgeMs: number | null;
}

/** The reasons a shown, unpaused chart is held back; none when it is drawing. */
export function stallReasons(t: ChartTick): string[] {
    if (!t.visible || t.paused) return [];
    const reasons: string[] = [];
    if (t.resizing) reasons.push("resizing");
    if (t.loading) reasons.push("loading");
    if (t.sampleAgeMs != null && t.sampleAgeMs > STALL_LOG_MS) reasons.push("no-samples");
    return reasons;
}

/**
 * Feed it every chart tick. It writes the stall line once, at `STALL_LOG_MS` into a stall, and the
 * recovery line once when the stall ends. A pane that is hidden or paused is idle by choice, not stalled.
 */
export function createStallWatch(log: (line: string) => void, now: () => number) {
    let since: number | null = null;
    let logged = false;
    // When the pane last became shown and unpaused: samples are not taken while it is hidden, so an outage
    // cannot have begun before this.
    let watching: number | null = null;
    return (t: ChartTick): void => {
        const at = now();
        watching = !t.visible || t.paused ? null : (watching ?? at);
        const reasons = stallReasons(t);
        if (reasons.length === 0) {
            if (logged && since != null) log(`[sysinfo] chart drawing again after ${Math.round((at - since) / 1000)}s`);
            since = null;
            logged = false;
            return;
        }
        // Missing samples are only named once their age is past the limit, so the hold began when the last one
        // came, not now: counting from now would wait the limit twice. But not before the pane was last being
        // watched: the time it was hidden or paused is no outage.
        if (since == null) {
            const lastSample = at - (reasons.includes("no-samples") ? (t.sampleAgeMs ?? 0) : 0);
            since = Math.max(lastSample, watching ?? at);
        }
        if (logged || at - since < STALL_LOG_MS) return;
        logged = true;
        log(
            `[sysinfo] chart held back for ${Math.round((at - since) / 1000)}s: ${reasons.join("+")} ` +
                `resizing=${t.resizing} loading=${t.loading} visible=${t.visible} page=${t.pageVisible} ` +
                `sample-age=${t.sampleAgeMs == null ? "none" : Math.round(t.sampleAgeMs / 1000) + "s"}`
        );
    };
}
