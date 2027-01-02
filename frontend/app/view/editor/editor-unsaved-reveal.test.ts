// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** The question before a move shows the pane's own window tab; where the person is left after the answer. */

import { beforeEach, describe, expect, it, vi } from "vitest";
import { mayMoveTabs } from "@/app/element/pane-tab-move-guard";

const h = vi.hoisted(() => ({ active: "", go: true }));
vi.mock("@/store/global", () => ({ atoms: { activeTabId: () => h.active } }));
vi.mock("@/app/store/tab-actions", () => ({ setActiveTab: async (tabId: string) => void (h.active = tabId) }));
vi.mock("@/app/util/reveal-block", () => ({ revealBlock: async () => void (h.active = "pane-tab") }));
vi.mock("@/app/store/mos", () => ({ getObjectValue: () => null, makeORef: () => "" }));
vi.mock("@/app/keybindings/app-api", () => ({ registerCommandGuard: () => () => {} }));
vi.mock("@/layout/lib/tearOffPreview", () => ({ showReleasedPane: () => {} }));
vi.mock("./editor-unsaved", () => ({
    losesWithView: () => true,
    unsavedBlocks: () => [],
    confirmClosingUnsaved: async (ids: string[], reveal: (id: string) => Promise<unknown>) => {
        await reveal(ids[0]);
        return h.go;
    },
}));

import "./editor-unsaved-reveal";

beforeEach(() => {
    h.active = "here";
});

describe("asking before a pane with typed text moves", () => {
    it.each([
        ["goes back to the tab the person was on after a discard", true, "here"],
        ["stays with the text when it is kept", false, "pane-tab"],
    ])("%s", async (_what, go, left) => {
        h.go = go;
        expect(await mayMoveTabs(["typed"])).toBe(go);
        expect(h.active).toBe(left);
    });
});
