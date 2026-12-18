// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Follow the latest output of a tool preview (ToolOverlayLog.tsx).
 * SPEC_TOOL_PREVIEW_HEIGHT_THIRD_AND_FOLLOW_LATEST_2026_09_25.md §3, and
 * Phase 3 of SPEC_AGENT_PANE_SCROLL_FOLLOW_STATE_MACHINE_2026_09_24.md: the
 * preview runs the transcript's own follow state machine (follow-scroll.ts).
 *
 * - FOLLOWING pins to the bottom on every content or box resize (`resized`,
 *   called from the preview's ResizeObserver).
 * - Only the user can detach: a scroll with no wheel / touch / scrollbar /
 *   scroll-key input in the input window never does, whatever its geometry
 *   (a browser clamp, scroll anchoring, the output cap trimming head lines).
 *   The one named exception is a search reveal (`revealTo`): it detaches by
 *   name before moving the box, or the next chunk would pin over the match.
 * - A user scroll that ends within 24 px of the bottom re-attaches.
 * - A preview that starts at the top (documents, content-first answers)
 *   starts DETACHED; if it starts streaming, it follows (`streamingStarted`).
 * Every change logs one `[scroll-follow] tool=<id> …` line.
 */

import { DETACHED, FOLLOWING, intentOf, type ScrollGeometry } from "../../../scroll/follow-controller";
import { createFollowScroll, type FollowScroll } from "../../../scroll/follow-scroll";

export interface PreviewFollow {
    /** Bind to the scroller once mounted; returns the cleanup. */
    attach(el: HTMLElement): () => void;
    following(): boolean;
    /** Still DETACHED only because the preview starts at the top. */
    detachedByDefault(): boolean;
    /** ResizeObserver callback (layout clean): pin while following. `applyResize(measureResize())`. */
    resized(): void;
    /**
     * The reads of `resized`, for a batch of resize callbacks (resize-batch.ts): the geometry to act on, or null when
     * there is nothing to do. Reads layout and writes nothing.
     */
    measureResize(): ScrollGeometry | null;
    /** The rest of `resized`, given what `measureResize` returned: the pin, with no layout read. */
    applyResize(geo: ScrollGeometry | null): void;
    /** Without ResizeObserver: the pin a rAF after the DOM flush. */
    pin(): void;
    /** The `scroll` handler. */
    scrolled(): void;
    /** A preview that started at the top began streaming: follow it. */
    streamingStarted(): void;
    /**
     * Move the box to `top` for a search reveal: detach the follow intent first, then write, so the next
     * streamed chunk's resize cannot pin back to the bottom over the occurrence just revealed.
     */
    revealTo(top: number): void;
    /** A different tool node took over this slot: start over from `following`. */
    restart(following: boolean): void;
}

export interface PreviewFollowOptions {
    el: () => HTMLElement | undefined;
    /** Inside a content-visibility:hidden panel: read and write no geometry. */
    hidden: () => boolean;
    /** The `tool=` tag for the log line. */
    tag: () => string;
    following: boolean;
}

const logLine = (tag: string, change: string, cause: string, detail?: string): void =>
    console.info("[scroll-follow]", `tool=${tag}`, `${change} cause=${cause}${detail ? ` ${detail}` : ""}`);

/** Each bound preview box's reveal, registered by `attach` so a search jump can route through its controller. */
const revealers = new WeakMap<HTMLElement, (top: number) => void>();

/**
 * Move a tool preview box to `top` (unzoomed CSS px), e.g. to reveal a search occurrence inside its clipped content.
 * Previews own their boxes' scrollTop writes (EXEMPT in check-transcript-scroll-writers.mjs); the transcript's writer
 * is scroll/one-way-flow.ts. A box with a bound preview controller goes through it (`revealTo`): its follow intent
 * detaches before the box moves, or the next streamed chunk would pin it back to the bottom. Any other box is
 * written directly, as before.
 */
export function scrollPreviewTo(el: HTMLElement, top: number): void {
    const reveal = revealers.get(el);
    if (reveal) reveal(top);
    else el.scrollTop = top;
}

/** What one preview's controller keeps between events: its start, its binding and whether it is only detached by default. */
interface PreviewCore {
    initial: boolean;
    byDefault: boolean;
    follow: FollowScroll | null;
    bound: HTMLElement | null;
}

const geometryOf = (el: HTMLElement): ScrollGeometry => ({
    scrollTop: el.scrollTop,
    scrollHeight: el.scrollHeight,
    clientHeight: el.clientHeight,
});

// The only writer of scrollTop-to-bottom. Re-checks isConnected: a
// Switch-branch flip can detach the element, and writing scrollTop on a
// detached node raised the `replaceChild` race that crashed v0.33.799.
// `known`: the geometry a resize callback has just read. With it nothing is read here: the box ends at the bottom, which
// is `scrollHeight - clientHeight` (a write does not change either), so the reducer is told that without asking layout.
function pinPreviewNow(core: PreviewCore, opts: PreviewFollowOptions, known?: ScrollGeometry): void {
    const el = opts.el();
    const follow = core.follow;
    if (!el || !follow?.following() || !el.isConnected || opts.hidden()) return;
    if (known) {
        el.scrollTop = known.scrollHeight;
        follow.noteGeometry({ ...known, scrollTop: Math.max(0, known.scrollHeight - known.clientHeight) });
        return;
    }
    el.scrollTop = el.scrollHeight;
    follow.noteGeometry(geometryOf(el));
}

function bindPreview(core: PreviewCore, opts: PreviewFollowOptions, el: HTMLElement): void {
    core.follow?.dispose();
    core.follow = createFollowScroll(
        el,
        {
            // Re-attach and streaming-started pins land on the next frame,
            // like every other pin here: never a layout read in an effect or
            // an input handler.
            pin: () => requestAnimationFrame(() => pinPreviewNow(core, opts)),
            loadOlder: () => {},
            hasOlderHistory: () => false,
            loadingOlder: () => false,
            // Only follow changes, as before: hidden / shown is not one here.
            transition: (from, to, cause, detail) => {
                if (intentOf(from) === intentOf(to)) return;
                core.byDefault = false;
                const change = intentOf(to) === "FOLLOWING" ? "detached→following" : "following→detached";
                logLine(opts.tag(), change, cause.replace(/^jump-to-bottom:/, ""), detail);
            },
        },
        core.initial ? FOLLOWING : DETACHED
    );
}

// Detach before the write: a programmatic scrollTop move is not a user scroll, so it never detaches
// on its own, and `applyResize` would pin the next chunk back to the bottom. Clearing `byDefault`
// too: a reveal is a deliberate jump, so a preview that started at the top must not be followed
// again just because it is still streaming. The geometry is noted after the write, as after a pin,
// so the reducer's last-known position is the revealed one and not the bottom it just left.
function revealPreviewTo(core: PreviewCore, top: number): void {
    if (!core.bound) return;
    core.byDefault = false;
    core.follow?.detach("search-reveal");
    core.bound.scrollTop = top;
    if (core.follow) core.follow.noteGeometry(geometryOf(core.bound));
}

/** The preview's FOLLOWING / DETACHED is the shared reducer's. */
export function createPreviewFollow(opts: PreviewFollowOptions): PreviewFollow {
    const core: PreviewCore = { initial: opts.following, byDefault: !opts.following, follow: null, bound: null };
    const revealTo = (top: number): void => revealPreviewTo(core, top);
    return {
        attach(el) {
            core.bound = el;
            bindPreview(core, opts, el);
            revealers.set(el, revealTo);
            return () => {
                if (revealers.get(el) === revealTo) revealers.delete(el);
                core.follow?.dispose();
                core.follow = null;
                core.bound = null;
            };
        },
        following: () => (core.follow ? core.follow.following() : core.initial),
        detachedByDefault: () => core.byDefault,
        resized() {
            this.applyResize(this.measureResize());
        },
        measureResize() {
            const el = opts.el();
            if (!el || !core.follow || opts.hidden() || !el.isConnected) return null;
            return geometryOf(el);
        },
        applyResize(geo) {
            if (!geo || !core.follow) return;
            // A preview that starts at the top mounts on a short "Running…"
            // placeholder with nothing to scroll. Fed to the reducer, that
            // geometry would re-follow it (DETACHED + no overflow) and pin the
            // result to the bottom when it arrives. Until the user or streaming
            // decides, only track the geometry.
            if (core.byDefault) {
                core.follow.noteGeometry(geo);
                return;
            }
            if (core.follow.observed("content", geo)) pinPreviewNow(core, opts, geo);
        },
        pin: () => pinPreviewNow(core, opts),
        scrolled() {
            const el = opts.el();
            if (!el || !core.follow || opts.hidden()) return;
            core.follow.scrolled(geometryOf(el), core.follow.windowOpen() || core.follow.pointerHeld());
        },
        streamingStarted() {
            core.follow?.jumpToBottom("streaming-started");
        },
        revealTo,
        restart(following) {
            core.initial = following;
            core.byDefault = !following;
            if (core.bound) bindPreview(core, opts, core.bound);
        },
    };
}
