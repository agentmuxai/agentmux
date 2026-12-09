// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
// @vitest-environment jsdom

import { beforeEach, describe, expect, it, vi } from "vitest";

vi.mock("@/app/store/ui-pref", async () => (await import("@/app/store/ui-pref-test-utils")).fakeUiPref());

import * as prefs from "@/app/store/ui-pref";
const fake = prefs as unknown as ReturnType<typeof import("@/app/store/ui-pref-test-utils").fakeUiPref>;

async function load() {
    return import("./palette-recent");
}

beforeEach(() => {
    localStorage.clear();
    fake.resetSettingPrefsForTests();
});

describe("the recently used commands", () => {
    it("remembers the newest first, a repeat moving to the front once", async () => {
        const r = await load();
        r.rememberCommand("a");
        r.rememberCommand("b");
        r.rememberCommand("a");
        expect(r.recentCommandIds()).toEqual(["a", "b"]);
    });

    it("keeps the last 20", async () => {
        const r = await load();
        for (let i = 0; i < 25; i++) r.rememberCommand(`c${i}`);
        expect(r.recentCommandIds()).toHaveLength(20);
        expect(r.recentCommandIds()[0]).toBe("c24");
        expect(r.recentCommandIds()).not.toContain("c4");
    });

    it("keeps the list in the palette:recent setting, not in the browser", async () => {
        const r = await load();
        r.rememberCommand("x");
        expect(fake.fakeSettings()["palette:recent"]).toEqual(["x"]);
        expect(localStorage.getItem("palette:recent")).toBeNull();
    });

    it("reads what an older version kept in the browser until the setting has a list", async () => {
        localStorage.setItem("palette:recent", '["old1","old2"]');
        const r = await load();
        expect(r.recentCommandIds()).toEqual(["old1", "old2"]);
        r.rememberCommand("new");
        expect(r.recentCommandIds()).toEqual(["new", "old1", "old2"]);
    });

    it("ignores a value that is not a list of ids", async () => {
        const r = await load();
        localStorage.setItem("palette:recent", '{"not":"a list"}');
        expect(r.recentCommandIds()).toEqual([]);
        fake.resetSettingPrefsForTests();
        localStorage.setItem("palette:recent", "not json");
        expect(r.recentCommandIds()).toEqual([]);
        fake.resetSettingPrefsForTests();
        localStorage.setItem("palette:recent", '["ok", 3, null, "fine"]');
        expect(r.recentCommandIds()).toEqual(["ok", "fine"]);
    });

    it("is emptied by Clear Recently Used Commands, which shows only while there is something to clear", async () => {
        const r = await load();
        expect(r.clearRecentEntry.when?.()).toBe(false);
        r.rememberCommand("a");
        expect(r.clearRecentEntry.when?.()).toBe(true);
        await r.clearRecentEntry.execute();
        expect(r.recentCommandIds()).toEqual([]);
        expect(fake.fakeSettings()["palette:recent"]).toEqual([]);
    });

    it("stays empty after a clear even though the browser still holds the old list", async () => {
        localStorage.setItem("palette:recent", '["old"]');
        const r = await load();
        await r.clearRecentEntry.execute();
        expect(r.recentCommandIds()).toEqual([]);
    });
});
