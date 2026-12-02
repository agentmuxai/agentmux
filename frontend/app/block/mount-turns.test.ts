// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { createRoot, createSignal } from "solid-js";

const liftRevealGateForShells = vi.fn((_tabId: string) => true);
const shells = new Map<string, number>();
const exempt = new Set<string>();
const forgetting = vi.hoisted(() => ({ cb: (_tabId: string) => {} }));
const forgotten = (id: string) => forgetting.cb(id);
vi.mock("@/app/store/tab-reveal", () => ({
    liftRevealGateForShells: (id: string) => liftRevealGateForShells(id),
    noteShellsHandedToFrame: (id: string, at: number) => shells.set(id, at),
    tabExemptFromTurns: (id: string) => exempt.has(id),
    onTabForgotten: (cb: (tabId: string) => void) => void (forgetting.cb = cb),
}));

import { __setTurnDepsForTests, TURN_CAP_MS, useBodyTurn } from "./mount-turns";
const shellsHandedToFrameAt = (id: string) => shells.get(id) ?? null;

let frames: Array<() => void> = [];
let caps: Array<{ cb: () => void; ms: number; cancelled: boolean }> = [];
let clock = 0;
let lines: string[] = [];

/** Runs the frames queued so far (the ones they queue wait for the next call). */
const nextFrame = () => {
    const now = frames.splice(0);
    clock += 16;
    for (const cb of now) cb();
};

beforeEach(() => {
    frames = [];
    caps = [];
    clock = 0;
    lines = [];
    liftRevealGateForShells.mockClear();
    shells.clear();
    exempt.clear();
    __setTurnDepsForTests({
        frame: (cb) => void frames.push(cb),
        now: () => clock,
        later: (cb, ms) => {
            const c = { cb, ms, cancelled: false };
            caps.push(c);
            return () => void (c.cancelled = true);
        },
        log: (l) => void lines.push(l),
    });
});

afterEach(() => __setTurnDepsForTests(null));

/** A pane mounting in a tab: its body-turn accessor, and the root to dispose it. */
function pane(tabId: string | null, displayed: () => boolean, focused = false) {
    let open!: () => boolean;
    let dispose!: () => void;
    createRoot((d) => {
        dispose = d;
        open = useBodyTurn(tabId, displayed, () => focused);
    });
    return { open, dispose };
}

describe("useBodyTurn", () => {
    it("opens at once for a pane that mounts in a tab already displayed, and for any pane mounting after", () => {
        const first = pane("t1", () => true);
        expect(first.open()).toBe(true);
        const later = pane("t1", () => false);
        expect(later.open()).toBe(true);
        expect(frames).toHaveLength(0);
    });

    it("opens at once in a tab that is built hidden and shown when its content has settled", () => {
        exempt.add("new-tab");
        expect(pane("new-tab", () => false).open()).toBe(true);
        expect(frames).toHaveLength(0);
    });

    it("opens at once outside any window tab", () => {
        expect(pane(null, () => false).open()).toBe(true);
    });

    it("keeps the bodies of a hidden tab closed until it is displayed, then gives the focused one the first turn and one pane a frame after", () => {
        const [displayed, setDisplayed] = createSignal(false);
        const a = pane("t2", displayed);
        const b = pane("t2", displayed, true);
        const c = pane("t2", displayed);
        expect([a.open(), b.open(), c.open()]).toEqual([false, false, false]);
        expect(frames).toHaveLength(0);

        createRoot(() => setDisplayed(true));
        // The display flip itself gives nothing: the frame after it renders the shells and lifts the gate.
        expect([a.open(), b.open(), c.open()]).toEqual([false, false, false]);
        nextFrame();
        expect(liftRevealGateForShells).toHaveBeenCalledWith("t2");
        expect(shellsHandedToFrameAt("t2")).toBe(16);
        expect([a.open(), b.open(), c.open()]).toEqual([false, false, false]);
        nextFrame();
        expect([a.open(), b.open(), c.open()]).toEqual([false, true, false]);
        nextFrame();
        expect([a.open(), b.open(), c.open()]).toEqual([true, true, false]);
        nextFrame();
        expect([a.open(), b.open(), c.open()]).toEqual([true, true, true]);
        expect(lines).toHaveLength(1);
        expect(lines[0]).toMatch(/^\[perf\] tab-switch-turns to=t2 panes=3 capped=false total=\d+ms$/);
        expect(caps[0].cancelled).toBe(true);
        // A pane added afterwards mounts open.
        expect(pane("t2", () => true).open()).toBe(true);
    });

    it("opens every body when the cap passes before the turns are done", () => {
        const [displayed, setDisplayed] = createSignal(false);
        const a = pane("t3", displayed);
        const b = pane("t3", displayed);
        createRoot(() => setDisplayed(true));
        expect(caps[0].ms).toBe(TURN_CAP_MS);
        caps[0].cb();
        expect([a.open(), b.open()]).toEqual([true, true]);
        expect(lines[0]).toContain("capped=true");
    });

    it("gives the panes of a forgotten tab their turns again when they mount later", () => {
        const first = pane("t5", () => true);
        expect(first.open()).toBe(true);
        expect(pane("t5", () => false).open()).toBe(true);
        forgotten("t5");
        const [displayed, setDisplayed] = createSignal(false);
        const again = pane("t5", displayed);
        expect(again.open()).toBe(false);
        createRoot(() => setDisplayed(true));
        nextFrame();
        nextFrame();
        expect(again.open()).toBe(true);
        // Another tab's state is left alone.
        expect(pane("t6", () => true).open()).toBe(true);
        forgotten("t6");
        forgotten("never-seen");
    });

    it("gives no turn to a pane that went away, and still finishes", () => {
        const [displayed, setDisplayed] = createSignal(false);
        const a = pane("t4", displayed, true);
        const b = pane("t4", displayed);
        a.dispose();
        createRoot(() => setDisplayed(true));
        nextFrame();
        nextFrame();
        expect(b.open()).toBe(true);
        expect(a.open()).toBe(false);
        expect(lines).toHaveLength(1);
    });
});
