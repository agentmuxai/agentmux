// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { sharedAgentRuntime } from "./agent-runtime-live";

/** What srv says of an agent once it has no turn: stopped, crashed, or neither. */
export function restingState(blockId: string): "stopped" | "crashed" | null {
    try {
        const state = sharedAgentRuntime().rowOfBlock(blockId)?.state;
        if (state === "stopped") return "stopped";
        return state === "error" ? "crashed" : null;
    } catch {
        return null;
    }
}
