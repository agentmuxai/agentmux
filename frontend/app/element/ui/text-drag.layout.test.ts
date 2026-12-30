// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * A selection drag out of a text field, in a real browser: a pane tile carries `transform: translate3d`, and
 * under a transformed ancestor the engine maps a pointer that has left the field to the wrong character. The
 * guard (`text-drag.ts`) sets the selection from where the pointer is. Each case runs the same drag twice, once
 * in the tile as the app lays it out (moved by a transform, the guard installed) and once beside it moved by a
 * margin with no guard, where the engine is right, and the selections must match at every point of the drag.
 * (The cause is the engine's, not the app's: in a bare page with no app styles, a textarea in a box moved by
 * `transform: translateX(600px)` mis-selects the same way while one moved by `margin-left: 600px` does not.)
 * Skips with no usable browser.
 */
import { readFileSync } from "node:fs";
import { join } from "node:path";
import ts from "typescript";
import { describe, expect, it } from "vitest";
import { findBrowser, NO_BROWSER_HINT } from "@/app/view/agent/components/layout-browser";
import { driveInBrowser, type DrivenPage } from "@/app/view/agent/components/layout-drive";

const BROWSER = findBrowser();
if (!BROWSER) console.info(NO_BROWSER_HINT);
// The guard's own source, compiled to a script that leaves its exports on `TD`.
const compile = (file: string) =>
    ts.transpileModule(readFileSync(join(__dirname, file), "utf8"), { compilerOptions: { module: ts.ModuleKind.CommonJS, target: ts.ScriptTarget.ES2020 } }).outputText;
// The guard's one import from outside this folder asks which system it is on: the page's browser says.
const PLATFORM = `{ isMacOS: function () { return navigator.platform.indexOf("Mac") === 0; } }`;
const GUARD = `var OUT = {}; (function (exports) {${compile("drag-lag.ts")}})(OUT); var TD = {}; (function (exports, require) {${compile("text-drag.ts")}})(TD, function (from) { return from === "@/util/platformutil" ? ${PLATFORM} : OUT; });`;
// The stylesheet rules the guard turns its marker into: the real ones, not a copy.
const RULES = "";

interface Case {
    kind: "textarea" | "input";
    /** Where the pane's left edge is: 0 is the leftmost pane. */
    x: number;
    /** The pane's `zoom`. */
    zoom: number;
}

const TEXT = "alpha beta gamma delta epsilon zeta eta theta iota kappa lambda mu nu xi omicron pi rho sigma tau";

/** The agent pane's shape: a tile moved by a transform (or, for the control, a margin) around a slot that sets `pointer-events: auto` inline. */
function fixture(c: Case, moved: "transform" | "margin"): string {
    const shift = moved === "transform" ? `transform:translate3d(${c.x}px,0,0)` : `margin-left:${c.x}px`;
    const field =
        c.kind === "textarea"
            ? `<textarea id="f" style="display:block;width:260px;height:64px;font:13px monospace;resize:none;overflow:hidden">${TEXT}</textarea>`
            : `<input id="f" style="display:block;width:260px;font:13px monospace" value="alpha beta gamma delta eps">`;
    return `<!doctype html><meta charset="utf-8"><style>html,body{margin:0;overflow:hidden}${RULES}</style>
<div id="tile" style="position:absolute;left:0;top:40px;width:520px;height:300px;${shift}">
<div id="slot" style="position:absolute;inset:0;pointer-events:auto"><div style="zoom:${c.zoom};padding:20px">${field}</div></div></div>
<script>${moved === "transform" ? `${GUARD};TD.installTextDragGuard(window);` : ""}</script>`;
}

type Sel = [number, number, string];
interface Run {
    steps: Record<string, Sel>;
    /** Pointer and mouse events during the drag that reached the pane's slot itself (not the field): a hover, a click. */
    slotEvents: number;
}

