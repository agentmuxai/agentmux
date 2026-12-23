// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// A border drag whose handle is removed mid-drag (its pane closed). The element holding the pointer gets no
// lostpointercapture then, and the drag stayed on: size labels on every pane until the next border drag.

import { cleanup, render } from "@solidjs/testing-library";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { TileLayoutPlatform } from "../lib/TileLayout.core";
// Imported in this order: each file registers its platform as it loads.
import "../lib/TileLayout.darwin";
import "../lib/TileLayout.win32";

const platforms = vi.hoisted(() => [] as unknown[]);

// The platform hooks are all these files hand to the shared layout; keep them and build nothing.
vi.mock("../lib/TileLayout.core", () => ({
    createTileLayout: (platform: unknown) => {
        platforms.push(platform);
        return () => null;
    },
}));

const [darwin, win32] = platforms as TileLayoutPlatform[];

function mountHandle(platform: TileLayoutPlatform) {
    const layoutModel = { onResizeMove: vi.fn(), onResizeEnd: vi.fn() };
    const view = render(() => (
        <platform.ResizeHandle
            layoutModel={layoutModel as never}
            resizeHandleProps={{ flexDirection: "row", transform: {} } as never}
        />
    ));
    const handle = view.container.querySelector(".resize-handle")!;
    const capture = (type: string) => handle.dispatchEvent(Object.assign(new Event(type), { pointerId: 1 }));
    return { layoutModel, view, capture };
}

describe.each([
    ["macOS", darwin],
    ["Windows", win32],
])("the %s resize handle", (_name, platform) => {
    beforeEach(() => vi.useFakeTimers());
    afterEach(() => {
        cleanup();
        vi.useRealTimers();
        document.body.style.cursor = "";
    });

    it("ends the drag when it is removed while it holds the pointer", () => {
        const { layoutModel, view, capture } = mountHandle(platform);
        capture("gotpointercapture");
        view.unmount();
        vi.advanceTimersByTime(100);
        expect(layoutModel.onResizeEnd).toHaveBeenCalledTimes(1);
        expect(document.body.style.cursor).toBe("");
    });

    it("ends the drag once when the release came just before the removal", () => {
        const { layoutModel, view, capture } = mountHandle(platform);
        capture("gotpointercapture");
        capture("lostpointercapture");
        view.unmount();
        vi.advanceTimersByTime(100);
        expect(layoutModel.onResizeEnd).toHaveBeenCalledTimes(1);
    });

    it("ends nothing when it is removed outside a drag", () => {
        const { layoutModel, view } = mountHandle(platform);
        view.unmount();
        vi.advanceTimersByTime(100);
        expect(layoutModel.onResizeEnd).not.toHaveBeenCalled();
    });
});
