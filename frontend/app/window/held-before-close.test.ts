// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** The two pages here are two channels in one: each hears the other, as two windows of the app do. */

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const hub = vi.hoisted(() => ({ settle: vi.fn(), undo: vi.fn(), settings: {} as Record<string, unknown> }));
vi.mock("@/app/view/agent/hooks/held-on-leaving", () => ({ settleHeldForClose: hub.settle }));
vi.mock("@/store/config-signals", () => ({ settingsAtom: () => hub.settings }));

import { answerCloses, settleBeforeClosing } from "./held-before-close";

const stop: Array<() => void> = [];
const page = (label: string) => stop.push(answerCloses(() => label));
const tick = () => new Promise((resolve) => setTimeout(resolve, 20));

beforeEach(() => {
    hub.settle.mockReset().mockResolvedValue(hub.undo);
    hub.undo.mockReset().mockResolvedValue(undefined);
    hub.settings = {};
});
afterEach(() => {
    for (const s of stop.splice(0)) s();
});

describe("a window closed from another page", () => {
    it("has dealt with what it holds by the time the other page goes on, and only that window is asked", async () => {
        let finish = () => {};
        hub.settle.mockImplementation(() => new Promise((resolve) => (finish = () => resolve(hub.undo))));
        page("window-2");
        page("window-3");

        let went = false;
        const asked = settleBeforeClosing("window-2", "main").then(() => (went = true));
        await tick();
        expect(went).toBe(false);
        finish();
        await asked;

        expect(hub.settle.mock.calls).toEqual([[true]]);
    });

    it("answers to the name it has when asked: a floating pane from the warm pool is renamed after it listens", async () => {
        let label = "floating-pool-1";
        stop.push(answerCloses(() => label));
        label = "floating-1";

        await settleBeforeClosing("floating-1", "main");

        expect(hub.settle.mock.calls).toEqual([[true]]);
    });

    it("boxes rather than sends when agents end with their panes", async () => {
        hub.settings = { "agents:always_available": false };
        page("window-2");

        await settleBeforeClosing("window-2", "main");

        expect(hub.settle.mock.calls).toEqual([[false]]);
    });

    it("gets back what went to its box when it does not close after all", async () => {
        page("window-2");
        const stays = await settleBeforeClosing("window-2", "main");

        stays();
        await tick();

        expect(hub.undo).toHaveBeenCalledTimes(1);
    });

    it("is closed anyway when no page answers for it", async () => {
        await settleBeforeClosing("window-9", "main");

        expect(hub.settle).not.toHaveBeenCalled();
    });
});

describe("a page closing a window of its own", () => {
    it("settles a floating pane itself, which has no other way out", async () => {
        await settleBeforeClosing("floating-1", "floating-1");

        expect(hub.settle.mock.calls).toEqual([[true]]);
    });

    it("leaves a main window to its own way out (window-close.ts)", async () => {
        await settleBeforeClosing("window-2", "window-2");

        expect(hub.settle).not.toHaveBeenCalled();
    });
});