/** Press in the field's first line, drag out left, right, above and below, then out of the window, and release. */
async function drag(p: DrivenPage): Promise<Run> {
    for (let i = 0; i < 50 && !(await p.eval<boolean>(`!!document.getElementById("f")`)); i++) await new Promise((res) => setTimeout(res, 100));
    if (!(await p.eval<boolean>(`!!document.getElementById("f")`))) {
        throw new Error("the fixture field never appeared: " + (await p.eval<string>(`location.href + " " + document.readyState + " " + String(document.body?.innerHTML.length)`)));
    }
    const r = await p.eval<{ left: number; right: number; top: number; bottom: number }>(
        `(() => { const b = document.getElementById("f").getBoundingClientRect(); return { left: b.left, right: b.right, top: b.top, bottom: b.bottom }; })()`
    );
    const sel = () => p.eval<Sel>(`(() => { const f = document.getElementById("f"); return [f.selectionStart, f.selectionEnd, f.selectionDirection]; })()`);
    await p.eval(`document.getElementById("f").focus()`);
    const line = r.top + 9;
    const mid = (r.left + r.right) / 2;
    let at = { x: r.left + (r.right - r.left) * 0.7, y: line };
    await p.mouse("mouseMoved", at.x, line);
    await p.mouse("mousePressed", at.x, line);
    await p.eval(`(() => { window.__slotEvents = 0; for (const t of ["pointerover", "pointerenter", "mouseover", "mouseenter", "pointermove", "mousemove", "pointerup", "mouseup", "click"]) document.addEventListener(t, (e) => { const f = document.getElementById("f"); if (e.target !== f && document.getElementById("slot").contains(e.target)) window.__slotEvents++; }, true); })()`);
    const to = async (x: number, y: number): Promise<void> => {
        for (let i = 1; i <= 6; i++) {
            await p.mouse("mouseMoved", at.x + ((x - at.x) * i) / 6, at.y + ((y - at.y) * i) / 6);
            await new Promise((res) => setTimeout(res, 20));
        }
        at = { x, y };
        await new Promise((res) => setTimeout(res, 60));
    };
    const steps: Record<string, Sel> = {};
    const left = Math.max(r.left - 15, 1); // still over the pane's slot
    const farLeft = Math.max(r.left - 150, 1); // over whatever is left of the pane
    await to(mid, line);
    steps.inside = await sel();
    await to(left, line);
    steps.left = await sel();
    await to(r.right + 60, line);
    steps.right = await sel();
    await to(mid, r.top - 15);
    steps.above = await sel();
    await to(mid, r.bottom + 15);
    steps.below = await sel();
    await to(farLeft, r.bottom + 15);
    steps.belowLeft = await sel();
    await to(farLeft, line);
    steps.farLeft = await sel();
    await to(-20, -20);
    steps.outsideWindow = await sel();
    await p.mouse("mouseReleased", at.x, at.y);
    await new Promise((res) => setTimeout(res, 100));
    steps.released = await sel();
    // Which end the keyboard moves next: the drag above ends backward.
    await shiftArrow(p, "Right");
    steps.shiftRight = await sel();
    return { steps, slotEvents: await p.eval<number>(`window.__slotEvents`) };
}

/** Three presses of Shift+Left or Shift+Right, with the editing command each one runs. */
async function shiftArrow(p: DrivenPage, side: "Left" | "Right"): Promise<void> {
    const key = `Arrow${side}`;
    for (let i = 0; i < 3; i++) await p.key(key, key, side === "Left" ? 37 : 39, 8, [`move${side}AndModifySelection`]);
    await new Promise((res) => setTimeout(res, 60));
}

/** Where a slow drag starts (from the field's left edge), which side it leaves by, and whether all is selected first. */
interface Slow {
    from: (width: number) => number;
    out: "left" | "right";
    selected?: boolean;
    /** The field holds more than it shows, and scrolls under the held button after this many one-pixel moves. */
    scrollAfter?: number;
}

/**
 * A drag out of the field a pixel at a time, as a real mouse moves (the big jumps above pass the drag's slop on the
 * first move, before the engine has selected anything), then Shift with the arrow of the other side.
 */
