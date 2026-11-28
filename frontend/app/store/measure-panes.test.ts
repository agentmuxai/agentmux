// @vitest-environment jsdom
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** The window's answer to `measurepanes`: how big each pane is drawn, and none for one it does not draw. */

import { describe, expect, it, vi } from "vitest";

import { liveSizeOf, measurePanes } from "./measure-panes";

describe("measurePanes", () => {
    it("answers each pane with its drawn size and leaves out a pane that is not drawn", async () => {
        const answer = vi.fn().mockResolvedValue(undefined);
        const drawn: Record<string, { width: number; height: number }> = {
            a: { width: 812.5, height: 600 },
            flat: { width: 400, height: 0 },
        };

        await measurePanes({ request_id: "r1", block_ids: ["a", "gone", "flat"] }, { sizeOf: (id) => drawn[id] ?? null, answer });

        expect(answer).toHaveBeenCalledTimes(1);
        expect(answer).toHaveBeenCalledWith({
            request_id: "r1",
            sizes: [{ block_id: "a", width: 812.5, height: 600 }, { block_id: "gone" }, { block_id: "flat" }],
        });
    });
});

describe("liveSizeOf", () => {
    it("reads the frame that carries the block id, and null when the page has none", () => {
        document.body.innerHTML = '<div data-blockid="b-1"></div>';
        const frame = document.querySelector("[data-blockid]") as HTMLElement;
        frame.getBoundingClientRect = () => ({ width: 321, height: 123 }) as DOMRect;
        frame.checkVisibility = () => true;

        expect(liveSizeOf("b-1")).toEqual({ width: 321, height: 123 });
        expect(liveSizeOf("b-2")).toBeNull();
    });

    it("answers null for a frame the window keeps laid out but hides (an inactive keep-alive tab)", () => {
        document.body.innerHTML = '<div data-blockid="b-1"></div>';
        const frame = document.querySelector("[data-blockid]") as HTMLElement;
        frame.getBoundingClientRect = () => ({ width: 321, height: 123 }) as DOMRect;
        frame.checkVisibility = () => false;

        expect(liveSizeOf("b-1")).toBeNull();
    });
});
