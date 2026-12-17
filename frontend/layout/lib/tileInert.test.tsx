// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * `useDeferredInert`: a tile's `inert` value follows its want one tile to a turn, the tile the person is on first, and a
 * change that is undone before its turn is never applied.
 */

import { render } from "@solidjs/testing-library";
import { createSignal } from "solid-js";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { useDeferredInert } from "./tileInert";

function mountTile(nodeId: string, want: () => boolean, first: () => boolean = () => false) {
    let value: () => boolean = () => false;
    render(() => {
        value = useDeferredInert(nodeId, want, first);
        return null;
    });
    return () => value();
}

/** Lets one tile's turn pass: with no frames (stubbed below) a turn is one task. */
const oneTurn = () => vi.advanceTimersToNextTimerAsync();

describe("useDeferredInert", () => {
    beforeEach(() => {
        vi.useFakeTimers();
        vi.stubGlobal("requestAnimationFrame", undefined);
    });
    afterEach(() => {
        vi.unstubAllGlobals();
        vi.useRealTimers();
    });

    it("starts with the wanted value, with no turn to wait for", () => {
        expect(mountTile("t-start-on", () => true)()).toBe(true);
        expect(mountTile("t-start-off", () => false)()).toBe(false);
    });

    it("changes one tile to a turn, the focused one first, and not in the task of the change", async () => {
        const [want, setWant] = createSignal(false);
        const a = mountTile("ta", want);
        const b = mountTile("tb", want);
        const c = mountTile("tc", want, () => true);
        setWant(true);
        expect([a(), b(), c()]).toEqual([false, false, false]);
        await oneTurn();
        expect([a(), b(), c()]).toEqual([false, false, true]);
        await oneTurn();
        expect([a(), b(), c()]).toEqual([true, false, true]);
        await oneTurn();
        expect([a(), b(), c()]).toEqual([true, true, true]);
    });

    it("never applies a change that was undone before the tile's turn", async () => {
        const [want, setWant] = createSignal(false);
        const a = mountTile("tu1", want);
        setWant(true);
        setWant(false);
        await oneTurn();
        await oneTurn();
        expect(a()).toBe(false);
    });

    it("takes the latest want when it changes again while waiting", async () => {
        const [want, setWant] = createSignal(false);
        const a = mountTile("tl1", want);
        setWant(true);
        setWant(false);
        setWant(true);
        await oneTurn();
        expect(a()).toBe(true);
    });
});
