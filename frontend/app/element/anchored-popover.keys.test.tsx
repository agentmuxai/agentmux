// @vitest-environment jsdom
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// A panel that takes no keys (a tip, the sign-in list under a page's login field) must say so in the clip the
// host receives, or macOS hands the page's keyboard to the app as soon as the panel is over it.

import { makeTestHostApi } from "@/app/host/test-host";
import { cleanup, render } from "@solidjs/testing-library";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

vi.mock("@/app/platform/ipc", () => ({ invokeCommand: vi.fn(() => Promise.resolve()) }));
vi.mock("@floating-ui/dom", () => ({ autoUpdate: vi.fn(() => vi.fn()) }));
vi.mock("@/app/util/menu-position", () => ({
    computeMenuPosition: vi.fn(async () => ({ style: { position: "fixed", left: "0px", top: "0px" } })),
}));

import { __resetPaneRectRegistry, registerPaneRect } from "@/app/platform/pane-rect-registry";
import { AnchoredPopover } from "./anchored-popover";
import { Tooltip } from "./tooltip";

type Sent = { x: number; y: number; w: number; h: number; passive?: boolean }[];

const settle = (ms = 60) => new Promise((r) => setTimeout(r, ms));

let setOverlayClip: ReturnType<typeof vi.fn>;
const lastSent = (): Sent => setOverlayClip.mock.calls.at(-1)![0] as Sent;

beforeEach(() => {
    setOverlayClip = vi.fn(() => Promise.resolve());
    window.api = makeTestHostApi({ browserPanes: { setOverlayClip } as unknown as BrowserPaneHostApi });
    // jsdom lays nothing out: give every element a box over the pane, so each panel cuts a hole in it.
    vi.spyOn(HTMLElement.prototype, "getBoundingClientRect").mockReturnValue({
        left: 10, top: 10, width: 50, height: 50, x: 10, y: 10, right: 60, bottom: 60, toJSON: () => ({}),
    } as DOMRect);
    registerPaneRect("pane-a", { x: 0, y: 0, w: 400, h: 400 });
});

afterEach(async () => {
    cleanup();
    await settle();
    __resetPaneRectRegistry();
    vi.restoreAllMocks();
});

describe("what a panel over a browser pane tells the host about the keyboard", () => {
    it("one that takes no keys is passive", async () => {
        render(() => <AnchoredPopover anchor={document.body} overlayKeys={false}>list</AnchoredPopover>);
        await settle();
        expect(lastSent().map((r) => r.passive === true)).toEqual([true]);
    });

    it("a tooltip is passive", async () => {
        render(() => (
            <Tooltip content="what this is" forceOpen>
                <button type="button">x</button>
            </Tooltip>
        ));
        await settle();
        expect(lastSent().map((r) => r.passive === true)).toEqual([true]);
    });

    it("a panel the person can dismiss takes the keys, as before", async () => {
        render(() => <AnchoredPopover anchor={document.body} onDismiss={() => {}}>menu</AnchoredPopover>);
        await settle();
        expect(lastSent().map((r) => r.passive === true)).toEqual([false]);
    });

    it("a panel closed by its owner, which says nothing about keys, is left as before", async () => {
        render(() => <AnchoredPopover anchor={document.body}>picker</AnchoredPopover>);
        await settle();
        expect(lastSent().map((r) => r.passive === true)).toEqual([false]);
    });
});
