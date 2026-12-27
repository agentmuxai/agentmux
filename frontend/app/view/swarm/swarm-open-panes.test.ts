// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { beforeEach, describe, expect, it, vi } from "vitest";
import { openAgentBlockIds, _resetOpenAgentBlockIdsMemoForTest } from "./swarm-open-panes";
import { MOS } from "@/app/store/global";
import { sharedAgentRuntime } from "@/app/store/agent-runtime-live";
import { createSignal } from "solid-js";

describe("openAgentBlockIds", () => {
    beforeEach(() => {
        _resetOpenAgentBlockIdsMemoForTest();
    });

    it("returns block_ids only for open agent panes with state signed_out that are not parked and hold an agent", () => {
        const store = sharedAgentRuntime();
        const prevRows = store.rows;
        const metas: Record<string, Record<string, unknown>> = {
            "signed-out-block": { agentName: "Signed Out Agent", agentId: "agent-1" },
            "stopped-block": { agentName: "Stopped Agent", agentId: "agent-2" },
            "running-block": { agentName: "Running Agent", agentId: "agent-3" },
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
                { id: "agent-1", block_id: "signed-out-block", state: "signed_out" },
                { id: "agent-2", block_id: "stopped-block", state: "stopped" },
                { id: "agent-3", block_id: "running-block", state: "running" },
                { id: "agent-4", block_id: "parked-block", state: "signed_out" },
                { id: "agent-5", block_id: "no-agent-block", state: "signed_out" },
                { id: "agent-6", block_id: null, state: "signed_out" },
            ];

            const result = openAgentBlockIds();
            expect(result).toEqual(["signed-out-block"]);
        } finally {
            spyObj.mockRestore();
            spyLoading.mockRestore();
            store.rows = prevRows;
        }
    });

    it("memo retains identity when unrelated runtime row events occur", () => {
        const store = sharedAgentRuntime();
        const prevRows = store.rows;
        const [rows, setRows] = createSignal([
            { id: "agent-1", block_id: "signed-out-block", state: "signed_out" as const },
            { id: "agent-2", block_id: "running-block", state: "running" as const },
        ]);
        const spyObj = vi.spyOn(MOS, "getMuxObjectAtom").mockImplementation(
            ((oref: string) => () => {
                const id = oref.replace("block:", "");
                return { block_id: id, meta: { agentName: "Agent", agentId: id } } as any;
            }) as typeof MOS.getMuxObjectAtom
        );
        const spyLoading = vi.spyOn(MOS, "getMuxObjectLoadingAtom").mockImplementation(
            (() => () => false) as typeof MOS.getMuxObjectLoadingAtom
        );

        try {
            (store as any).rows = rows;
            const first = openAgentBlockIds();
            expect(first).toEqual(["signed-out-block"]);

            // Simulate an event on another agent changing runtime rows array reference
            setRows([
                { id: "agent-1", block_id: "signed-out-block", state: "signed_out" as const },
                { id: "agent-2", block_id: "running-block", state: "idle" as any },
            ]);

            const second = openAgentBlockIds();
            expect(second).toBe(first);
        } finally {
            spyObj.mockRestore();
            spyLoading.mockRestore();
            store.rows = prevRows;
        }
    });
});
