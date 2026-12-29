// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { describe, expect, it, vi } from "vitest";

vi.mock("@/app/store/flash-notifications", () => ({ pushNotification: vi.fn() }));

import { refusalWords } from "./action-failed";

describe("a start or an open that srv refused, as a person reads it", () => {
    it("drops the command's name and `capacity:`, and says what to do", () => {
        expect(refusalWords("agent.start: capacity: 12 agents are running (the limit is 12), and no agent with no view is idle enough to stop for it")).toBe(
            "12 agents are running (the limit is 12), and no agent with no view is idle enough to stop for it. Stop an agent, then try again."
        );
    });

    it("names memory when memory is what refused", () => {
        expect(refusalWords("capacity: memory commit is at 93% (the limit is 90%), and this start does not stop other agents")).toBe(
            "Memory commit is at 93% (the limit is 90%), and this start does not stop other agents. Free up memory or stop an agent, then try again."
        );
    });

    it("adds no advice where srv's sentence already gives it", () => {
        expect(refusalWords("capacity: 3 agents are running (the limit is 3); none would fit. Stop some agents, or ask for fewer.")).toBe(
            "3 agents are running (the limit is 3); none would fit. Stop some agents, or ask for fewer."
        );
    });

    it("adds no advice to the memory refusal that says to free memory", () => {
        const srv = "capacity: memory commit is at 93% (the limit is 90%): about 2.0 GB has to be freed, so no agent was stopped. Free memory (close programs or stop agents), then start it again";
        expect(refusalWords(srv)).toBe(
            "Memory commit is at 93% (the limit is 90%): about 2.0 GB has to be freed, so no agent was stopped. Free memory (close programs or stop agents), then start it again."
        );
    });

    it("leaves any other reason as srv worded it, without the command's name or code", () => {
        expect(refusalWords("agent.start: claude runs in a terminal pane and has no headless mode")).toBe("claude runs in a terminal pane and has no headless mode");
        expect(refusalWords("INVALID_PROVIDER: provider can't run here")).toBe("provider can't run here");
        expect(refusalWords("EC-TIME: timeout waiting for response")).toBe("timeout waiting for response");
        expect(refusalWords("agent.start: EC-TIME: timeout")).toBe("timeout");
    });
});
