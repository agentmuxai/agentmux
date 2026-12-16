// @vitest-environment jsdom
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * SPEC_INSTANT_THEME_SWITCH_2026_12_10 §4.2, §4.3, §4.6, §4.7: the click writes the CSS theme in its own task and
 * nothing else; the JS theme settles after the paint; only the last of a burst settles and writes; the echo clears the
 * local choice so a later writer wins; a failed write keeps the theme on screen and retries.
 */

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const h = vi.hoisted(() => ({
    /** The callbacks `afterPaint` queued, run by the test as the frames come. */
    paint: [] as Array<() => void>,
    /** The theme of each meta write, in order. */
    writes: [] as string[],
    timing: { applied: 0, settled: 0, cancelled: 0 },
}));

vi.mock("@/perf/instant-path", () => ({
    afterPaint: (cb: () => void) => {
        h.paint.push(cb);
        return () => {};
    },
}));

vi.mock("@/perf/theme-timing", () => ({
    beginThemeClick: () => ({
        applied: () => void h.timing.applied++,
        settleStarted: () => {},
        settled: () => void h.timing.settled++,
        cancel: () => void h.timing.cancelled++,
    }),
}));

vi.mock("./window-identity", async () => {
    const { createSignal } = await import("solid-js");
    const [muxWindow, setMuxWindow] = createSignal<{ meta?: Record<string, unknown> }>({ meta: {} });
    const [windowId] = createSignal("win-1");
    const [activeTabId] = createSignal("tab-1");
    return { muxWindow, windowId, activeTabId, __setMuxWindow: setMuxWindow };
});

vi.mock("./config-signals", async () => {
    const { createSignal } = await import("solid-js");
    const [settingsAtom, setSettings] = createSignal<Record<string, unknown>>({});
    return { settingsAtom, __setSettings: setSettings };
});

vi.mock("./mos", () => ({
    makeORef: (otype: string, oid: string) => `${otype}:${oid}`,
    getObjectValue: () => ({ blockids: ["b1", "b2", "b3"] }),
}));

vi.mock("./services", () => ({
    ObjectService: { UpdateObjectMeta: vi.fn(async () => {}) },
    WindowService: { MarkWindowOpen: vi.fn(async () => 1), InheritWindowAppearance: vi.fn(async () => {}) },
}));

import * as configModule from "./config-signals";
import { ObjectService } from "./services";
import * as identityModule from "./window-identity";
import { __resetWindowThemeForTests, applyTheme, currentWindowTheme, settledWindowTheme, syncWindowTheme } from "./window-appearance";
import { setThemeScopeActive } from "./theme-scope";

type IdentityMock = typeof identityModule & { __setMuxWindow: (w: { meta?: Record<string, unknown> }) => void };
type ConfigMock = typeof configModule & { __setSettings: (s: Record<string, unknown>) => void };

const identity = identityModule as IdentityMock;
const config = configModule as ConfigMock;
const update = ObjectService.UpdateObjectMeta as ReturnType<typeof vi.fn>;
const root = document.documentElement;

const tick = (): Promise<void> => new Promise((resolve) => setTimeout(resolve, 0));
/** Runs the paint callback the click queued, then lets the settle and the write's promises run. */
async function paint(): Promise<void> {
    const cb = h.paint.shift();
    expect(cb, "a queued after-paint step").toBeDefined();
    cb!();
    await tick();
}

beforeEach(() => {
    h.paint.length = 0;
    h.writes.length = 0;
    h.timing = { applied: 0, settled: 0, cancelled: 0 };
    root.removeAttribute("data-theme");
    root.removeAttribute("data-skin");
    root.removeAttribute("data-theme-polarity");
    identity.__setMuxWindow({ meta: {} });
    config.__setSettings({});
    __resetWindowThemeForTests();
    update.mockReset();
    // srv applies the update before the write's promise resolves (mos.ts applies `updates` first).
    update.mockImplementation(async (_ref: string, meta: Record<string, unknown>) => {
        h.writes.push(meta["window:theme"] as string);
        identity.__setMuxWindow({ meta: { "window:theme": meta["window:theme"] } });
    });
});

