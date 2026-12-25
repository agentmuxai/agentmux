// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The composer strip's lines: which item is on which line, and on which side. Pure functions, no DOM; the strip
 * (AgentComposerStrip.tsx) measures the items and moves them where this says.
 *
 * A strip has at most six items, so every split of them into lines is tried. A line holds the items whose widths
 * and gaps fit it; an item wider than the strip has a line to itself. Of the splits, the best is, in this order:
 *  1. the fewest lines;
 *  2. when the strip is already showing lines at this width, the fewest items that change line;
 *  3. the model button on Shell's line, where the two fit one line;
 *  4. the CPU and memory readout on the context reading's line;
 *  5. the least uneven empty space (the sum of each line's empty width squared), so no line is left near-empty
 *     beside a full one.
 * Shell's line is the bottom one, with Shell outermost right. The model button's line, if it is another, is the
 * one above it.
 *
 * `nextLines` says when what is shown changes. A number gaining a character must not add a line while the same
 * items can be rearranged in the lines there are, and a line that is no longer needed goes by itself, but only
 * once the smaller layout has fitted with room to spare for a while, or the turn ends.
 */

export interface LineItem {
    key: string;
    width: number;
}

/** One line: the keys on its left and on its right, each in the order they are drawn. */
export interface StripLine {
    left: string[];
    right: string[];
}

const SHELL = "hostShell";
/** The order within a line, and the side each item leans to. Shell is last: outermost right. */
const RANK = ["runtime", "auth", "seat", "stats", "ctx", SHELL];
const LEANS_RIGHT: ReadonlySet<string> = new Set(["stats", "ctx", SHELL]);
/** Top to bottom for the lines above Shell's, by their first item; the model button's line is the lowest of them. */
const UPWARD = ["auth", "stats", "ctx", "seat", "runtime"];

/** A smaller layout takes over only when it fits with this much to spare on each line... */
export const SPARE_PX = 12;
/** ...for this long, unless the turn ends first. */
export const DWELL_MS = 4000;

/** Half a pixel of slack: widths are rounded up to whole or 8 px steps, the strip's is not. */
const SLACK_PX = 0.5;

type Widths = ReadonlyMap<string, number>;

const lineWidth = (keys: readonly string[], widths: Widths, gap: number): number =>
    keys.reduce((sum, k) => sum + (widths.get(k) ?? 0), 0) + Math.max(0, keys.length - 1) * gap;

const keysOf = (line: StripLine): string[] => [...line.left, ...line.right];

/** Whether every line still holds its items at these widths. */
export function linesFit(lines: StripLine[], items: LineItem[], available: number, gap: number): boolean {
    const widths = new Map(items.map((i) => [i.key, i.width]));
    return lines.every((line) => {
        const keys = keysOf(line);
        return keys.length < 2 || lineWidth(keys, widths, gap) <= available + SLACK_PX;
    });
}

/** Every split of `keys` into lines that fit; the first key's line is first. */
function eachSplit(keys: string[], widths: Widths, available: number, gap: number, visit: (split: string[][]) => void): void {
    const split: string[][] = [];
    const place = (i: number): void => {
        if (i === keys.length) return visit(split);
        for (const line of split) {
            if (lineWidth([...line, keys[i]], widths, gap) > available + SLACK_PX) continue;
            line.push(keys[i]);
            place(i + 1);
            line.pop();
        }
        split.push([keys[i]]);
        place(i + 1);
        split.pop();
    };
    place(0);
}

const apart = (split: string[][], a: string, b: string): boolean => {
    const line = split.find((l) => l.includes(a));
    return line !== undefined && !line.includes(b) && split.some((l) => l.includes(b));
};

/** The split's lines from the top down, Shell's last. */
function topDown(split: string[][]): string[][] {
    const bottom = split.find((l) => l.includes(SHELL));
    const order = (line: string[]): number =>
        line.includes("runtime") ? UPWARD.length : Math.min(...line.map((k) => UPWARD.indexOf(k)));
    const above = split.filter((l) => l !== bottom).sort((a, b) => order(a) - order(b));
    return bottom ? [...above, bottom] : above;
}

/** Lines counted from the bottom, so a line added on top moves nothing below it. */
function depths(lines: string[][]): Map<string, number> {
    return new Map(lines.flatMap((line, i) => line.map((k) => [k, lines.length - 1 - i] as const)));
}

/** Each line's items on their sides; a line of two or more has something on both. */
function sided(keys: string[]): StripLine {
    const sorted = [...keys].sort((a, b) => RANK.indexOf(a) - RANK.indexOf(b));
    const left = sorted.filter((k) => !LEANS_RIGHT.has(k));
    const right = sorted.filter((k) => LEANS_RIGHT.has(k));
    if (keys.length > 1 && right.length === 0) right.push(left.pop()!);
    if (keys.length > 1 && left.length === 0) left.push(right.shift()!);
    return { left, right };
}

const lessThan = (a: number[], b: number[]): boolean => {
    const i = a.findIndex((v, j) => v !== b[j]);
    return i >= 0 && a[i] < b[i];
};

/** The best lines for these items (see the top of this file); `shown` asks for the closest of the fewest. */
export function bestLines(items: LineItem[], available: number, gap: number, shown?: StripLine[]): StripLine[] {
    if (items.length === 0) return [];
    const widths = new Map(items.map((i) => [i.key, i.width]));
    const was = shown && depths(shown.map(keysOf));
    const anchorsFit = lineWidth(["runtime", SHELL], widths, gap) <= available + SLACK_PX;
    let best: string[][] = [];
    let bestCost: number[] = [Infinity];
    eachSplit(items.map((i) => i.key), widths, available, gap, (split) => {
        if (split.length > bestCost[0]) return;
        const lines = topDown(split);
        const now = was && depths(lines);
        const cost = [
            split.length,
            now ? items.filter((i) => was.get(i.key) !== now.get(i.key)).length : 0,
            anchorsFit && apart(split, "runtime", SHELL) ? 1 : 0,
            apart(split, "stats", "ctx") ? 1 : 0,
            split.reduce((sum, l) => sum + Math.max(0, available - lineWidth(l, widths, gap)) ** 2, 0),
        ];
        if (!lessThan(cost, bestCost)) return;
        best = lines.map((l) => [...l]);
        bestCost = cost;
    });
    return best.map(sided);
}

/** What is shown, and what it was chosen under. */
export interface LinesState {
    lines: StripLine[];
    /** The width, gap, font, zoom and set of items: a change of any is a fresh choice. */
    conditions: string;
    /** Since when a smaller layout has fitted with room to spare. */
    spareSince?: number;
}

export interface LinesInput {
    items: LineItem[];
    available: number;
    gap: number;
    conditions: string;
    now: number;
    /** Take the best layout as it comes: the strip is still measuring after a change of conditions. */
    settling?: boolean;
    /** The pointer is on the strip, or one of its menus is open: nothing moves. */
    held?: boolean;
    /** A turn has just ended: the numbers have stopped, so a smaller layout needs no wait. */
    turnEnded?: boolean;
}

/** The lines to show now; `recheckIn` asks to be called again, with nothing having changed, after that long. */
export function nextLines(prev: LinesState | undefined, input: LinesInput): { state: LinesState; recheckIn?: number } {
    const { items, available, gap, conditions, now } = input;
    if (!prev || prev.conditions !== conditions || input.settling) {
        return { state: { lines: bestLines(items, available, gap), conditions } };
    }
    const kept = { lines: prev.lines, conditions };
    if (input.held) return { state: kept };
    const best = bestLines(items, available, gap, prev.lines);
    // What is shown no longer holds its items: rearrange, adding a line only if no split of them does without.
    if (!linesFit(prev.lines, items, available, gap)) return { state: { lines: best, conditions } };
    if (best.length >= prev.lines.length) return { state: kept };
    if (input.turnEnded) return { state: { lines: best, conditions } };
    const roomy = bestLines(items, available - SPARE_PX, gap, prev.lines);
    if (roomy.length > best.length) return { state: kept };
    const since = prev.spareSince ?? now;
    if (now - since >= DWELL_MS) return { state: { lines: roomy, conditions } };
    return { state: { ...kept, spareSince: since }, recheckIn: DWELL_MS - (now - since) };
}

/** `lines` with the items the stylesheet hides (0 px) on the bottom line, each on its side, so they are measured again. */
export function withHidden(lines: StripLine[], hidden: string[]): StripLine[] {
    if (hidden.length === 0) return lines;
    const bottom = lines.at(-1) ?? { left: [], right: [] };
    return [
        ...lines.slice(0, -1),
        { left: [...bottom.left, ...hidden.filter((k) => !LEANS_RIGHT.has(k))], right: [...hidden.filter((k) => LEANS_RIGHT.has(k)), ...bottom.right] },
    ];
}

/** The fewest lines these widths take. */
function fewestLines(widths: number[], available: number, gap: number): number {
    const used: number[] = [];
    let fewest = widths.length;
    const place = (i: number): void => {
        if (used.length >= fewest) return;
        if (i === widths.length) {
            fewest = used.length;
            return;
        }
        for (let j = 0; j < used.length; j++) {
            if (used[j] + gap + widths[i] > available + SLACK_PX) continue;
            used[j] += gap + widths[i];
            place(i + 1);
            used[j] -= gap + widths[i];
        }
        used.push(widths[i]);
        place(i + 1);
        used.pop();
    };
    place(0);
    return fewest;
}

/** Two items that belong on one line, where they fit one. */
const PAIRS: readonly (readonly string[])[] = [["runtime", SHELL], ["stats", "ctx"]];

/**
 * What these widths cost, to choose the short forms by: the fewest lines, plus
 *  - half a line for each item wider than the strip, by how much of the strip it overruns (the line count does not
 *    change when such an item goes short);
 *  - a quarter line for each pair (the model button and Shell, the readout and the context reading) that fits one
 *    line but can't be kept there, both pairs counted together, without a line more, so the others shorten.
 */
export function lineCost(items: LineItem[], available: number, gap: number): number {
    const fewestOf = (widths: number[]) => fewestLines(widths.sort((a, b) => b - a), available, gap);
    const fewest = fewestOf(items.map((i) => i.width));
    const overrun = items.reduce((sum, i) => sum + (available > 0 ? Math.min(1, Math.max(0, i.width - available) / available) : 0), 0);
    const joined = (pair: readonly string[]) =>
        items.filter((i) => pair.includes(i.key)).reduce((sum, i) => sum + i.width, gap);
    const fitting = PAIRS.filter(
        (pair) => pair.every((k) => items.some((i) => i.key === k)) && joined(pair) <= available + SLACK_PX
    );
    // Whether these pairs can all be on a line each without a line more.
    const keeps = (pairs: typeof fitting) => {
        const rest = items.filter((i) => !pairs.some((p) => p.includes(i.key)));
        return fewestOf([...pairs.map(joined), ...rest.map((i) => i.width)]) === fewest;
    };
    const kept = keeps(fitting) ? fitting.length : fitting.some((pair) => keeps([pair])) ? 1 : 0;
    return fewest + overrun / 2 + (fitting.length - kept) / 4;
}
