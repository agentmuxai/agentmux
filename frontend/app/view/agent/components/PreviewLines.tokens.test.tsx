// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * What a highlighted preview writes for each streamed flush. Shiki resolves asynchronously, and a flush used to drop
 * the colours (every row drawn as plain text) and then put them back (every row's runs rebuilt), so a streaming code
 * preview rewrote every line twice for each new line it got — `mut childList span.agent-preview-text` was the page's
 * busiest DOM write while panes streamed (the census's 1,750 in a 5 s sample). Only the rows whose text or colours
 * changed may be written, and the colours already on the page stay while the next flush is highlighted.
 *
 * Shiki's engine does not load under jsdom, so `highlightDoc` is a deterministic stand-in that resolves when the test
 * lets it; the real tokenizer is covered by `preview-text/highlight.test.ts` (node).
 */

import { cleanup, render } from "@solidjs/testing-library";
import { createSignal } from "solid-js";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { PreviewDoc } from "../preview-text/types";
import { PreviewLines } from "./PreviewLines";

const { pending } = vi.hoisted(() => ({ pending: [] as Array<() => void> }));

vi.mock("../preview-text/highlight", async (importOriginal) => {
    const real = await importOriginal<typeof import("../preview-text/highlight")>();
    return {
        ...real,
        // One run per line, carrying the line's text: a changed line gets new runs, an unchanged line the same ones.
        highlightDoc: (doc: PreviewDoc) =>
            new Promise((resolve) => {
                const runs = doc.lines.map((line) => [{ content: line.text, vars: { "--shiki-dark": "#111" } }]);
                pending.push(() => resolve(runs));
            }),
    };
});

afterEach(() => {
    cleanup();
    pending.length = 0;
});

const code = (lines: string[]): PreviewDoc => ({ kind: "code", lang: "ts", lines: lines.map((text) => ({ text })) });
const source = Array.from({ length: 40 }, (_, i) => `const v${i} = ${i}; // row ${i}`);

/** Lets the pending highlight resolve and the page take it. */
async function settle(): Promise<void> {
    pending.shift()?.();
    await new Promise((resolve) => setTimeout(resolve, 0));
}

/** The first node inside each row's text span: a coloured run once highlighted, a text node before that. */
const firstNodes = (container: HTMLElement): (Node | null)[] =>
    [...container.querySelectorAll(".agent-preview-line .agent-preview-text")].map((el) => el.firstChild);

describe("a streamed highlighted preview", () => {
    it("writes only the rows that changed when the stream grows", async () => {
        const [doc, setDoc] = createSignal(code(source));
        const { container } = render(() => <PreviewLines doc={doc()} />);
        await settle();
        expect(container.querySelector(".sh-tok")).not.toBeNull();
        const before = firstNodes(container);
        expect(before.length).toBe(40);

        const mo = new MutationObserver(() => {});
        mo.observe(container, { childList: true, subtree: true, attributes: true, characterData: true });
        setDoc(code([...source, "const v40 = 40;"]));
        await settle();
        const records = mo.takeRecords();
        mo.disconnect();

        // The 40 rows that did not change keep the exact run nodes they had, and nothing about them is rewritten.
        const after = firstNodes(container).slice(0, 40);
        for (let i = 0; i < 40; i++) expect(after[i]).toBe(before[i]);
        const touched = records.filter((r) => (r.target as Element).closest?.(".agent-preview-line"));
        expect(touched.length).toBeLessThanOrEqual(6);
        expect(container.textContent).toContain("const v40 = 40;");
        // One highlight per flush: the effect writes its own signal, and must not start a second one for that write.
        expect(pending).toHaveLength(0);
    });

    it("keeps the runs on the page while the next flush is highlighted", async () => {
        const [doc, setDoc] = createSignal(code(source));
        const { container } = render(() => <PreviewLines doc={doc()} />);
        await settle();
        const before = firstNodes(container);

        // Synchronously after the flush: the next highlight has not resolved, and the page must not have dropped the
        // colours or rebuilt the rows that did not change.
        setDoc(code([...source, "const v40 = 40;"]));
        expect(container.querySelector(".sh-tok")).not.toBeNull();
        const now = firstNodes(container);
        for (let i = 0; i < 40; i++) expect(now[i]).toBe(before[i]);
        await settle();
    });

    it("shows a line that grew in the flush that brought it", async () => {
        const [doc, setDoc] = createSignal(code(source));
        const { container } = render(() => <PreviewLines doc={doc()} />);
        await settle();

        setDoc(code([...source.slice(0, 39), "const v39 = 39; // grown"]));
        const rows = [...container.querySelectorAll(".agent-preview-line")];
        // The row that changed is plain at once (the new text is on screen in this frame); the rows that did not
        // change keep their runs.
        expect(rows[39].textContent).toContain("// grown");
        expect(rows[39].querySelector(".sh-tok")).toBeNull();
        expect(rows[0].querySelector(".sh-tok")).not.toBeNull();

        await settle();
        expect(rows[39].querySelector(".sh-tok")).not.toBeNull();
    });
});
