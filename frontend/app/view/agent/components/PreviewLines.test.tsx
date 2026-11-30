// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { cleanup, render, waitFor } from "@solidjs/testing-library";
import { createSignal } from "solid-js";
import { afterEach, describe, expect, it, vi } from "vitest";
import { codeDoc, outputDoc } from "../preview-text/docs";
import { PreviewLines } from "./PreviewLines";

// Shiki's wasm engine does not load under jsdom: stand in one coloured run per word, resolved a microtask later.
vi.mock("../preview-text/highlight", () => ({
    highlightDoc: async (doc: { lines: { text: string }[] }) =>
        doc.lines.map((l) =>
            l.text.split(" ").map((w, i) => ({
                content: i ? " " + w : w,
                vars: { "--shiki-dark": "#" + (w.length % 10) + "00", "--shiki-light": "#" + (w.length % 10) + "11" },
            }))
        ),
}));

afterEach(() => cleanup());

describe("PreviewLines", () => {
    it("says where the character cap cut, on the cut side", () => {
        const huge = "x".repeat(1_000_100);
        const tail = render(() => <PreviewLines doc={outputDoc(huge, { from: "tail" })} />).container;
        const head = render(() => <PreviewLines doc={codeDoc(huge, { path: "a.min.js" })} />).container;
        const markerFirst = (c: HTMLElement) =>
            c.querySelector(".agent-preview")!.firstElementChild!.classList.contains("agent-preview-truncated");
        expect(tail.querySelector(".agent-preview-truncated")!.textContent).toContain("earlier text cut");
        expect(markerFirst(tail)).toBe(true);
        expect(head.querySelector(".agent-preview-truncated")!.textContent).toContain("text cut here");
        expect(markerFirst(head)).toBe(false);
    });

    it("shows no cut marker when nothing was cut", () => {
        const { container } = render(() => <PreviewLines doc={outputDoc("short", { from: "tail" })} />);
        expect(container.querySelector(".agent-preview-truncated")).toBeNull();
    });

    it("keeps the gutter and diff marker out of the text", () => {
        const { container } = render(() => (
            <PreviewLines doc={codeDoc("     7\tconst a = 1;", { path: "a.ts", gutter: true })} />
        ));
        expect(container.querySelector(".agent-preview-gutter")!.textContent).toBe("7");
        expect(container.querySelector(".agent-preview-text")!.textContent).toBe("const a = 1;");
    });

    describe("a growing highlighted preview", () => {
        const lines = ["const a = 1;", "const b = a + 2;", "export { a, b };"];
        const spans = (c: HTMLElement) => Array.from(c.querySelectorAll<HTMLElement>(".agent-preview-text"));
        const textOf = (c: HTMLElement) => spans(c).map((e) => e.textContent).join("\n");
        const mount = (text: string) => {
            const [doc, setDoc] = createSignal(codeDoc(text, { path: "a.ts" }));
            const { container } = render(() => <PreviewLines doc={doc()} />);
            return { container, setText: (t: string) => setDoc(codeDoc(t, { path: "a.ts" })) };
        };

        it("keeps the spans of lines that did not change when a line is appended", async () => {
            const { container, setText } = mount(lines.slice(0, 2).join("\n"));
            await waitFor(() => expect(container.querySelectorAll(".sh-tok").length).toBeGreaterThan(4));
            const before = Array.from(container.querySelectorAll(".sh-tok"));
            setText(lines.join("\n"));
            // At once, before the new highlight resolves: no drop to plain text, the same elements.
            expect(Array.from(container.querySelectorAll(".sh-tok")).slice(0, before.length)).toEqual(before);
            await waitFor(() => expect(textOf(container)).toBe(lines.join("\n")));
            await waitFor(() => expect(container.querySelectorAll(".sh-tok").length).toBeGreaterThan(before.length));
            // Still the very same elements for the first two lines once the new highlight is in.
            expect(Array.from(container.querySelectorAll(".sh-tok")).slice(0, before.length)).toEqual(before);
            expect(textOf(container)).toBe(lines.join("\n"));
        });

        it("repaints lines that shift when the head is trimmed, with the right text", async () => {
            const { container, setText } = mount(lines.join("\n"));
            await waitFor(() => expect(container.querySelectorAll(".sh-tok").length).toBeGreaterThan(6));
            setText(lines.slice(1).concat("let z = 3;").join("\n"));
            await waitFor(() => expect(textOf(container)).toBe(lines.slice(1).concat("let z = 3;").join("\n")));
            await waitFor(() => {
                const rows = spans(container);
                expect(rows.every((r) => r.querySelector(".sh-tok"))).toBe(true);
            });
        });
    });
});
