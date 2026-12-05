// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { clearPanePanels, panelsFor, stripCssFor } from "@/app/platform/pane-panel-registry";
import { cleanup, render } from "@solidjs/testing-library";
import { afterEach, describe, expect, it } from "vitest";
import { anchorStyle, overlayForDeviceBox, PanePanel } from "./PanePanel";

afterEach(() => {
    cleanup();
    clearPanePanels();
});

describe("anchorStyle", () => {
    it("puts a panel the inset from the two edges of its corner", () => {
        expect(anchorStyle("bottom-left", 8)).toEqual({ position: "absolute", left: "8px", bottom: "8px" });
        expect(anchorStyle("bottom-right", 4)).toEqual({ position: "absolute", right: "4px", bottom: "4px" });
        expect(anchorStyle("top-left", 0)).toEqual({ position: "absolute", left: "0px", top: "0px" });
        expect(anchorStyle("top-right", 12)).toEqual({ position: "absolute", right: "12px", top: "12px" });
    });
});

describe("PanePanel", () => {
    const spec = { id: "p1", anchor: "bottom-left", size: { w: 60, h: 21 }, inset: 8 } as const;

    it("renders its children at its corner, and hands its element to ref", () => {
        let el: HTMLDivElement | undefined;
        const { container } = render(() => (
            <PanePanel {...spec} class="x" ariaHidden ref={(e) => (el = e)}>
                800×600
            </PanePanel>
        ));
        const div = container.querySelector<HTMLElement>(".x")!;
        expect(div.textContent).toBe("800×600");
        expect(div.style.left).toBe("8px");
        expect(div.style.bottom).toBe("8px");
        expect(div.getAttribute("aria-hidden")).toBe("true");
        expect(el).toBe(div);
    });

    it("registers with its pane while it is mounted and leaves when it unmounts", () => {
        const { unmount } = render(() => <PanePanel {...spec} blockId="b1">x</PanePanel>);
        expect(panelsFor("b1")).toEqual([{ anchor: "bottom-left", size: { w: 60, h: 21 }, inset: 8 }]);
        expect(stripCssFor("b1")).toBe(32);
        unmount();
        expect(panelsFor("b1")).toEqual([]);
    });

    it("registers nothing without a block", () => {
        render(() => <PanePanel {...spec}>x</PanePanel>);
        expect(panelsFor("b1")).toEqual([]);
    });

    it("two panels of one pane both register, and each leaves on its own", () => {
        const a = render(() => <PanePanel {...spec} blockId="b1">a</PanePanel>);
        const b = render(() => <PanePanel {...spec} id="p2" anchor="top-right" blockId="b1">b</PanePanel>);
        expect(panelsFor("b1")).toHaveLength(2);
        a.unmount();
        expect(panelsFor("b1")).toHaveLength(1);
        b.unmount();
        expect(panelsFor("b1")).toHaveLength(0);
    });
});

describe("PanePanel in hole mode", () => {
    it("overlayForDeviceBox gives back the exact box after the registry's round(css * dpr)", () => {
        for (const dpr of [1, 1.25, 1.5, 1.75, 2, 3]) {
            const box = { x: 13, y: 977, width: 97, height: 33 };
            const o = overlayForDeviceBox(box, dpr);
            expect([Math.round(o.x * dpr), Math.round(o.y * dpr), Math.round(o.w * dpr), Math.round(o.h * dpr)]).toEqual([13, 977, 97, 33]);
        }
    });
});
