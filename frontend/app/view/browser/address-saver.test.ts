// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { createAddressSaver } from "./address-saver";

describe("createAddressSaver", () => {
    beforeEach(() => vi.useFakeTimers());
    afterEach(() => vi.useRealTimers());

    it("saves another site at once, and the held address of the last one does not follow it", () => {
        const written: string[] = [];
        const saver = createAddressSaver((url) => Promise.resolve(written.push(url)));
        saver.save("https://a.example/1");
        saver.save("https://a.example/2");
        saver.save("https://a.example/3");
        saver.save("https://b.example/");
        expect(written).toEqual(["https://a.example/1", "https://b.example/"]);
        vi.advanceTimersByTime(5000);
        expect(written).toEqual(["https://a.example/1", "https://b.example/"]);
    });

    it("writes an address again when its write failed", async () => {
        const write = vi.fn((_url: string) => Promise.resolve());
        write.mockImplementationOnce(() => Promise.reject(new Error("srv is reconnecting")));
        const saver = createAddressSaver(write);
        saver.save("https://a.example/1");
        await vi.advanceTimersByTimeAsync(1000);
        saver.save("https://a.example/1");
        expect(write).toHaveBeenCalledTimes(2);
        await vi.advanceTimersByTimeAsync(1000);
        saver.save("https://a.example/1");
        expect(write).toHaveBeenCalledTimes(2);
    });
});