afterEach(() => {
    vi.useRealTimers();
});

describe("one theme recalc (section 4.8)", () => {
    it("writes the theme on <html> in the click, with no second write at settle", async () => {
        const header = document.createElement("div");
        header.setAttribute("data-theme-scope", "");
        const tab = document.createElement("div");
        tab.setAttribute("data-theme-scope", "");
        document.body.append(header, tab);
        try {
            applyTheme("omarchy-lupine");
            expect(root.getAttribute("data-theme")).toBe("omarchy-lupine");
            expect(header.hasAttribute("data-theme")).toBe(false);
            expect(tab.hasAttribute("data-theme")).toBe(false);
            const set = vi.spyOn(root, "setAttribute");
            const remove = vi.spyOn(root, "removeAttribute");
            await paint();
            expect(root.getAttribute("data-theme")).toBe("omarchy-lupine");
            // The settle runs the JS consumers and the write; it changes no theme attribute on <html>.
            expect(set).not.toHaveBeenCalledWith("data-theme", expect.anything());
            expect(set).not.toHaveBeenCalledWith("data-theme-polarity", expect.anything());
            expect(remove).not.toHaveBeenCalledWith("data-theme");
            expect(remove).not.toHaveBeenCalledWith("data-theme-polarity");
            expect(header.hasAttribute("data-theme")).toBe(false);
            expect(tab.hasAttribute("data-theme")).toBe(false);
            set.mockRestore();
            remove.mockRestore();
        } finally {
            header.remove();
            tab.remove();
        }
    });

    it("a scope activated around a click carries no theme attributes of its own and follows <html>", async () => {
        const first = document.createElement("div");
        const second = document.createElement("div");
        document.body.append(first, second);
        try {
            setThemeScopeActive(first, true);
            applyTheme("omarchy-lupine");
            setThemeScopeActive(first, false);
            setThemeScopeActive(second, true);
            expect(first.hasAttribute("data-theme")).toBe(false);
            expect(second.hasAttribute("data-theme")).toBe(false);
            expect(root.getAttribute("data-theme")).toBe("omarchy-lupine");
            await paint();
            expect(root.getAttribute("data-theme")).toBe("omarchy-lupine");
        } finally {
            first.remove();
            second.remove();
        }
    });

    it("keeps <html>'s polarity in step when a click flips light and dark", async () => {
        const tab = document.createElement("div");
        document.body.append(tab);
        try {
            setThemeScopeActive(tab, true);
            applyTheme("omarchy-white");
            expect(root.getAttribute("data-theme-polarity")).toBe("light");
            expect(tab.hasAttribute("data-theme-polarity")).toBe(false);
            applyTheme("omarchy-nord");
            expect(root.hasAttribute("data-theme-polarity")).toBe(false);
            await paint();
        } finally {
            tab.remove();
        }
    });
});

