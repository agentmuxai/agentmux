// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { afterEach, describe, expect, it, vi } from "vitest";
import { productsOn } from "./products.mjs";

/** A Warp with `panes` terminals that shows extra shells for a while after a start and a split, and loses keys while a pane closes. */
function warp(panes) {
    let extra = 6, closing = 0;
    const ask = async (line) => {
        if (line.startsWith("combo")) [panes, extra] = [panes + 1, 4];
        if (line === "enter" && !closing) closing = 3;
        return { ok: true };
    };
    const shells = async () => {
        if (closing && !--closing) panes--;
        return panes + (extra > 0 ? extra-- : 0);
    };
    return { run: { watch: { ask } }, shells, panes: () => panes };
}

describe("the scene in Warp", () => {
    afterEach(() => vi.useRealTimers());

    it("ends with the terminals asked for, from any layout, whatever runs beside them for a moment", async () => {
        vi.useFakeTimers();
        const [product] = productsOn("windows", { warp: "C:/warp" }, "C:/work", { LOCALAPPDATA: "a", APPDATA: "b" });
        for (const n of [1, 5]) {
            for (let had = 1; had <= 5; had++) {
                const w = warp(had);
                const done = product.scene(n, async () => w.run, w.shells);
                await vi.runAllTimersAsync();
                await done;
                expect([had, n, w.panes()]).toEqual([had, n, n]);
            }
        }
    });
});