const slowDrag = (how: Slow) => async (p: DrivenPage): Promise<Sel[]> => {
    for (let i = 0; i < 50 && !(await p.eval<boolean>(`!!document.getElementById("f")`)); i++) await new Promise((res) => setTimeout(res, 100));
    const r = await p.eval<{ left: number; right: number; top: number }>(
        `(() => { const b = document.getElementById("f").getBoundingClientRect(); return { left: b.left, right: b.right, top: b.top }; })()`
    );
    const sel = () => p.eval<Sel>(`(() => { const f = document.getElementById("f"); return [f.selectionStart, f.selectionEnd, f.selectionDirection]; })()`);
    const x = r.left + how.from(r.right - r.left);
    const y = r.top + 9;
    if (how.selected) await p.eval(`(() => { const f = document.getElementById("f"); f.focus(); f.select(); })()`);
    if (how.scrollAfter !== undefined) await p.eval(`(() => { const f = document.getElementById("f"); f.value = ${JSON.stringify(`${TEXT} `.repeat(4))}; f.setSelectionRange(0, 0); f.scrollTop = 0; })()`);
    await p.mouse("mouseMoved", x, y);
    await p.mouse("mousePressed", x, y);
    let at = x;
    const [end, step] = how.out === "left" ? [r.left - 20, -1] : [r.right + 20, 1];
    for (let moves = 0; step * (end - at) > 0; moves++) {
        if (moves === how.scrollAfter) {
            await p.eval(`document.getElementById("f").scrollTop = 32`);
            // The scroll event comes with the next frame.
            await new Promise((res) => setTimeout(res, 100));
        }
        await p.mouse("mouseMoved", (at += step), y);
    }
    await new Promise((res) => setTimeout(res, 60));
    await p.mouse("mouseReleased", at, y);
    await new Promise((res) => setTimeout(res, 100));
    const released = await sel();
    await shiftArrow(p, how.out === "left" ? "Right" : "Left");
    return [released, await sel()];
};

const SIZE = { width: 1000, height: 600 };
const run = async (c: Case, moved: "transform" | "margin"): Promise<Run> => driveInBrowser(BROWSER!, fixture(c, moved), SIZE, drag);

describe.skipIf(!BROWSER)("a selection drag out of a text field", () => {
    const cases: Case[] = [
        { kind: "textarea", x: 0, zoom: 1 },
        { kind: "textarea", x: 400, zoom: 1 },
        { kind: "textarea", x: 400, zoom: 1.25 },
        { kind: "input", x: 400, zoom: 1 },
        { kind: "input", x: 400, zoom: 1.25 },
    ];
    for (const c of cases) {
        it(`selects what the pointer is over, in a pane moved by a transform: ${c.kind}, pane at ${c.x}, zoom ${c.zoom}`, async (ctx) => {
            const moved = await run(c, "transform");
            const control = await run(c, "margin");
            // On Linux, headless Chrome (the shell and the full browser) does not drag-select in a single-line input from
            // synthetic mouse events: the caret just follows the pointer, with or without a transform. With no oracle there the
            // case skips, so a drag out of a single-line input is checked on macOS and not on Linux.
            if (c.kind === "input" && control.steps.inside[0] === control.steps.inside[1]) ctx.skip();
            expect(moved.steps).toEqual(control.steps);
            // The pane's slot sets `pointer-events: auto` inline: during the drag nothing in the pane but the field gets the pointer.
            expect(moved.slotEvents).toBe(0);
        }, 120_000);
    }
    const textarea: Case = { kind: "textarea", x: 400, zoom: 1 };
    const both = async (how: Slow): Promise<[Sel[], Sel[]]> => [
        await driveInBrowser(BROWSER!, fixture(textarea, "transform"), SIZE, slowDrag(how)),
        await driveInBrowser(BROWSER!, fixture(textarea, "margin"), SIZE, slowDrag(how)),
    ];

    it("keeps the character next to the press, in a slow drag out of a textarea in a pane moved by a transform", async () => {
        const [moved, control] = await both({ from: (width) => width * 0.4, out: "left" });
        expect(moved).toEqual(control);
    }, 120_000);

    // The engine takes the character under the press when the pointer first moves, and keeps it: a scroll before that
    // moves what is there, a scroll after it does not.
    it("starts where a plain text box does, when the field scrolls under the held button before the drag is marked", async () => {
        for (const scrollAfter of [0, 2]) {
            const [moved, control] = await both({ from: (width) => width * 0.4, out: "left", scrollAfter });
            expect(moved, `scrolled after ${scrollAfter} moves`).toEqual(control);
        }
    }, 240_000);

    // Only macOS starts a new selection from a press inside one: elsewhere the press picks the selected text up to move it.
    it.skipIf(process.platform !== "darwin")("selects from the press, when a quick drag starts inside a selection", async () => {
        // In the middle of it, and on its first character.
        for (const how of [{ from: (width: number) => width * 0.4, out: "left" }, { from: () => 2, out: "right" }] as const) {
            const [moved, control] = await both({ ...how, selected: true });
            expect(moved).toEqual(control);
        }
    }, 240_000);
});
