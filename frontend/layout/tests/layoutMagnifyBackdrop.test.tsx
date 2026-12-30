// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// The blurred backdrop behind a maximized pane comes up after a short delay. A restore inside that delay left the
// delayed call pending, and the backdrop then stayed over every pane with nothing maximized, taking every click.

import { cleanup, render } from "@solidjs/testing-library";
import { createSignal } from "solid-js";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { NodeBackdrops } from "../lib/tilelayout-shared";

beforeEach(() => vi.useFakeTimers());
afterEach(() => {
    cleanup();
    vi.useRealTimers();
});

function mount() {
    const [magnified, setMagnified] = createSignal<string | undefined>(undefined);
    const layoutModel = { magnifiedNodeIdAtom: magnified, ephemeralNode: () => undefined, magnifyNodeToggle: vi.fn() };
    const view = render(() => <NodeBackdrops layoutModel={layoutModel as never} />);
    const backdrop = () => view.container.querySelector(".magnified-node-backdrop");
    return { setMagnified, backdrop };
}

describe("the backdrop of a maximized pane", () => {
    it("does not come up when the pane is restored before it does", () => {
        const { setMagnified, backdrop } = mount();
        setMagnified("a");
        vi.advanceTimersByTime(50);
        setMagnified(undefined);
        vi.advanceTimersByTime(150);
        expect(backdrop()).toBeNull();
    });

    it("still comes up for the next maximize", () => {
        const { setMagnified, backdrop } = mount();
        setMagnified("a");
        vi.advanceTimersByTime(50);
        setMagnified(undefined);
        setMagnified("a");
        vi.advanceTimersByTime(150);
        expect(backdrop()).not.toBeNull();
    });
});
