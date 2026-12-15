// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The cover over a window's tab content while a switch settles: the theme's own background with the AgentMux
 * mark, up in the click's frame and gone once the destination tab has settled (task #49750; the state is in
 * store/tab-switch-cover.ts, the settle wait in workspace.tsx).
 *
 * The element stays mounted (hidden by `.is-hidden`) so its overlay rectangle is already known when the click
 * comes: registering it on the click read the page's layout (getBoundingClientRect, 46–53 ms on a loaded
 * window, inside the click's own task). Its rectangle now comes from the ResizeObserver after layout and is
 * cached; the click only flips the hidden class and sends the cached cut to the host, all on the compositor's
 * terms (the fade is opacity only, the mark is transform only, and the cover has its own layer up front).
 *
 * A native browser pane sits above the DOM at the window level, so it would draw over this cover. The cover
 * therefore registers its box as a pane overlay (`usePaneOverlayRect`, the same mechanism a menu over a browser
 * pane uses): the host cuts the pane around this box, or hides it whole. Explicit registration is what cuts it
 * on every platform (the Windows-only auto-discovery service is not needed for this one).
 *
 * While it is on screen the animation is the top priority (task #50236): the stream scheduler flushes at most
 * one pane a frame behind the opaque cover and nothing while the cover fades, batched object updates use a
 * smaller frame budget, and incoming output/telemetry events wait for the fade's end (stream-scheduler.ts,
 * mos-update-queue.ts, mps.ts).
 */

import { BrainSpinner } from "@/app/element/BrainSpinner";
import { longestTaskStartedBetween } from "@/app/diag/main-thread-blocked";
import { flushPaneOverlayClipNow, usePaneOverlayRect, type OverlayRect } from "@/app/platform/pane-overlay";
import { createEffect, createSignal, on, onCleanup, onMount, type Accessor, type JSX } from "solid-js";
import { tabSwitchCover, TAB_SWITCH_COVER_FADE_MS } from "@/app/store/tab-switch-cover";
import "./tab-switch-cover.scss";

/** One frame at 60 Hz, with the same 0.7 ms tolerance as the frame sample. */
const FRAME_MS = 16.67;
const FRAME_TOLERANCE_MS = 17;

/**
 * The cover animation's own record: frames sampled from the click to the end of the reveal, how many ran long
 * enough to miss a frame, the worst gap, and the longest main-thread task in that span.
 */
function sampleCoverAnimation(phase: Accessor<string>): void {
    let sampleRaf: number | undefined;
    let sampling = false;
    let sampleStart = 0;
    let lastFrameAt = 0;
    let sampledFrames = 0;
    let droppedFrames = 0;
    let worstFrameMs = 0;
    const stopSample = () => {
        sampling = false;
        if (sampleRaf !== undefined) cancelAnimationFrame(sampleRaf);
        sampleRaf = undefined;
    };
    const startSample = () => {
        stopSample();
        sampling = true;
        sampleStart = performance.now();
        lastFrameAt = sampleStart;
        sampledFrames = 0;
        droppedFrames = 0;
        worstFrameMs = 0;
        const tick = (now: number) => {
            if (!sampling) return;
            const gap = now - lastFrameAt;
            if (gap > FRAME_TOLERANCE_MS) {
                droppedFrames += Math.max(1, Math.round(gap / FRAME_MS) - 1);
            }
            if (gap > worstFrameMs) worstFrameMs = gap;
            lastFrameAt = now;
            sampledFrames++;
            sampleRaf = requestAnimationFrame(tick);
        };
        sampleRaf = requestAnimationFrame(tick);
    };
    const finishSample = () => {
        if (!sampling) return;
        stopSample();
        const end = performance.now();
        const longest = longestTaskStartedBetween(sampleStart, end);
        console.info(
            `[perf] tab-switch-cover ms=${Math.round(end - sampleStart)} frames=${sampledFrames} dropped=${droppedFrames} worst-frame=${Math.round(worstFrameMs)}ms longest-task=${longest == null ? "n/a" : `${longest}ms`}`
        );
    };
    createEffect(
        on(
            phase,
            (current) => {
                if (current === "covered") startSample();
                else if (current === "hidden") finishSample();
                // "fading" keeps the sample running through the reveal.
            },
            { defer: true }
        )
    );
    onCleanup(stopSample);
}

/** The cover itself, always mounted: hidden while no switch runs, opaque while covered, fading on reveal. */
function CoverSurface(): JSX.Element {
    let el: HTMLDivElement | undefined;
    const [rect, setRect] = createSignal<OverlayRect | undefined>();
    const phase = () => tabSwitchCover().phase;
    const visible = () => phase() !== "hidden";
    const fading = () => phase() === "fading";

    // Cuts the native panes under the cover while it is visible; the rect is cached by the ResizeObserver below,
    // so the click's task never reads layout.
    usePaneOverlayRect(() => (visible() ? rect() : undefined));
    // Mark the cut in the click's own task (not at the frame boundary): the host must cut a native pane before
    // this frame paints, or the page that was on screen draws over the cover for one frame.
    createEffect(
        on(
            phase,
            (current) => {
                if (current !== "covered" || !rect()) return;
                flushPaneOverlayClipNow();
            },
            { defer: true }
        )
    );

    onMount(() => {
        if (!el) return;
        const measure = () => {
            if (!el) return;
            const r = el.getBoundingClientRect();
            if (r.width > 0 && r.height > 0) setRect({ x: r.x, y: r.y, w: r.width, h: r.height });
        };
        // After layout, never in the click: the first answer from the ResizeObserver, with a frame fallback.
        const raf = requestAnimationFrame(measure);
        const observer = typeof ResizeObserver !== "undefined" ? new ResizeObserver(measure) : undefined;
        observer?.observe(el);
        onCleanup(() => {
            cancelAnimationFrame(raf);
            observer?.disconnect();
        });
    });

    sampleCoverAnimation(phase);

    return (
        <div
            ref={(e) => (el = e)}
            class={`tab-switch-cover${visible() ? "" : " is-hidden"}${fading() ? " is-fading" : ""}`}
            aria-hidden="true"
            // One duration for the state machine and the fade: the store decides when the fade is over.
            style={{ "transition-duration": `${TAB_SWITCH_COVER_FADE_MS}ms` }}
        >
            <BrainSpinner flip={visible()} />
        </div>
    );
}

export function TabSwitchCover(): JSX.Element {
    // Always mounted: the hidden element caches the content area's rect for the next click.
    return <CoverSurface />;
}
