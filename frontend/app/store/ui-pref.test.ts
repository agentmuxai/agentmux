// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
// @vitest-environment jsdom

import { beforeEach, describe, expect, it, vi } from "vitest";

const setConfig = vi.fn((..._args: unknown[]) => Promise.resolve(undefined));
vi.mock("@/app/store/rpc-api", () => ({ RpcApi: { SetConfigCommand: (...args: unknown[]) => setConfig(...args) } }));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));

import { setFullConfigAtom } from "./config-signals";
import { getSettingPref, resetSettingPrefsForTests, setSettingPref } from "./ui-pref";

const settings = (s: Record<string, unknown> | null) => setFullConfigAtom((s === null ? null : { settings: s }) as never);
const legacyList = () => {
    const raw = localStorage.getItem("old:list");
    return raw === null ? undefined : (JSON.parse(raw) as string[]);
};
const flush = () => new Promise((r) => setTimeout(r, 0));

beforeEach(() => {
    localStorage.clear();
    resetSettingPrefsForTests();
    setConfig.mockClear();
    settings({});
});

describe("a preference kept in settings", () => {
    it("is the setting's value, whatever the browser holds", () => {
        localStorage.setItem("old:list", '["browser"]');
        settings({ "palette:recent": ["setting"] });
        expect(getSettingPref("palette:recent", legacyList)).toEqual(["setting"]);
    });

    it("is undefined when neither settings nor the browser have it", () => {
        expect(getSettingPref("palette:recent", legacyList)).toBeUndefined();
    });

    it("falls back to what an older version kept in the browser, and copies it into settings once settings have loaded", async () => {
        localStorage.setItem("old:list", '["browser"]');
        expect(getSettingPref("palette:recent", legacyList)).toEqual(["browser"]);
        await flush();
        expect(setConfig).toHaveBeenCalledTimes(1);
        expect(setConfig).toHaveBeenCalledWith(expect.anything(), { "palette:recent": ["browser"] });
        // Read again before the setting comes back: no second copy.
        expect(getSettingPref("palette:recent", legacyList)).toEqual(["browser"]);
        await flush();
        expect(setConfig).toHaveBeenCalledTimes(1);
    });

    it("does not copy before settings have loaded: settings may yet hold a value", async () => {
        settings(null);
        localStorage.setItem("old:list", '["browser"]');
        expect(getSettingPref("palette:recent", legacyList)).toEqual(["browser"]);
        await flush();
        expect(setConfig).not.toHaveBeenCalled();
        settings({ "palette:recent": ["setting"] });
        expect(getSettingPref("palette:recent", legacyList)).toEqual(["setting"]);
    });

    it("survives a browser whose storage throws", () => {
        const read = () => {
            throw new Error("denied");
        };
        expect(getSettingPref("palette:recent", read)).toBeUndefined();
    });

    it("shows a value just written at once, before the setting has come back", () => {
        setSettingPref("palette:recent", ["a"]);
        expect(getSettingPref("palette:recent", legacyList)).toEqual(["a"]);
        expect(setConfig).toHaveBeenCalledWith(expect.anything(), { "palette:recent": ["a"] });
    });

    it("lets a change in settings win over a write once it has come back, also another window's", () => {
        setSettingPref("palette:recent", ["mine"]);
        settings({ "palette:recent": ["mine"] });
        expect(getSettingPref("palette:recent", legacyList)).toEqual(["mine"]);
        settings({ "palette:recent": ["theirs"] });
        expect(getSettingPref("palette:recent", legacyList)).toEqual(["theirs"]);
    });

    it("does not bring the old browser value back after a write or a removal", () => {
        localStorage.setItem("old:list", '["browser"]');
        setSettingPref("palette:recent", null);
        expect(getSettingPref("palette:recent", legacyList)).toBeUndefined();
        expect(setConfig).toHaveBeenCalledWith(expect.anything(), { "palette:recent": null });
    });
});
