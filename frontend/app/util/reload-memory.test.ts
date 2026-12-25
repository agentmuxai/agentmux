// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// @vitest-environment jsdom

import { afterEach, describe, expect, it, vi } from "vitest";

import { RELOAD_MEMORY_MS, recallFromReload, rememberOverReload, saveReloadMemory } from "./reload-memory";

describe("reload memory", () => {
    afterEach(() => {
        sessionStorage.clear();
        vi.useRealTimers();
    });

    it("keeps what was shown as the page goes away, and only for a few seconds", () => {
        vi.useFakeTimers({ toFake: ["Date"] });
        vi.setSystemTime(1_000_000);
        const forget = rememberOverReload("a", () => ({ n: 1 }));
        expect(recallFromReload("a")).toBeUndefined();
        window.dispatchEvent(new Event("pagehide"));
        expect(recallFromReload("a")).toEqual({ n: 1 });
        vi.setSystemTime(1_000_000 + RELOAD_MEMORY_MS + 1);
        expect(recallFromReload("a")).toBeUndefined();
        forget();
    });

    it("keeps nothing for a value that is not there, and nothing for a reader that has gone", () => {
        let value: number | null = 2;
        const forget = rememberOverReload("b", () => value);
        saveReloadMemory();
        expect(recallFromReload("b")).toBe(2);
        value = null;
        saveReloadMemory();
        expect(recallFromReload("b")).toBeUndefined();
        value = 3;
        forget();
        saveReloadMemory();
        expect(recallFromReload("b")).toBeUndefined();
    });

    it("reads a damaged entry as nothing", () => {
        sessionStorage.setItem("reload-memory:c", "{not json");
        expect(recallFromReload("c")).toBeUndefined();
    });
});
