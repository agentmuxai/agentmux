// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The hand-over from a closing pane to the frame that stands in for it (`ClosedPaneGhosts`), in a real browser.
 * The pane's fade runs on without the main thread; the ghost is made by the layout change, whose own work can hold
 * the next frame. The ghost must never show the pane brighter than it would be at that moment: that is one flash
 * on the way out. A second, never removed element runs the pane's fade beside it and says what that would be.
 *
 * Neither fade is read off the runner's own clock: when a frame is drawn depends on its load. The pane's fade is
 * paused and the two are sampled at one stated moment, the ghost's from the start time its own animation holds.
 * Compiles the real `tilelayout.scss`; skips on a machine with no usable browser (layout-browser.ts findBrowser).
 */

import { join } from "node:path";
import * as sass from "sass";
import { beforeAll, describe, expect, it } from "vitest";
import { findBrowser, measureInBrowser, NO_BROWSER_HINT } from "@/app/view/agent/components/layout-browser";
import { pinFadeStart } from "../lib/layoutClosing";

const BROWSER = findBrowser();
if (!BROWSER) console.info(NO_BROWSER_HINT);

const css =
    sass.compile(join(__dirname, "../../app/_keyframes.scss")).css +
    sass.compile(join(__dirname, "../lib/tilelayout.scss")).css;

const TOKENS = `:root{--duration-base:160ms;--duration-fast:100ms;--border-color:#555;--block-bg-color:#333;--radius-md:6px;
--header-height:30px;--zoomfactor:1;--ease-out:ease-out}body{margin:0;background:#111}`;

interface Handover {
    ghost: number;
    pane: number;
}

/** How long the main thread is held between the ghost being made and the first frame that can draw it. */
const HELD_MS = [0, 100];
/** How far the pane's fade has got when the ghost is made, and how long after that the two are compared (ms). */
const CARRIED_MS = 40;
const SAMPLED_MS = 30;

const page = `<!doctype html><html><head><style>${TOKENS}${css}</style></head><body>
<div class="tile-layout" style="height:300px"><div class="ghost-container"></div><div class="display-container"></div></div>
<div id="witness" style="width:20px;height:20px;background:#fff"></div>
<script>
const pin = ${pinFadeStart.toString()};
const frame = () => new Promise((done) => requestAnimationFrame(done));
const ghosts = document.querySelector(".ghost-container");
const witness = document.getElementById("witness");
async function handOver(heldMs) {
    ghosts.textContent = "";
    const tile = document.createElement("div");
    tile.className = "tile-node";
    tile.style.cssText = "width:200px;height:200px";
    document.querySelector(".display-container").append(tile);
    witness.style.transition = "none";
    witness.style.opacity = "1";
    await frame();
    await frame();
    // The click: the pane's own fade begins (TileLayout.core.tsx \`leaves\`).
    for (const el of [tile, witness]) {
        el.style.transition = "opacity var(--duration-base) ease-out";
        el.style.opacity = "0";
    }
    getComputedStyle(witness).opacity; // the style change that makes the transition
    const fade = witness.getAnimations()[0];
    fade.pause();
    await frame();
    await frame();
    // The layout change: the pane goes, the ghost is made as ClosedPaneGhosts makes it.
    tile.remove();
    const ghost = document.createElement("div");
    ghost.className = "tile-ghost";
    const madeAt = performance.now();
    ghost.style.animationDuration = "var(--duration-base)";
    ghost.style.animationDelay = "-${CARRIED_MS}ms";
    ghost.innerHTML = '<div class="tile-ghost-frame"></div>';
    ghosts.append(ghost);
    requestAnimationFrame(() => pin(ghost, madeAt));
    // The rest of the layout change.
    while (performance.now() < madeAt + heldMs) {}
    await frame();
    await frame();
    // One moment, SAMPLED_MS after the ghost was made: the pane has by then faded that much further, and the ghost
    // has run since whatever start time it holds.
    const run = ghost.getAnimations()[0];
    const startedAt = run.startTime;
    run.pause();
    run.currentTime = madeAt + ${SAMPLED_MS} - startedAt;
    fade.currentTime = ${CARRIED_MS + SAMPLED_MS};
    return { ghost: Number(getComputedStyle(ghost).opacity), pane: Number(getComputedStyle(witness).opacity) };
}
(async () => {
    const out = [];
    for (const heldMs of ${JSON.stringify(HELD_MS)}) out.push(await handOver(heldMs));
    const result = document.createElement("pre");
    result.id = "result";
    result.textContent = JSON.stringify(out);
    document.body.append(result);
})();
</script></body></html>`;

describe.skipIf(!BROWSER)("the ghost of a closed pane, in a browser", () => {
    let onTime: Handover;
    let late: Handover;
    beforeAll(async () => {
        [onTime, late] = await measureInBrowser<Handover[]>(BROWSER!, page, { width: 400, height: 400 });
    }, 90_000);

    it("carries on from where the pane's fade has got to", () => {
        // Mid-fade, so that the two agreeing says something.
        expect(onTime.pane).toBeGreaterThan(0.2);
        expect(onTime.pane).toBeLessThan(0.8);
        expect(Math.abs(onTime.ghost - onTime.pane)).toBeLessThan(0.02);
    });

    it("is not brighter than the pane would be when its first frame comes late", () => {
        expect(late.ghost).toBeLessThanOrEqual(late.pane + 0.05);
    });
});
