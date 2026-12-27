// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { describe, expect, it, vi } from "vitest";
import { openAgentBlockIds } from "./swarm-open-panes";
import { MOS } from "@/app/store/global";
import { sharedAgentRuntime } from "@/app/store/agent-runtime-live";

describe("openAgentBlockIds", () => {
    it("returns block_ids for open agent panes that are not parked and hold an agent", () => {
        const store = sharedAgentRuntime();
        const prevRows = store.rows;
        const metas: Record<string, Record<string, unknown>> = {
            "open-block-1": { agentName: "Agent 1", agentId: "agent-1" },
            "parked-block": { agentName: "Parked Agent", "agent:parked": true },
            "no-agent-block": { view: "agent" },
        };
        const spyObj = vi.spyOn(MOS, "getMuxObjectAtom").mockImplementation(
            ((oref: string) => () => {
                const id = oref.replace("block:", "");
                return metas[id] ? ({ block_id: id, meta: metas[id] } as any) : null;
            }) as typeof MOS.getMuxObjectAtom
        );
        const spyLoading = vi.spyOn(MOS, "getMuxObjectLoadingAtom").mockImplementation(
            (() => () => false) as typeof MOS.getMuxObjectLoadingAtom
        );

        try {
            (store as any).rows = () => [
                { id: "agent-1", block_id: "open-block-1", state: "signed_out" },
                { id: "agent-2", block_id: "parked-block", state: "stopped" },
                { id: "agent-3", block_id: "no-agent-block", state: "running" },
                { id: "agent-4", block_id: null, state: "stopped" },
            ];

            const result = openAgentBlockIds();
            expect(result).toEqual(["open-block-1"]);
        } finally {
            spyObj.mockRestore();
            spyLoading.mockRestore();
            store.rows = prevRows;
        }
    });

    it("returns empty array if sharedAgentRuntime throws or has no rows", () => {
        const store = sharedAgentRuntime();
        const prevRows = store.rows;
        try {
            (store as any).rows = () => {
                throw new Error("runtime not available");
            };
            expect(openAgentBlockIds()).toEqual([]);
        } finally {
            store.rows = prevRows;
        }
    });
});
