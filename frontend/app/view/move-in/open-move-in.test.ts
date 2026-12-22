// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { describe, expect, it, vi } from "vitest";

const h = vi.hoisted(() => ({ open: vi.fn(async () => undefined) }));
vi.mock("@/app/deeplinks/open-view", () => ({ openViewForPerson: h.open }));

import { openMoveIn } from "./open-move-in";

describe("openMoveIn", () => {
    it("opens the move-in view for the person through the resolver", async () => {
        await openMoveIn();
        expect(h.open).toHaveBeenCalledWith("move-in");
    });
});
