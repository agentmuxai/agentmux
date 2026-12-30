// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** A card's "used by N" counts the same agents its open panel names. */

import { createRoot } from "solid-js";
import { describe, expect, it, vi } from "vitest";

import type { AgentDefinition } from "@/app/store/rpc-api";

const links = vi.hoisted(() => vi.fn());
vi.mock("@/app/store/rpc-api", () => ({ RpcApi: { ListAllAgentIdentitiesCommand: (...a: unknown[]) => links(...a) } }));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));
vi.mock("@/app/store/mps", () => ({ onMuxEvent: () => () => {} }));

import { useAccountUseCounts } from "./account-card";

const agent = (id: string, parent_id = "", is_seeded = 0) => ({ id, name: id, parent_id, is_seeded }) as unknown as AgentDefinition;

describe("useAccountUseCounts", () => {
    it("counts an agent that uses its template's account", async () => {
        links.mockResolvedValue([{ agent_id: "tpl", account_id: "acct", provider: "claude" }]);
        const [counts, dispose] = createRoot((d) => [useAccountUseCounts(() => [agent("tpl", "", 1), agent("made", "tpl")]), d] as const);
        await vi.waitFor(() => expect(counts().get("acct")).toBe(2));
        // Every card reads this: the counting is done once per change, not once per card.
        expect(counts()).toBe(counts());
        dispose();
    });
});
