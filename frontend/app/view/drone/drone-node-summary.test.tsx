// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Unit tests for Drone step canvas labels, agent references, and node summaries across all step kinds.
 */

import { describe, expect, it, vi } from "vitest";

vi.mock("@/app/store/rpc-api", () => ({ RpcApi: {} }));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));

import {
    nodeLabel,
    nodeSummary,
    readAgentRef,
    truncate,
} from "./drone-node-summary";
import type { FlowNode } from "./drone-types";

const node = (data: Record<string, unknown>, id = "n1"): FlowNode =>
    ({ id, position: { x: 0, y: 0 }, data }) as FlowNode;

describe("truncate", () => {
    it("returns short strings untouched and abbreviates strings longer than max", () => {
        expect(truncate("short text")).toBe("short text");
        const longText = "a".repeat(50);
        const res = truncate(longText, 10);
        expect(res.length).toBeLessThanOrEqual(10);
        expect(res).toContain("…");
    });
});

describe("readAgentRef", () => {
    it("extracts agent_ref properties when present", () => {
        const n = node({
            agent_ref: {
                identityId: "id-1",
                memoryId: "mem-1",
                instanceName: "Inst1",
                workingDirectory: "/work/dir",
            },
        });
        expect(readAgentRef(n)).toEqual({
            identityId: "id-1",
            memoryId: "mem-1",
            instanceName: "Inst1",
            workingDirectory: "/work/dir",
        });
    });

    it("falls back to empty strings for missing agent_ref fields", () => {
        const n = node({ agent_ref: { identityId: "id-2" } });
        expect(readAgentRef(n)).toEqual({
            identityId: "id-2",
            memoryId: "",
            instanceName: "",
            workingDirectory: "",
        });
    });

    it("returns empty strings when agent_ref is explicitly null without throwing", () => {
        const n = node({ agent_ref: null });
        expect(readAgentRef(n)).toEqual({
            identityId: "",
            memoryId: "",
            instanceName: "",
            workingDirectory: "",
        });
    });

    it("falls back to empty string when agent_ref is missing identityId", () => {
        const n = node({ agent_ref: { memoryId: "m" } });
        expect(readAgentRef(n)).toEqual({
            identityId: "",
            memoryId: "m",
            instanceName: "",
            workingDirectory: "",
        });
    });

    it("warns when legacy forge_agent_id is present and agent_ref is absent, but ignores empty forge_agent_id", () => {
        const warnSpy = vi.spyOn(console, "warn").mockImplementation(() => {});
        const nEmpty = node({ forge_agent_id: "" });
        expect(readAgentRef(nEmpty)).toEqual({ identityId: "", memoryId: "", instanceName: "", workingDirectory: "" });
        expect(warnSpy).not.toHaveBeenCalled();

        const n = node({ forge_agent_id: "forge-123" }, "node-legacy");
        const res = readAgentRef(n);
        expect(res).toEqual({ identityId: "", memoryId: "", instanceName: "", workingDirectory: "" });
        expect(warnSpy).toHaveBeenCalledWith(
            expect.stringContaining('uses legacy forge_agent_id="forge-123"')
        );
        warnSpy.mockRestore();
    });

    it("returns empty strings when neither agent_ref nor legacy id exists", () => {
        const n = node({});
        expect(readAgentRef(n)).toEqual({
            identityId: "",
            memoryId: "",
            instanceName: "",
            workingDirectory: "",
        });
    });
});

describe("nodeLabel", () => {
    it("returns trimmed label string when label is provided", () => {
        expect(nodeLabel(node({ label: "  Build Step  " }))).toBe("Build Step");
    });

    it("returns empty string when label is missing or not a string", () => {
        expect(nodeLabel(node({}))).toBe("");
        expect(nodeLabel(node({ label: null }))).toBe("");
        expect(nodeLabel(node({ label: 123 }))).toBe("");
    });
});

