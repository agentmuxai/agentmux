// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Figures that change while they are on screen, in a row that lays itself out by width (the composer strip). Each
 * holds the room of the widest text it can show, so a digit more or less moves nothing beside it.
 */

import type { JSX } from "solid-js";

import { formatCompactNumber } from "@/util/format-count";

/** The most characters each figure shows: "99.9%" and "1600%", "999M" and "1.2G", "999k" and "1.0m", "59 s" and "10:00". */
export const FIGURE_CH = { cpu: 5, mem: 4, tokens: 4, time: 5 } as const;

/** Right-aligned in `ch` characters. The strip's font is monospace, where every character is 1ch. */
const figureStyle = (ch: number): JSX.CSSProperties => ({
    display: "inline-block",
    "min-width": `${ch}ch`,
    "text-align": "right",
});

/** The box of one figure: its room, and that room in characters for `onlyFiguresChanged` to read. */
export const figureBox = (ch: number) => ({ style: figureStyle(ch), "data-figure": ch });

/**
 * Whether every change was to the text of a figure box, no longer than its room before or after: nothing moved.
 * Reads no layout. `records` need the old text (`characterDataOldValue`).
 */
export function onlyFiguresChanged(records: MutationRecord[]): boolean {
    return records.every((record) => {
        const at = record.target instanceof Element ? record.target : record.target.parentElement;
        const box = at?.closest<HTMLElement>("[data-figure]");
        if (!box) return false;
        const room = Number(box.dataset.figure);
        const was = record.type === "characterData" ? (record.oldValue ?? "") : Array.from(record.removedNodes, (n) => n.textContent).join("");
        return was.length <= room && (box.textContent?.length ?? 0) <= room;
    });
}

/** `formatCompactNumber` in at most four characters: it writes "10.0k" and "1000k" where a count rounds up a step. */
export function formatTokenFigure(tokens: number): string {
    return formatCompactNumber(tokens)
        .replace(/^10\.0/, "10")
        .replace(/^1000k$/, "1.0m")
        .replace(/^1000m$/, "1.0b");
}

/** Processor use: a decimal below 100%, none from there ("9.9%", "99.9%", "100%", "1600%"). */
export function formatCpu(percent: number): string {
    return percent < 99.95 ? `${percent.toFixed(1)}%` : `${Math.round(percent)}%`;
}
