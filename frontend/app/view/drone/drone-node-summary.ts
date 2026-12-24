// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// What a Drone step says about itself on the canvas: its label, and the one line of summary under its header. Plain functions
// of a node, so each has a test of its own.

import { abbreviateText } from "@/util/format-text";

import { moreSummary } from "./drone-more-fields";
import type { FlowNode } from "./drone-types";

export const truncate = (s: string, max = 40): string => abbreviateText(s, max);

export interface AgentRefShape {
    identityId: string;
    // Persisted key. Mirrors Rust `AgentRef.memory_id` under `#[serde(rename_all = "camelCase")]`
    // (crates/srv-core/src/agents/types.rs) — the executor deserializes this object, so the
    // key is wire/persisted, not a local name (spec §4). Do not rename with the locals.
    memoryId: string;
    instanceName: string;
    workingDirectory: string;
}

export function readAgentRef(n: FlowNode): AgentRefShape {
    const raw = n.data["agent_ref"] as Partial<AgentRefShape> | undefined;
    if (raw && typeof raw === "object") {
        return {
            identityId: raw.identityId ?? "",
            memoryId: raw.memoryId ?? "",
            instanceName: raw.instanceName ?? "",
            workingDirectory: raw.workingDirectory ?? "",
        };
    }
    // Legacy pre-#835 nodes persisted `forge_agent_id`. Phase 1.5 PR 2
    // (#834) wired the executor to read `agent_ref` only — a legacy
    // node now launches blank claude. Surface that explicitly rather
    // than silently coercing the old id into anything.
    const legacy = n.data["forge_agent_id"];
    if (typeof legacy === "string" && legacy.length > 0) {
        console.warn(
            `[drone] Agent block ${n.id} uses legacy forge_agent_id="${legacy}"; re-pick identity/memory after PR 3.`,
        );
    }
    return { identityId: "", memoryId: "", instanceName: "", workingDirectory: "" };
}

/** The label the person or an agent gave a step, shown on the canvas in place of the kind's name; empty when it has none. */
export function nodeLabel(n: FlowNode): string {
    const label = n.data["label"];
    return typeof label === "string" ? label.trim() : "";
}

export function nodeSummary(n: FlowNode): string {
    switch (n.data.kind) {
        case "agent":
            return truncate((n.data["task"] as string) ?? "");
        case "message":
            return `to ${(n.data["to"] as string) || "<no one>"} · ${truncate((n.data["body"] as string) ?? "")}`;
        case "task": {
            const noteTask = n.data["note_task"];
            if (typeof noteTask === "number" || (typeof noteTask === "string" && noteTask.trim() !== "")) {
                return `note on task ${String(noteTask).trim()} · ${truncate((n.data["note"] as string) ?? "")}`;
            }
            return truncate((n.data["title"] as string) || "<no title>");
        }
        case "notify":
            return truncate((n.data["title"] as string) || "<no title>");
        case "mark_gate":
            return `${(n.data["gate"] as string) || "<no gate>"} ${(n.data["state"] as string) || "failed"} · task ${truncate(String(n.data["task"] ?? ""))}`;
        case "spawn":
            return `of ${(n.data["leader"] as string) || "<no one>"} · ${truncate((n.data["brief"] as string) ?? "")}`;
        case "app_query": {
            const query = (n.data["query"] as string) || "muxbus";
            if (query === "agent") return `agent ${(n.data["agent"] as string) || "<no one>"}`;
            if (query === "jobs" && n.data["job"]) return `jobs of ${n.data["job"] as string}`;
            if (query === "memory") return `memory ${(n.data["entry"] as string) || "<no entry>"}`;
            if (query === "presence") {
                const where = [n.data["repo"], n.data["path"], n.data["branch"]].filter((v) => typeof v === "string" && v.trim() !== "").join(" ");
                return `who is on ${where || "<nothing>"}`;
            }
            return query;
        }
        case "api":
            return `${(n.data["method"] as string) ?? "GET"} ${truncate((n.data["url"] as string) ?? "")}`;
        case "condition":
            return `if ${truncate((n.data["expr"] as string) ?? "")}`;
        case "once":
            return `once ${truncate((n.data["key"] as string) ?? "")}`;
        case "approval":
            return truncate((n.data["title"] as string) ?? "");
        case "response":
            return truncate((n.data["template"] as string) ?? "<empty>");
        case "variables": {
            const entries = (n.data["entries"] as Array<{ name: string }> | undefined) ?? [];
            return entries.length > 0
                ? entries.map((e) => e.name).join(", ")
                : "<no entries>";
        }
        default:
            return moreSummary(n);
    }
}