describe("nodeSummary", () => {
    it("shows an Agent step's task and names no agent, since the step runs none", () => {
        expect(nodeSummary(node({ kind: "agent", task: "Check the build", agent_ref: { instanceName: "Nia" } }))).toBe("Check the build");
        expect(nodeSummary(node({ kind: "agent" }))).toBe("");
    });

    it("summarizes message step with recipient and body, or <no one>", () => {
        expect(nodeSummary(node({ kind: "message", to: "Alice", body: "Hello" }))).toBe("to Alice · Hello");
        expect(nodeSummary(node({ kind: "message", body: "Ping" }))).toBe("to <no one> · Ping");
        expect(nodeSummary(node({ kind: "message" }))).toBe("to <no one> · ");
    });

    it("shows a Task block that adds a note as a note, and a cleared note field as a task again", () => {
        expect(nodeSummary(node({ kind: "task", title: "Nightly red", note_task: "12", note: "again" }))).toBe("note on task 12 · again");
        expect(nodeSummary(node({ kind: "task", title: "Nightly red", note_task: 12, note: "again" }))).toBe("note on task 12 · again");
        expect(nodeSummary(node({ kind: "task", title: "Nightly red", note_task: "  12  ", note: "again" }))).toBe("note on task 12 · again");
        expect(nodeSummary(node({ kind: "task", title: "Nightly red", note_task: 12 }))).toBe("note on task 12 · ");
        expect(nodeSummary(node({ kind: "task", title: "Nightly red", note_task: "  ", note: "again" }))).toBe("Nightly red");
        expect(nodeSummary(node({ kind: "task", title: "Nightly red" }))).toBe("Nightly red");
        expect(nodeSummary(node({ kind: "task" }))).toBe("<no title>");
    });

    it("summarizes notify step with title or <no title>", () => {
        expect(nodeSummary(node({ kind: "notify", title: "Alert" }))).toBe("Alert");
        expect(nodeSummary(node({ kind: "notify" }))).toBe("<no title>");
    });

    it("summarizes spawn step with leader and brief or <no one>", () => {
        expect(nodeSummary(node({ kind: "spawn", leader: "Supervisor", brief: "Start workers" }))).toBe("of Supervisor · Start workers");
        expect(nodeSummary(node({ kind: "spawn", brief: "Solo run" }))).toBe("of <no one> · Solo run");
        expect(nodeSummary(node({ kind: "spawn" }))).toBe("of <no one> · ");
    });

    it("names the Memory entry an App query reads, or says there is none", () => {
        expect(nodeSummary(node({ kind: "app_query", query: "memory", entry: "Release rules" }))).toBe("memory Release rules");
        expect(nodeSummary(node({ kind: "app_query", query: "memory" }))).toBe("memory <no entry>");
    });

    it("says what a presence query looks at, leaving out the filters that are empty", () => {
        expect(nodeSummary(node({ kind: "app_query", query: "presence", repo: "a/b", branch: " ", path: "src" }))).toBe("who is on a/b src");
        expect(nodeSummary(node({ kind: "app_query", query: "presence" }))).toBe("who is on <nothing>");
    });

    it("summarizes app_query for agent, jobs, and default query fallbacks", () => {
        expect(nodeSummary(node({ kind: "app_query", query: "agent", agent: "clamk" }))).toBe("agent clamk");
        expect(nodeSummary(node({ kind: "app_query", query: "agent" }))).toBe("agent <no one>");
        expect(nodeSummary(node({ kind: "app_query", query: "jobs", job: "compile" }))).toBe("jobs of compile");
        expect(nodeSummary(node({ kind: "app_query", query: "jobs" }))).toBe("jobs");
        expect(nodeSummary(node({ kind: "app_query", query: "custom" }))).toBe("custom");
        expect(nodeSummary(node({ kind: "app_query" }))).toBe("muxbus");
    });

    it("summarizes api step with method and url", () => {
        expect(nodeSummary(node({ kind: "api", method: "POST", url: "https://api.test/run" }))).toBe("POST https://api.test/run");
        expect(nodeSummary(node({ kind: "api", url: "https://api.test/get" }))).toBe("GET https://api.test/get");
        expect(nodeSummary(node({ kind: "api" }))).toBe("GET ");
    });

    it("summarizes condition step with expression", () => {
        expect(nodeSummary(node({ kind: "condition", expr: "status == 200" }))).toBe("if status == 200");
        expect(nodeSummary(node({ kind: "condition" }))).toBe("if ");
    });

    it("summarizes once step with key", () => {
        expect(nodeSummary(node({ kind: "once", key: "daily-run" }))).toBe("once daily-run");
        expect(nodeSummary(node({ kind: "once" }))).toBe("once ");
    });

    it("summarizes approval step with title", () => {
        expect(nodeSummary(node({ kind: "approval", title: "Approve deploy" }))).toBe("Approve deploy");
        expect(nodeSummary(node({ kind: "approval" }))).toBe("");
    });

    it("summarizes response step with template or <empty>", () => {
        expect(nodeSummary(node({ kind: "response", template: "Done" }))).toBe("Done");
        expect(nodeSummary(node({ kind: "response" }))).toBe("<empty>");
    });

    it("summarizes variables step with entry names or <no entries>", () => {
        expect(nodeSummary(node({ kind: "variables", entries: [{ name: "A" }, { name: "B" }] }))).toBe("A, B");
        expect(nodeSummary(node({ kind: "variables", entries: [] }))).toBe("<no entries>");
        expect(nodeSummary(node({ kind: "variables" }))).toBe("<no entries>");
    });

    it("falls back to moreSummary for other node kinds", () => {
        expect(nodeSummary(node({ kind: "unknown_kind" }))).toBe("");
    });
});