describe("applyTheme (phase A and phase B)", () => {
    it("writes the CSS theme in the click, settles the JS theme after the paint, then writes it once", async () => {
        applyTheme("omarchy-nord");
        expect(root.getAttribute("data-theme")).toBe("omarchy-nord");
        expect(root.getAttribute("data-skin")).toBe("omarchy");
        expect(root.hasAttribute("data-theme-polarity")).toBe(false);
        expect(currentWindowTheme()).toBe("omarchy-nord");
        expect(settledWindowTheme()).not.toBe("omarchy-nord");
        expect(h.timing.applied).toBe(1);
        expect(h.writes).toEqual([]);
        expect(h.paint).toHaveLength(1);

        await paint();
        expect(settledWindowTheme()).toBe("omarchy-nord");
        expect(h.timing.settled).toBe(1);
        expect(h.writes).toEqual(["omarchy-nord"]);
    });

    it("sets the light polarity attribute for a light theme and removes it for a dark one", async () => {
        applyTheme("omarchy-white");
        expect(root.getAttribute("data-theme-polarity")).toBe("light");
        await paint();
        applyTheme("omarchy-nord");
        expect(root.hasAttribute("data-theme-polarity")).toBe(false);
        await paint();
    });

    it("a window that is not on screen applies phase A and settles on show, not while hidden", async () => {
        const visibility = vi.spyOn(document, "visibilityState", "get").mockReturnValue("hidden");
        try {
            applyTheme("omarchy-lupine");
            expect(root.getAttribute("data-theme")).toBe("omarchy-lupine");
            await paint(); // the frame callback sees the document hidden: phase B is deferred
            expect(settledWindowTheme()).not.toBe("omarchy-lupine");
            expect(h.timing.settled).toBe(0);
            expect(h.writes).toEqual([]);

            visibility.mockReturnValue("visible");
            document.dispatchEvent(new Event("visibilitychange"));
            expect(settledWindowTheme()).toBe("omarchy-lupine");
            expect(h.timing.settled).toBe(1);
            expect(h.writes).toEqual(["omarchy-lupine"]);
        } finally {
            visibility.mockRestore();
        }
    });

    it("writes only the attributes whose value changes", async () => {
        applyTheme("omarchy-nord");
        await paint();
        const set = vi.spyOn(root, "setAttribute");
        const remove = vi.spyOn(root, "removeAttribute");
        applyTheme("omarchy-nord");
        expect(set).not.toHaveBeenCalled();
        expect(remove).not.toHaveBeenCalled();
        set.mockRestore();
        remove.mockRestore();
    });

    it("only the last click of a burst settles and writes; a superseded click is cancelled", async () => {
        applyTheme("omarchy-nord");
        applyTheme("omarchy-white");
        expect(h.paint).toHaveLength(2);

        await paint(); // the first click's frame: superseded
        expect(h.timing.cancelled).toBe(1);
        expect(h.writes).toEqual([]);

        await paint(); // the last click settles and writes once
        expect(h.timing.settled).toBe(1);
        expect(settledWindowTheme()).toBe("omarchy-white");
        expect(h.writes).toEqual(["omarchy-white"]);
    });

    it("the echo clears the local choice, so a later writer of the window's theme wins", async () => {
        identity.__setMuxWindow({ meta: { "window:theme": "omarchy-anduril-bluechip" } });
        applyTheme("omarchy-nord");
        await paint();
        expect(h.writes).toEqual(["omarchy-nord"]);
        expect(currentWindowTheme()).toBe("omarchy-nord");

        identity.__setMuxWindow({ meta: { "window:theme": "omarchy-lupine" } });
        expect(currentWindowTheme()).toBe("omarchy-lupine");
    });

    it("a write queued while another is in flight is written after it, so the last choice is what srv ends with", async () => {
        let release!: () => void;
        const first = new Promise<void>((resolve) => (release = resolve));
        const calls: string[] = [];
        update.mockImplementation(async (_ref: string, meta: Record<string, unknown>) => {
            calls.push(meta["window:theme"] as string);
            if (calls.length === 1) await first;
        });

        applyTheme("omarchy-nord");
        await paint();
        expect(calls).toEqual(["omarchy-nord"]);

        applyTheme("omarchy-white");
        await paint();
        expect(calls).toEqual(["omarchy-nord"]); // queued behind the one in flight

        release();
        await tick();
        expect(calls).toEqual(["omarchy-nord", "omarchy-white"]);
    });

    it("an older click's echo does not drop a newer choice while its write waits behind it", async () => {
        let releaseB!: () => void;
        const bDone = new Promise<void>((resolve) => (releaseB = resolve));
        const calls: string[] = [];
        update.mockImplementation(async (_ref: string, meta: Record<string, unknown>) => {
            const theme = meta["window:theme"] as string;
            calls.push(theme);
            if (theme === "omarchy-nord") await bDone;
            identity.__setMuxWindow({ meta: { "window:theme": theme } });
        });
        identity.__setMuxWindow({ meta: { "window:theme": "omarchy-anduril-bluechip" } });

        applyTheme("omarchy-nord"); // B
        await paint(); // B's write goes out and waits for its answer
        expect(calls).toEqual(["omarchy-nord"]);

        applyTheme("omarchy-white"); // C, before B's echo arrives
        await paint(); // C queues behind B
        expect(calls).toEqual(["omarchy-nord"]);

        releaseB(); // B's echo lands while C is the choice
        await tick();
        expect(currentWindowTheme()).toBe("omarchy-white"); // C is not dropped
        expect(calls).toEqual(["omarchy-nord", "omarchy-white"]);
        expect(document.documentElement.getAttribute("data-theme")).toBe("omarchy-white");
    });

    it("an unrelated window update that still carries the older theme does not drop a newer choice", async () => {
        let releaseB!: () => void;
        let releaseC!: () => void;
        const bDone = new Promise<void>((resolve) => (releaseB = resolve));
        const cDone = new Promise<void>((resolve) => (releaseC = resolve));
        const calls: string[] = [];
        update.mockImplementation(async (_ref: string, meta: Record<string, unknown>) => {
            const theme = meta["window:theme"] as string;
            calls.push(theme);
            if (theme === "omarchy-nord") await bDone;
            if (theme === "omarchy-white") await cDone;
            identity.__setMuxWindow({ meta: { "window:theme": theme } });
        });
        identity.__setMuxWindow({ meta: { "window:theme": "omarchy-anduril-bluechip" } });

        applyTheme("omarchy-nord"); // B
        await paint();
        applyTheme("omarchy-white"); // C, before B's echo arrives
        await paint();
        expect(calls).toEqual(["omarchy-nord"]);

        releaseB(); // B echoes; C's write starts and waits for its answer
        await tick();
        expect(calls).toEqual(["omarchy-nord", "omarchy-white"]);

        // An opacity commit (or any other window-object update) still carrying B arrives while C is saving.
        identity.__setMuxWindow({ meta: { "window:theme": "omarchy-nord", "window:opacity": 0.6 } });
        expect(currentWindowTheme()).toBe("omarchy-white");

        releaseC();
        await tick();
        expect(currentWindowTheme()).toBe("omarchy-white");
    });
});

