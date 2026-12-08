// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
// @vitest-environment jsdom

import { describe, expect, it, vi } from "vitest";

import { entryCssHeight } from "./entry-height";

const target = (height: number) => {
    const el = document.createElement("div");
    const read = vi.spyOn(el, "getBoundingClientRect").mockReturnValue({ height } as DOMRect);
    return { el, read };
};

describe("entryCssHeight", () => {
    it("takes the border-box height from the report and reads no layout", () => {
        const { el, read } = target(999);
        const entry = { target: el, borderBoxSize: [{ blockSize: 42.5, inlineSize: 10 }] } as unknown as ResizeObserverEntry;
        expect(entryCssHeight(entry, 0.8)).toBe(42.5);
        expect(read).not.toHaveBeenCalled();
    });

    it("reads the element, unzoomed, when the report carries no box size", () => {
        const { el, read } = target(80);
        expect(entryCssHeight({ target: el } as unknown as ResizeObserverEntry, 0.8)).toBe(100);
        expect(entryCssHeight({ target: el, borderBoxSize: [] } as unknown as ResizeObserverEntry, 0)).toBe(80);
        expect(read).toHaveBeenCalledTimes(2);
    });
});
