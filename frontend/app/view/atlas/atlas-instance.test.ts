// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** A closed Atlas pane takes its typed broadcast with it, so nothing goes on counting as unsaved. */

import { describe, expect, it, vi } from "vitest";

const h = vi.hoisted(() => ({ ended: vi.fn(), disposed: vi.fn() }));
vi.mock("../swarm/swarm-broadcast", () => ({ endBroadcastDraft: h.ended }));
vi.mock("../swarm/swarm-model", () => ({
    SwarmViewModel: class {
        dispose = h.disposed;
    },
}));
vi.mock("./atlas-view", () => ({ AtlasView: () => null }));
vi.mock("./atlas-model", () => ({ useAtlasData: () => ({}) }));
vi.mock("@/app/attention/attention", () => ({ attentionMemo: (read: unknown) => read }));

import { create } from "./atlas-instance";

describe("an Atlas pane that closes", () => {
    it("ends its broadcast draft before its model", () => {
        create({ blockId: "atlas-1" } as never).dispose!();
        expect(h.ended).toHaveBeenCalledTimes(1);
        expect(h.disposed).toHaveBeenCalledTimes(1);
    });
});
