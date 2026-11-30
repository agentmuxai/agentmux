// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { cleanup, render } from "@solidjs/testing-library";
import { afterEach, describe, expect, it, vi } from "vitest";
import { codeDoc, outputDoc } from "../preview-text/docs";
import { PreviewLines } from "./PreviewLines";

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
});


describe("PreviewLines colours", () => {
    it("arrive a slice of lines at a time, the text unchanged, and end on every line coloured", async () => {
        const rafs: FrameRequestCallback[] = [];
        vi.stubGlobal("requestAnimationFrame", (cb: FrameRequestCallback) => void rafs.push(cb));
        const lines = Array.from({ length: 120 }, (_, i) => `const v${i} = ${i};`);
        const tokens = lines.map((l) => Array.from({ length: 10 }, (_, k) => ({ content: k === 0 ? l : "" })));
        const mocked = await import("../preview-text/highlight");
        vi.spyOn(mocked, "highlightDoc").mockResolvedValue(tokens);
        const { container } = render(() => <PreviewLines doc={codeDoc(lines.join("\n"), { path: "a.ts" })} />);
        await Promise.resolve();
        await Promise.resolve();
        const textBefore = container.querySelector(".agent-preview-lines")!.textContent;
        const coloured = () => container.querySelectorAll(".agent-preview-line .sh-tok").length;
        const first = coloured();
        expect(first).toBeGreaterThan(0);
        expect(first).toBeLessThan(1200);
        while (rafs.length > 0) rafs.splice(0).forEach((cb) => cb(0));
        expect(coloured()).toBe(1200);
        expect(container.querySelector(".agent-preview-lines")!.textContent).toBe(textBefore);
        vi.unstubAllGlobals();
        vi.restoreAllMocks();
    });
});