describe("syncWindowTheme (a change that was not the logo menu)", () => {
    it("applies the theme through the same phases, with no choice and no write back", async () => {
        config.__setSettings({ "window:theme": "omarchy-white" });
        syncWindowTheme();
        expect(root.getAttribute("data-theme")).toBe("omarchy-white");
        await paint();
        expect(settledWindowTheme()).toBe("omarchy-white");
        expect(h.writes).toEqual([]);
    });
});

describe("a failed write", () => {
    it("keeps the theme on screen and retries it once, then leaves it for the next click or echo", async () => {
        vi.useFakeTimers();
        let calls = 0;
        update.mockImplementation(async () => {
            calls++;
            if (calls === 1) throw new Error("nope");
        });
        const error = vi.spyOn(console, "error").mockImplementation(() => {});

        applyTheme("omarchy-nord");
        const cb = h.paint.shift()!;
        cb();
        await vi.advanceTimersByTimeAsync(0);
        expect(calls).toBe(1);
        expect(currentWindowTheme()).toBe("omarchy-nord"); // the choice stays on screen
        expect(settledWindowTheme()).toBe("omarchy-nord");

        await vi.advanceTimersByTimeAsync(400);
        expect(calls).toBe(2);
        error.mockRestore();
    });

    it("does not let a stale choice mask a theme written elsewhere after the retries ran out", async () => {
        vi.useFakeTimers();
        update.mockImplementation(async () => {
            throw new Error("nope");
        });
        const error = vi.spyOn(console, "error").mockImplementation(() => {});
        identity.__setMuxWindow({ meta: { "window:theme": "omarchy-anduril-bluechip" } });

        applyTheme("omarchy-nord");
        h.paint.shift()!();
        await vi.advanceTimersByTimeAsync(2000); // every retry ran out
        expect(currentWindowTheme()).toBe("omarchy-nord"); // still the theme on screen

        identity.__setMuxWindow({ meta: { "window:theme": "omarchy-lupine" } });
        expect(currentWindowTheme()).toBe("omarchy-lupine");
        syncWindowTheme();
        expect(document.documentElement.getAttribute("data-theme")).toBe("omarchy-lupine");
        h.paint.shift()!();
        await vi.advanceTimersByTimeAsync(0);
        error.mockRestore();
    });
});
