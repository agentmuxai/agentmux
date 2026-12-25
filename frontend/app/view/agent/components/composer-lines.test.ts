// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { describe, expect, it } from "vitest";

import { DWELL_MS, SPARE_PX, bestLines, lineCost, linesFit, nextLines, type LineItem, type LinesInput, type LinesState, type StripLine } from "./composer-lines";

const GAP = 5;

// The items as a browser measured them in the app's face and sizes, rounded up as the strip rounds them: a full form
// and the short one an item takes when narrow. A leader's strip, the role tag being the longest; Shell has the
// NATIVE tag in it, and the readout the fixed boxes of its figures.
const FULL: Record<string, number> = { runtime: 172, auth: 144, seat: 110, stats: 77, ctx: 137, hostShell: 140 };
const SHORT: Record<string, number> = { runtime: 172, auth: 18, seat: 50, stats: 62, ctx: 79, hostShell: 93 };

const itemsOf = (widths: Record<string, number>, keys = Object.keys(widths)): LineItem[] => keys.map((key) => ({ key, width: widths[key] }));
const keys = (line: StripLine): string[] => [...line.left, ...line.right];
const shape = (lines: StripLine[]): string => lines.map((l) => `${l.left.join("+")}|${l.right.join("+")}`).join(" / ");

/** The fewest lines these widths can take, found apart from the code under test: the smallest cover by sets that fit. */
function fewestLines(items: LineItem[], available: number): number {
    const fits = (mask: number): boolean => {
        const in_ = items.filter((_, i) => mask & (1 << i));
        return in_.length < 2 || in_.reduce((s, i) => s + i.width, 0) + (in_.length - 1) * GAP <= available + 0.5;
    };
    const best: number[] = [0];
    for (let mask = 1; mask < 1 << items.length; mask++) {
        best[mask] = Infinity;
        for (let line = mask; line > 0; line = (line - 1) & mask) {
            if (fits(line)) best[mask] = Math.min(best[mask], best[mask ^ line] + 1);
        }
    }
    return best[(1 << items.length) - 1];
}

const SETS: [string, string[]][] = [
    ["a leader", ["runtime", "auth", "seat", "stats", "ctx", "hostShell"]],
    ["a worker", ["runtime", "auth", "seat", "ctx", "hostShell"]],
    ["no seat", ["runtime", "auth", "stats", "ctx", "hostShell"]],
    ["no model button", ["auth", "stats", "ctx", "hostShell"]],
    ["only a shell", ["hostShell"]],
];

describe("bestLines", () => {
    it.each(SETS)("takes the fewest lines at every width from 200 to 900 (%s)", (_name, set) => {
        for (const widths of [FULL, SHORT]) {
            for (let available = 200; available <= 900; available++) {
                const items = itemsOf(widths, set);
                const lines = bestLines(items, available, GAP);
                expect(lines.length, `at ${available}: ${shape(lines)}`).toBe(fewestLines(items, available));
                expect(linesFit(lines, items, available, GAP), `at ${available}: ${shape(lines)}`).toBe(true);
                expect(lines.flatMap(keys).sort()).toEqual([...set].sort());
                expect(lines[lines.length - 1].right.at(-1), `Shell's corner at ${available}: ${shape(lines)}`).toBe("hostShell");
                for (const line of lines) {
                    if (keys(line).length > 1) expect(line.left.length && line.right.length, `at ${available}: ${shape(lines)}`).toBeTruthy();
                }
            }
        }
    });

    it("puts the role on the bottom line with Shell when the model button needs a line of its own", () => {
        expect(shape(bestLines(itemsOf(SHORT), 190, GAP))).toBe("auth|stats+ctx / runtime| / seat|hostShell");
    });

    it("keeps the model button on Shell's line where the two fit one", () => {
        for (let available = 400; available <= 900; available++) {
            const bottom = keys(bestLines(itemsOf(SHORT), available, GAP).at(-1)!);
            expect(bottom, `at ${available}`).toContain("runtime");
        }
    });

    it("has nothing to say of no items", () => {
        expect(bestLines([], 300, GAP)).toEqual([]);
    });
});

describe("lineCost", () => {
    const cost = (widths: Record<string, number>, available: number) => lineCost(itemsOf(widths), available, GAP);

    it("is the fewest lines when nothing is wider than the strip and each pair can stay together", () => {
        expect(cost(SHORT, 900)).toBe(1);
        expect(cost(SHORT, 284)).toBe(fewestLines(itemsOf(SHORT), 284));
    });

    it("adds half a line for an item wider than the strip, by how far it overruns", () => {
        expect(cost({ hostShell: 300 }, 200)).toBe(1.25);
    });

    it("adds a quarter line where the model button and Shell fit one line but that would take a line more", () => {
        // At 200: together they are 140, and two items of 100 can't share the other line; apart, each takes one.
        expect(cost({ runtime: 94, hostShell: 40, auth: 100, ctx: 100 }, 200)).toBe(2.25);
        expect(cost({ runtime: 94, hostShell: 40, auth: 100, ctx: 94 }, 200)).toBe(2);
    });

    it("counts the two pairs together: each fitting in the lines there are is not enough", () => {
        // Either pair alone leaves two lines; both at once take three.
        expect(cost({ runtime: 90, hostShell: 40, auth: 100, stats: 50, ctx: 90 }, 200)).toBe(2.25);
    });
});

