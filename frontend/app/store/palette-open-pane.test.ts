// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { beforeEach, describe, expect, it, vi } from "vitest";

const h = vi.hoisted(() => ({ create: vi.fn(async () => "new"), focus: vi.fn(async () => undefined) }));

vi.mock("@/app/store/block-layout-actions", () => ({ createNewPaneBlock: h.create }));
vi.mock("@/app/store/block-component-registry", () => ({ openOrFocusPaneByView: h.focus }));
vi.mock("@/app/store/widget-singleton", () => ({ isSingletonView: () => false }));

import { openPane } from "./palette-open-pane";

const tower = { meta: { view: "tower" } } as BlockDef;

beforeEach(() => vi.clearAllMocks());

describe("openPane for a view that is no singleton", () => {
    it("opens a new pane", async () => {
        await openPane(tower);
        expect(h.create).toHaveBeenCalledWith(tower);
        expect(h.focus).not.toHaveBeenCalled();
    });

    it("brings back an open one when the caller asks, and not when a new one is forced", async () => {
        await openPane(tower, false, { reuseOpen: true });
        expect(h.focus).toHaveBeenCalledWith("tower", tower);
        expect(h.create).not.toHaveBeenCalled();
        await openPane(tower, true, { reuseOpen: true });
        expect(h.create).toHaveBeenCalledWith(tower);
    });
});
