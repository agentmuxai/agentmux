// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** A tab made to hold a pane must not show the start screen first; the tabs already there keep showing theirs. */

import { describe, expect, it, vi } from "vitest";

vi.mock("./window-identity", () => ({ workspace: () => ({ tabids: ["old"], pinnedtabids: [] }) }));

import { fillingNewTab, paneOnItsWay } from "./filling-tab";

describe("a tab that is getting its pane", () => {
    it("is marked until the fill ends, also when it fails", async () => {
        const fill = fillingNewTab(async () => {
            expect(paneOnItsWay("new")).toBe(true);
            expect(paneOnItsWay("old")).toBe(false);
            throw new Error("no pane");
        });
        await expect(fill).rejects.toThrow("no pane");
        expect(paneOnItsWay("new")).toBe(false);
    });
});
