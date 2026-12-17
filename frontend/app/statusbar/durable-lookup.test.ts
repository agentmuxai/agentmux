// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Whether a pane named by a row still exists: there until srv says its block is gone, wherever the pane is.

import { describe, expect, it, vi } from "vitest";

vi.mock("@/app/store/agent-runtime-live", () => ({ sharedAgentRuntime: () => ({ rows: () => [{ agent_id: "ann" }] }) }));
vi.mock("@/store/mos", () => ({ callBackendService: vi.fn(), makeORef: (a: string, b: string) => a + ":" + b }));
import { checkPaneTargets, isNotFound, liveTargets } from "./durable-lookup";

describe("liveTargets", () => {
    it("has a pane until srv says it is gone, and has it again when srv has it", async () => {
        expect(liveTargets.paneExists("p1")).toBe(true);
        await checkPaneTargets(["p1", "p2"], async (id) => id !== "p1");
        expect(liveTargets.paneExists("p1")).toBe(false);
        expect(liveTargets.paneExists("p2")).toBe(true);
        await checkPaneTargets(["p1"], async () => true);
        expect(liveTargets.paneExists("p1")).toBe(true);
    });

    it("asks about each pane once and leaves the others as they were", async () => {
        await checkPaneTargets(["a"], async () => false);
        const probe = vi.fn(async () => true);
        await checkPaneTargets(["b", "b", "b"], probe);
        expect(probe).toHaveBeenCalledTimes(1);
        expect(liveTargets.paneExists("a")).toBe(false);
    });

    it("finds an agent on the roster", () => {
        expect(liveTargets.agentExists("ann")).toBe(true);
        expect(liveTargets.agentExists("bob")).toBe(false);
    });
});

describe("isNotFound", () => {
    it("is true for the answer srv gives for an object it does not have, and not for a failure to reach it", () => {
        expect(isNotFound(new Error("not found: block:abc"))).toBe(true);
        expect(isNotFound("Not Found: block:abc")).toBe(true);
        expect(isNotFound(new Error("Failed to fetch"))).toBe(false);
    });
});