/** A strip at one width, fed one set of widths after another. */
function strip(available: number) {
    let state: LinesState | undefined;
    let now = 0;
    return {
        step(widths: Record<string, number>, extra: Partial<LinesInput> = {}, after = 100) {
            now += after;
            const out = nextLines(state, { items: itemsOf(widths), available, gap: GAP, conditions: "c", now, ...extra });
            state = out.state;
            return { lines: state.lines, recheckIn: out.recheckIn };
        },
    };
}

describe("nextLines", () => {
    it("adds no line for a changed width while the same items can be rearranged in the lines there are", () => {
        for (let available = 200; available <= 900; available += 1) {
            const s = strip(available);
            let shown = s.step(SHORT).lines;
            // Widths that change while the pane's does not (another reading, another account name).
            for (const [stats, ctx] of [[80, 88], [72, 96], [88, 96], [72, 88], [80, 104], [72, 88]]) {
                const widths = { ...SHORT, stats, ctx };
                const next = s.step(widths).lines;
                const fewest = fewestLines(itemsOf(widths), available);
                expect(next.length, `at ${available}, ${stats}/${ctx}: ${shape(next)}`).toBeLessThanOrEqual(Math.max(shown.length, fewest));
                expect(linesFit(next, itemsOf(widths), available, GAP)).toBe(true);
                shown = next;
            }
        }
    });

    it("leaves the lines as they are while they still hold their items", () => {
        const s = strip(284);
        const first = s.step(SHORT).lines;
        expect(s.step({ ...SHORT, ctx: 96, stats: 80 }).lines).toBe(first);
    });

    // At 296 px a long account name fits beside nothing (three lines); cut to 40 px it joins the reading and Shell.
    const needsThree = { runtime: 280, auth: 220, ctx: 100, hostShell: 90 };
    const fitsTwo = { ...needsThree, auth: 40 };

    it("goes back to fewer lines by itself once they have fitted with room to spare for a while", () => {
        const s = strip(284 + SPARE_PX);
        expect(s.step(needsThree).lines).toHaveLength(3);
        const waiting = s.step(fitsTwo);
        expect(waiting.lines).toHaveLength(3);
        expect(waiting.recheckIn).toBe(DWELL_MS);
        expect(s.step(fitsTwo, {}, DWELL_MS - 1).lines).toHaveLength(3);
        expect(s.step(fitsTwo, {}, 1).lines).toHaveLength(2);
    });

    it("does not flick back and forth while the figures cross a boundary", () => {
        const s = strip(284);
        let changes = 0;
        let shown = s.step(SHORT).lines.length;
        for (let i = 0; i < 40; i++) {
            const n = s.step(i % 2 ? SHORT : { ...SHORT, stats: 120, ctx: 160 }, {}, 1000).lines.length;
            if (n !== shown) changes++;
            shown = n;
        }
        expect(changes).toBeLessThanOrEqual(1);
    });

    it("starts the wait again when the room goes away", () => {
        const s = strip(284 + SPARE_PX);
        s.step(needsThree);
        s.step(fitsTwo);
        s.step(needsThree, {}, DWELL_MS - 500);
        expect(s.step(fitsTwo, {}, 1000).lines).toHaveLength(3);
    });

    it("does not wait once the turn has ended", () => {
        const s = strip(284 + SPARE_PX);
        s.step(needsThree);
        expect(s.step(fitsTwo, { turnEnded: true }).lines).toHaveLength(2);
    });

    it("moves nothing while the strip is held, and catches up when it is let go", () => {
        const s = strip(284 + SPARE_PX);
        const first = s.step(needsThree).lines;
        expect(s.step(fitsTwo, { held: true, turnEnded: true }).lines).toBe(first);
        const grown = { ...needsThree, ctx: 200 };
        expect(s.step(grown, { held: true }).lines).toBe(first);
        expect(linesFit(s.step(grown).lines, itemsOf(grown), 284 + SPARE_PX, GAP)).toBe(true);
    });

    it("chooses afresh when the width or the set of items changes, held or not", () => {
        const s = strip(284 + SPARE_PX);
        s.step(needsThree);
        expect(s.step(fitsTwo, { conditions: "d", held: true }).lines).toHaveLength(2);
    });
});
