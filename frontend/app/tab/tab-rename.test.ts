// @vitest-environment jsdom
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { describe, expect, it, vi } from "vitest";

const host = vi.hoisted(() => ({ reclaim: vi.fn(() => Promise.resolve()) }));
vi.mock("@/app/store/global", () => ({ getApi: () => ({ reclaimWindowFocus: host.reclaim }) }));
vi.mock("@/app/store/services", () => ({ ObjectService: { UpdateTabName: vi.fn(() => Promise.resolve()) } }));

import { cleanTabName, commitTabRename, TAB_NAME_MAX, takeKeysForRename } from "./tab-rename";

describe("cleanTabName", () => {
    it("trims, cuts at the limit by characters, and keeps the current name when nothing is left", () => {
        expect(cleanTabName("  Release  ", "Tab 1")).toBe("Release");
        expect(cleanTabName("   ", "Tab 1")).toBe("Tab 1");
        expect(Array.from(cleanTabName("x".repeat(TAB_NAME_MAX + 20), "Tab 1"))).toHaveLength(TAB_NAME_MAX);
        const emoji = "🙂".repeat(TAB_NAME_MAX + 1);
        expect(Array.from(cleanTabName(emoji, "Tab 1"))).toHaveLength(TAB_NAME_MAX);
    });
});

describe("commitTabRename", () => {
    it("saves a new name once and returns it", async () => {
        const save = vi.fn(() => Promise.resolve());
        expect(await commitTabRename("t1", " Build ", "Tab 1", { save })).toBe("Build");
        expect(save).toHaveBeenCalledExactlyOnceWith("t1", "Build");
    });

    it("saves nothing for the same name or an emptied one", async () => {
        const save = vi.fn(() => Promise.resolve());
        expect(await commitTabRename("t1", "Tab 1", "Tab 1", { save })).toBe("Tab 1");
        expect(await commitTabRename("t1", "  ", "Tab 1", { save })).toBe("Tab 1");
        expect(save).not.toHaveBeenCalled();
    });
});

describe("takeKeysForRename", () => {
    it("asks the host for this window's keyboard", async () => {
        host.reclaim.mockClear();
        await takeKeysForRename();
        expect(host.reclaim).toHaveBeenCalledExactlyOnceWith("main");
    });

    it("never throws, whatever the host says", async () => {
        host.reclaim.mockRejectedValueOnce(new Error("busy"));
        await expect(takeKeysForRename()).resolves.toBeUndefined();
    });
});
