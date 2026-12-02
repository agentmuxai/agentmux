// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
// @vitest-environment jsdom

import { createSignal } from "solid-js";
import { render } from "solid-js/web";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

type Pane = { blockId: string; tabId: string; nodeId: string | null; members: string[]; shownBlockId: string };
type Mount = { nodeId: string; el: HTMLElement } | null;

const [pane, setPane] = createSignal<Pane | null>(null);
const [magnified, setMagnified] = createSignal<string | undefined>(undefined);
const [rects, setRects] = createSignal<Record<string, { transform: Record<string, unknown> }>>({});
const [mount, setMount] = createSignal<Mount>(null);
const [view, setView] = createSignal("term");
const [viewOfBlock, setViewOfBlock] = createSignal<Record<string, string>>({});
const pinMount = Object.assign(() => mount(), { _set: (v: Mount) => setMount(v) });
const homeModel = {
    magnifiedNodeIdAtom: () => magnified(),
    additionalProps: () => rects(),
    minimizedNodeIds: () => new Set<string>(),
    gapSizePx: () => 3,
    pinMount,
    pinnedNodeId: null as string | null,
};

vi.mock("@/app/store/pin-state", () => ({ pinnedPane: () => pane() }));
vi.mock("@/layout/lib/layoutModelHooks", () => ({ getLayoutModelForTabById: () => homeModel }));
vi.mock("@/app/block/block", () => ({ resolveEffectiveViewType: (v: string) => v }));
vi.mock("@/app/store/global", () => ({
    MOS: { makeORef: (t: string, id: string) => `${t}:${id}`, getMuxObjectAtom: (oref: string) => () => ({ meta: { view: viewOfBlock()[oref.slice("block:".length)] ?? view() } }) },
}));

import { drawnInLayer, PinLayer } from "./pin-layer";

const [displayed, setDisplayed] = createSignal("t1");
const [gated, setGated] = createSignal(false);
let dispose: (() => void) | undefined;
let host: HTMLDivElement;

const slot = () => host.querySelector<HTMLElement>("[data-pin-slot]");

beforeEach(() => {
    setPane({ blockId: "a", tabId: "t1", nodeId: "n-a", members: ["a"], shownBlockId: "a" });
    setViewOfBlock({});
    setMagnified(undefined);
    setRects({ "n-a": { transform: { top: 0, left: 0, transform: "translate3d(12px,34px, 0)", position: "absolute", width: "560px", height: "780px" } } });
    setMount(null);
    setView("term");
    setDisplayed("t1");
    setGated(false);
    host = document.createElement("div");
    document.body.appendChild(host);
    dispose = render(() => <PinLayer tabShown={(tabId) => tabId === displayed() && !gated()} />, host);
});

afterEach(() => {
    dispose?.();
    host.remove();
});

describe("drawnInLayer", () => {
    it("is false while the pane's own tab is on screen and true while it is not", () => {
        expect(drawnInLayer("n-a", true, undefined)).toBe(false);
        expect(drawnInLayer("n-a", false, undefined)).toBe(true);
    });

    it("is true in its own tab while another of that tab's panes is maximized, and false while it is the one", () => {
        expect(drawnInLayer("n-a", true, "n-b")).toBe(true);
        expect(drawnInLayer("n-a", true, "n-a")).toBe(false);
    });

    it("is false until the pane's tab's layout holds it", () => {
        expect(drawnInLayer(null, false, undefined)).toBe(false);
    });
});

describe("PinLayer", () => {
    it("holds nothing, its slot hidden, with no pinned pane", () => {
        setPane(null);
        setDisplayed("t2");
        expect(slot()!.style.visibility).toBe("hidden");
        expect(mount()).toBeNull();
    });

    it("keeps its slot hidden, and the pane in its own layout, while the pane's own tab shows", () => {
        expect(slot()!.style.visibility).toBe("hidden");
        expect(mount()).toBeNull();
    });

    it("in another tab hands its slot to the pane's layout, at the very box the pane's tile has there", () => {
        setDisplayed("t2");
        const el = slot()!;
        expect(mount()).toEqual({ nodeId: "n-a", el });
        expect(el.style.display).toBe("");
        expect(el.style.transform).toBe("translate3d(12px,34px, 0)");
        expect([el.style.width, el.style.height]).toEqual(["560px", "780px"]);
        expect(el.style.pointerEvents).toBe("auto");
    });

    it("follows the box when the pane's tab's layout changes it, and takes the slot back in the pane's own tab", () => {
        setDisplayed("t2");
        setRects({ "n-a": { transform: { transform: "translate3d(0px,0px, 0)", width: "400px", height: "780px" } } });
        expect(slot()!.style.width).toBe("400px");
        setDisplayed("t1");
        expect(mount()).toBeNull();
        expect(slot()!.style.visibility).toBe("hidden");
    });

    it("keeps the pane while its own tab comes in hidden, until that tab is revealed", () => {
        setDisplayed("t2");
        setGated(true);
        setDisplayed("t1");
        expect(mount()).not.toBeNull();
        expect(slot()!.style.display).toBe("");
        setGated(false);
        expect(mount()).toBeNull();
    });

    it("takes the slot back when the pane is unpinned in another tab", () => {
        setDisplayed("t2");
        expect(mount()).not.toBeNull();
        setPane(null);
        expect(mount()).toBeNull();
    });

    it("cuts browser panes under a DOM pane, and not under a pinned browser pane (its own page would be cut too)", () => {
        setDisplayed("t2");
        expect(slot()!.hasAttribute("data-pane-overlay")).toBe(true);
        setView("browser");
        expect(slot()!.hasAttribute("data-pane-overlay")).toBe(false);
        setView("term");
        setDisplayed("t1");
        expect(slot()!.hasAttribute("data-pane-overlay")).toBe(false);
    });

    it("follows the tab of the pinned pane that shows: an unshown browser tab does not stop the cut", () => {
        setDisplayed("t2");
        setPane({ blockId: "a", tabId: "t1", nodeId: "n-a", members: ["a", "b"], shownBlockId: "a" });
        setViewOfBlock({ a: "term", b: "browser" });
        expect(slot()!.hasAttribute("data-pane-overlay")).toBe(true);
        setPane({ blockId: "a", tabId: "t1", nodeId: "n-a", members: ["a", "b"], shownBlockId: "b" });
        expect(slot()!.hasAttribute("data-pane-overlay")).toBe(false);
    });

    it("marks the pinned pane's node on its own layout, so no control maximizes it, and clears it when unpinned", () => {
        expect(homeModel.pinnedNodeId).toBe("n-a");
        setPane(null);
        expect(homeModel.pinnedNodeId).toBeNull();
    });
});
