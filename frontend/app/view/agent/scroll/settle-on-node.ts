// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Landing a jump on a row the list has not measured yet (SPEC_AGENT_PANE_SEARCH_AND_DIM_MODE_2026_11_06 §4.3).
 *
 * A row far from the window is only an estimate until it mounts and the ResizeObserver reports its size, so a
 * jump aimed by the estimate lands short or long. The settler writes the aim at once (no smooth scroll: a
 * smooth scroll with a re-aim on top is the combination virtualised lists are reported to bounce on), then
 * re-aims whenever the layout slice's position for the row has moved from where it was aimed, until the aim has
 * held for a few frames in a row or the time is up. Anything the person does ends it at once, and so does a
 * newer jump, a zoom change or a resize: the person, not the search, wins.
 *
 * The positions it reads are the layout slice's (unzoomed CSS px), never a raw DOM pixel, and the writes go
 * through `scrollTranscriptTo`, the one scroll writer.
 */

/**
 * Longest a jump keeps re-aiming. It ends sooner, as soon as the aim has held while the layout is ready; this is
 * only the stop for a layout that never gets there. Rows drawn for the first time (markdown, code) take hundreds of
 * ms each on a cold pane, and a long jump goes through several such windows: a limit near a second ended jumps short.
 */
export const SETTLE_NODE_MAX_MS = 5000;
/** Frames in a row with the aim unchanged before the jump is taken as landed. */
export const SETTLE_NODE_QUIET_FRAMES = 3;
/** An aim that differs by less than this many px is the same aim. */
const SAME_AIM_PX = 1;

export interface NodeSettlerHost {
    /** The scroll position that puts the target where it belongs now; null while the row has no place yet. */
    aim: () => number | null;
    /** Move the transcript there (unzoomed CSS px). */
    write: (top: number) => void;
    /** The person is scrolling: a wheel, a touch, a key, a drag. */
    userActive: () => boolean;
    /** Changes when a zoom change or a resize voids the aim. */
    viewKey: () => string;
    /**
     * The layout has caught up with where the transcript is and has a height for every row in its window. Until it
     * has, an aim that holds only means the news has not arrived: the window follows the scroll position a frame
     * or more after a write, and the rows it draws are measured a frame after that.
     */
    ready: () => boolean;
    /** The aim held, and the jump is over. Not called for one that was called off or ran out of time. */
    landed?: () => void;
    frame: (cb: () => void) => number;
    cancelFrame: (id: number) => void;
    now: () => number;
}

export interface NodeSettler {
    /** Aim at the target and keep re-aiming until it lands; a jump in progress is dropped. */
    start: () => void;
    /** Stop at once, leaving the position where it is. */
    cancel: () => void;
    /** Rows were just measured, before the paint: a jump that is landing aims again in this same frame. */
    measured: () => void;
    /** A jump is landing, and the person has not taken over since it started. */
    active: () => boolean;
}

export function createNodeSettler(host: NodeSettlerHost): NodeSettler {
    let raf = 0;
    let running = false;
    let wasActive = false;
    // Bumped by every start and cancel: a frame that finds it changed belongs to a jump that is over.
    let token = 0;

    let aimed: number | null = null;
    let quiet = 0;
    /** Moves to the aim if it is another one by now; false when it is the same. */
    const reaim = (aim: number): boolean => {
        if (aimed !== null && Math.abs(aim - aimed) < SAME_AIM_PX) return false;
        host.write(aim);
        aimed = aim;
        quiet = 0;
        return true;
    };
    const takenOver = (): boolean => !wasActive && host.userActive();
    const stop = (): void => {
        token++;
        running = false;
        if (raf) host.cancelFrame(raf);
        raf = 0;
    };

    return {
        start() {
            stop();
            const mine = token;
            running = true;
            const startedAt = host.now();
            const key = host.viewKey();
            wasActive = host.userActive();
            aimed = host.aim();
            if (aimed !== null) host.write(aimed);
            quiet = 0;
            const tick = (): void => {
                raf = 0;
                if (mine !== token) return;
                // Input that began after the jump ends it; one already open when the jump started cannot be told
                // apart from the person's last flick, so it is let be.
                if (takenOver() || host.viewKey() !== key) return stop();
                const aim = host.aim();
                // The aim holding counts only once the layout has caught up with where the page is.
                if (aim !== null) quiet = !reaim(aim) && host.ready() ? quiet + 1 : 0;
                if (quiet >= SETTLE_NODE_QUIET_FRAMES) {
                    stop();
                    return host.landed?.();
                }
                if (host.now() - startedAt >= SETTLE_NODE_MAX_MS) return stop();
                raf = host.frame(tick);
            };
            raf = host.frame(tick);
        },
        cancel: stop,
        measured() {
            if (!running || takenOver()) return;
            const aim = host.aim();
            if (aim !== null) reaim(aim);
        },
        active: () => running && !takenOver(),
    };
}
