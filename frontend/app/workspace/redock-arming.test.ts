// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { describe, expect, it } from "vitest";
import { createRedockArming } from "./redock-arming";

describe("redock state: the window a floater is over", () => {
    it("is over a window as soon as a sample names one, with no dwell and no speed gate", () => {
        const a = createRedockArming();
        expect(a.sample({ target: "main", x: 0, y: 0, t: 0 }).armed).toBe(true);
        // A fast move inside the window is still over it.
        expect(a.sample({ target: "main", x: 5000, y: 0, t: 1 }).armed).toBe(true);
        expect(a.isArmed()).toBe(true);
        expect(a.target()).toBe("main");
    });

    it("is over nothing once a sample names no window, and says the indicator is to clear", () => {
        const a = createRedockArming();
        a.sample({ target: "main", t: 0 });
        expect(a.sample({ target: null, t: 1 })).toEqual({ armed: false, clearIndicator: true });
        expect(a.isArmed()).toBe(false);
        expect(a.target()).toBeNull();
    });

    it("says nothing is to clear when it was over nothing", () => {
        const a = createRedockArming();
        expect(a.sample({ target: null, t: 0 })).toEqual({ armed: false, clearIndicator: false });
    });

    it("follows the drag from one window to the next", () => {
        const a = createRedockArming();
        a.sample({ target: "main", t: 0 });
        expect(a.sample({ target: "window-2", t: 1 }).armed).toBe(true);
        expect(a.target()).toBe("window-2");
    });

    it("is not over a window before any sample, and again after a reset", () => {
        const a = createRedockArming();
        expect(a.isArmed()).toBe(false);
        a.sample({ target: "main", t: 0 });
        a.reset();
        expect(a.isArmed()).toBe(false);
        expect(a.target()).toBeNull();
    });
});
