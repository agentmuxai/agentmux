// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * What a streamed preview writes to the page for each flush. A running tool's output is drawn again as a whole on every
 * flush; only the lines that changed may be written, never all of them (a pane streaming 1,000 lines wrote about 5,000
 * nodes for every 10 lines it got, in every pane that was streaming, and the page was busy for it).
 */

import { cleanup, render } from "@solidjs/testing-library";
import { createSignal } from "solid-js";
import { afterEach, describe, expect, it } from "vitest";
import type { OutputChunk } from "../preview-text/docs";
import { keepLines, sameLine } from "../preview-text/keep-lines";
import type { PreviewLine } from "../preview-text/types";
import { ChunkPreview } from "./ChunkPreview";

afterEach(() => cleanup());

const word = (i: number): string => (i * 2654435761 >>> 0).toString(36);
const plain = (i: number): string => `${word(i)} step ${i}: compiled module ${i % 7}\n`;
const colour = (i: number): string => `\u001b[32m${word(i)}\u001b[0m step ${i}: compiled\n`;

/** Draws `before` lines, then streams `more` more one chunk at a time; returns the page's writes for those. */
function writesWhileStreaming(line: (i: number) => string, before: number, more: number) {
    const [chunks, setChunks] = createSignal<OutputChunk[]>([]);
    const { container } = render(() => <ChunkPreview chunks={chunks()} />);
    // The lines already there arrive as one chunk (drawing 1,100 flushes one by one is slow for no reason); the ones
    // measured arrive one chunk each.
    const push = (): void => {
        setChunks((c) => [...c, { kind: "stdout", content: line(before + c.length) }]);
    };
    setChunks([{ kind: "stdout", content: Array.from({ length: before }, (_, i) => line(i)).join("") }]);
    const rows = container.querySelectorAll(".agent-preview-line").length;
    const mo = new MutationObserver(() => {});
    mo.observe(container, { childList: true, subtree: true, characterData: true, attributes: true });
    for (let i = 0; i < more; i++) push();
    const records = mo.takeRecords();
    mo.disconnect();
    const touched = new Set<Node>();
    for (const r of records) {
        const row = (r.target as Element).closest?.(".agent-preview-line") ?? (r.target.parentElement?.closest(".agent-preview-line") ?? null);
        if (row) touched.add(row);
    }
    return { rows, records: records.length, rowsTouched: touched.size, text: container.textContent ?? "" };
}

describe("a streamed preview", () => {
    it("writes only the new lines when it grows", () => {
        const w = writesWhileStreaming(plain, 400, 10);
        expect(w.rows).toBe(400);
        expect(w.records).toBeLessThanOrEqual(10 + 2);
        expect(w.text).toContain("step 409:");
    });

    it("writes only the new lines when the lines have colour", () => {
        const w = writesWhileStreaming(colour, 400, 10);
        expect(w.records).toBeLessThanOrEqual(10 + 2);
    });

    it("writes a few rows, not all of them, once the cap is cutting the head", () => {
        const w = writesWhileStreaming(colour, 1100, 10);
        expect(w.rows).toBe(1000);
        // 10 rows added, 10 removed, and the line that was partial at the head.
        expect(w.rowsTouched).toBeLessThanOrEqual(25);
        expect(w.records).toBeLessThanOrEqual(60);
        expect(w.text).toContain("step 1109:");
        expect(w.text).not.toContain("step 99:");
    }, 30_000);

    it("keeps the same row for a line that did not change, and writes the line that grew", () => {
        const [chunks, setChunks] = createSignal<OutputChunk[]>([{ kind: "stdout", content: "first\nsecond " }]);
        const { container } = render(() => <ChunkPreview chunks={chunks()} />);
        const rows = [...container.querySelectorAll(".agent-preview-line")];
        setChunks((c) => [...c, { kind: "stdout", content: "line\nthird\n" }]);
        const after = [...container.querySelectorAll(".agent-preview-line")];
        expect(after.length).toBe(3);
        expect(after[0]).toBe(rows[0]);
        expect(after[1].textContent).toBe("second line");
    });
});

describe("keepLines", () => {
    const line = (text: string, extra: Partial<PreviewLine> = {}): PreviewLine => ({ text, ...extra });

    it("reuses a line that is the same, and only that", () => {
        const prev = [line("a"), line("b"), line("c")];
        const next = [line("a"), line("b"), line("cc")];
        const out = keepLines(prev, next);
        expect(out[0]).toBe(prev[0]);
        expect(out[1]).toBe(prev[1]);
        expect(out[2]).toBe(next[2]);
    });

    it("finds the lines again where the head moved to", () => {
        const prev = [line("a"), line("b"), line("c"), line("d")];
        const next = [line("c"), line("d"), line("e")];
        const out = keepLines(prev, next);
        expect(out[0]).toBe(prev[2]);
        expect(out[1]).toBe(prev[3]);
        expect(out[2]).toBe(next[2]);
    });

    it("never gives back a line that differs, whatever the shift it guessed", () => {
        const prev = [line("x"), line("x"), line("y"), line("x")];
        const next = [line("x"), line("y"), line("z"), line("x")];
        const out = keepLines(prev, next);
        out.forEach((l, i) => expect(sameLine(l, next[i])).toBe(true));
    });

    it("tells colour, stream, number and marker apart", () => {
        const a = line("t", { spans: [{ text: "t", classes: "text-ansi-green" }] });
        expect(sameLine(a, line("t", { spans: [{ text: "t", classes: "text-ansi-red" }] }))).toBe(false);
        expect(sameLine(a, line("t"))).toBe(false);
        expect(sameLine(line("t", { stream: "stderr" }), line("t"))).toBe(false);
        expect(sameLine(line("t", { number: 1 }), line("t", { number: 2 }))).toBe(false);
        expect(sameLine(line("t", { marker: "+" }), line("t", { marker: "-" }))).toBe(false);
        expect(sameLine(a, line("t", { spans: [{ text: "t", classes: "text-ansi-green" }] }))).toBe(true);
    });

    it("returns the next doc itself when there is nothing to keep", () => {
        const next = [line("n")];
        expect(keepLines([line("p")], next)).toBe(next);
        expect(keepLines([], next)).toBe(next);
    });
});
