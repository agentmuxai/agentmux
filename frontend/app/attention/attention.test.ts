// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
// @vitest-environment jsdom

/**
 * The one "is anyone looking" signal: what puts the window at active, watching or away, the pace a clock keeps at
 * each, and that a memo behind it stops following its sources while the window is hidden and catches up on return.
 */

import { createRoot, createSignal } from "solid-js";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { attentionLevel, attentionMemo, attentionPeriod, onAttention, WATCHING_SLOWDOWN } from "./attention";

let hidden = false;
let focused = true;

/** Put the window at a level the way the browser does: set what the document reports, then fire its events. */
function setWindow(next: { hidden?: boolean; focused?: boolean }): void {
    if (next.hidden != null) hidden = next.hidden;
    if (next.focused != null) focused = next.focused;
    document.dispatchEvent(new Event("visibilitychange"));
    window.dispatchEvent(new Event(focused ? "focus" : "blur"));
}

beforeEach(() => {
    hidden = false;
    focused = true;
    vi.spyOn(document, "hasFocus").mockImplementation(() => focused);
    vi.spyOn(document, "visibilityState", "get").mockImplementation(() => (hidden ? "hidden" : "visible"));
    // Load the module's own idea of the state from the document as it is now.
    setWindow({});
});

afterEach(() => {
    vi.restoreAllMocks();
});

describe("attentionLevel", () => {
    it("is active while the page has focus and is visible", () => {
        expect(attentionLevel()).toBe("active");
    });

    it("is watching while the window is visible but another window has the keys", () => {
        setWindow({ focused: false });
        expect(attentionLevel()).toBe("watching");
    });

    it("is away while the page is hidden, whether or not it holds focus", () => {
        setWindow({ hidden: true });
        expect(attentionLevel()).toBe("away");
        setWindow({ focused: false });
        expect(attentionLevel()).toBe("away");
    });

    it("comes back to active, passing the change to listeners with the level it left", () => {
        const seen: string[] = [];
        const stop = onAttention((next, prev) => seen.push(`${prev}>${next}`));
        setWindow({ focused: false });
        setWindow({ hidden: true });
        setWindow({ hidden: false, focused: true });
        stop();
        setWindow({ focused: false });
        expect(seen).toEqual(["active>watching", "watching>away", "away>active"]);
    });

    it("tells a listener only when the level changes", () => {
        const listener = vi.fn();
        const stop = onAttention(listener);
        setWindow({});
        setWindow({ focused: true });
        expect(listener).not.toHaveBeenCalled();
        stop();
    });

    it("keeps telling the others when one listener throws", () => {
        vi.spyOn(console, "error").mockImplementation(() => {});
        const after = vi.fn();
        const stopBad = onAttention(() => {
            throw new Error("boom");
        });
        const stopGood = onAttention(after);
        setWindow({ focused: false });
        expect(after).toHaveBeenCalledWith("watching", "active");
        stopBad();
        stopGood();
    });
});

describe("where a page starts", () => {
    it("is in use before any event, whether or not the document reports focus", async () => {
        vi.resetModules();
        focused = false;
        const fresh = await import("./attention");
        expect(fresh.attentionLevel()).toBe("active");
    });

    it("is away when it starts hidden", async () => {
        vi.resetModules();
        hidden = true;
        const fresh = await import("./attention");
        expect(fresh.attentionLevel()).toBe("away");
    });
});

describe("attentionPeriod", () => {
    it("keeps the pace in use, slows it while watched and gives none while away", () => {
        expect(attentionPeriod(120, "active")).toBe(120);
        expect(attentionPeriod(120, "watching")).toBe(120 * WATCHING_SLOWDOWN);
        expect(attentionPeriod(120, "away")).toBeNull();
    });

    it("reads the level now when none is given", () => {
        setWindow({ hidden: true });
        expect(attentionPeriod(1000)).toBeNull();
    });
});

describe("attentionMemo", () => {
    it("follows its source while seen, stops reading it while away, and is current on return in one pass", () => {
        createRoot((dispose) => {
            const [source, setSource] = createSignal(1);
            let runs = 0;
            const value = attentionMemo(() => {
                runs++;
                return source() * 10;
            });
            expect(value()).toBe(10);
            setSource(2);
            expect(value()).toBe(20);
            const before = runs;

            setWindow({ hidden: true });
            setSource(3);
            setSource(4);
            setSource(5);
            expect(runs).toBe(before);
            expect(value()).toBe(20);

            setWindow({ hidden: false });
            expect(value()).toBe(50);
            expect(runs).toBe(before + 1);

            setSource(6);
            expect(value()).toBe(60);
            dispose();
        });
    });

    it("still computes its first value when the window starts out hidden", () => {
        setWindow({ hidden: true });
        createRoot((dispose) => {
            const value = attentionMemo(() => 7);
            expect(value()).toBe(7);
            dispose();
        });
    });

    it("keeps following while the window is only watched", () => {
        createRoot((dispose) => {
            const [source, setSource] = createSignal(1);
            const value = attentionMemo(source);
            setWindow({ focused: false });
            setSource(2);
            expect(value()).toBe(2);
            dispose();
        });
    });

    it("uses the equality it is given", () => {
        createRoot((dispose) => {
            const [source, setSource] = createSignal({ id: 1 });
            let reads = 0;
            const value = attentionMemo(source, { equals: (a, b) => a.id === b.id });
            const first = value();
            setSource({ id: 1 });
            reads++;
            expect(value()).toBe(first);
            expect(reads).toBe(1);
            dispose();
        });
    });
});
