// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { afterEach, describe, expect, it, vi } from "vitest";

import { giveWords, takeWords } from "./words-for-pane";

describe("words for a pane", () => {
    afterEach(() => vi.useRealTimers());

    it("are taken once, however often they are asked for", async () => {
        const given = giveWords("b1", "hello");
        expect(takeWords("b1")).toEqual({ text: "hello", signIn: false });
        expect(takeWords("b1")).toBeUndefined();
        await expect(given).resolves.toBe(true);
    });

    it("are reported as not delivered, and withdrawn, when no pane takes them", async () => {
        vi.useFakeTimers();
        const given = giveWords("b2", "hello");
        await vi.advanceTimersByTimeAsync(60_000);
        await expect(given).resolves.toBe(false);
        expect(takeWords("b2")).toBeUndefined();
    });
});
