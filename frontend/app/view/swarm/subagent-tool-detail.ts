// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { toolDetail } from "@/app/agent-model/tool-descriptors";

/**
 * A subagent tool call's detail line: the agent pane's own header detail
 * (`toolDetail`), so both show the same thing for the same call. A tool with
 * no detail shows its input as compact JSON instead, since this feed has
 * nothing else to show for it.
 */
export function subagentToolDetail(name: string, input: unknown): string {
    if (input == null) return "";
    const params = typeof input === "object" && !Array.isArray(input) ? (input as Record<string, unknown>) : undefined;
    const detail = toolDetail(name, params);
    return typeof detail === "string" && detail ? detail : JSON.stringify(input);
}
