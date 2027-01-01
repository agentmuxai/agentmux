// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** `tabAgentStateOf`: an agent tab's hover card reports its resting runtime state. */

import { beforeEach, describe, expect, it, vi } from "vitest";

const h = vi.hoisted(() => ({
    meta: {} as Record<string, unknown>,
    state: undefined as string | undefined,
}));

vi.mock("@/app/store/global", async (importOriginal) => {
    const actual = await importOriginal<typeof import("@/app/store/global")>();
    return {
        ...actual,
        MOS: { ...actual.MOS, getMuxObjectAtom: () => () => ({ meta: h.meta }) },
    };
});
vi.mock("@/app/store/agent-runtime-live", () => ({
    sharedAgentRuntime: () => ({ rowOfBlock: () => (h.state ? { state: h.state } : undefined), rows: () => [] }),
}));
vi.mock("@/app/view/swarm/swarm-model-facts", () => ({
    restingState: () => (h.state === "stopped" ? "stopped" : h.state === "error" ? "crashed" : null),
}));

import { tabAgentStateOf } from "./pane-chrome-hooks";

describe("tabAgentStateOf", () => {
    beforeEach(() => {
        h.meta = { view: "agent" };
        h.state = undefined;
    });

    it("is idle when nothing says otherwise", () => {
        expect(tabAgentStateOf("blk")).toBe("idle");
        h.state = "idle";
        expect(tabAgentStateOf("blk")).toBe("idle");
    });

    it("is not idle when srv says signed out, though the block stores no failure", () => {
        h.meta = { view: "agent", "agent:launch_blocked": "sign_in" };
        h.state = "signed_out";
        expect(tabAgentStateOf("blk")).toBeNull();
    });

    it("is not idle at a launch that stopped at sign-in with nothing running, which srv calls stopped", () => {
        h.meta = { view: "agent", "agent:launch_blocked": "sign_in" };
        h.state = "stopped";
        expect(tabAgentStateOf("blk")).toBeNull();
    });

    it("is not idle when srv says out of quota", () => {
        h.state = "limited";
        expect(tabAgentStateOf("blk")).toBeNull();
    });

    it("reports stopped or crashed when srv says so", () => {
        h.state = "stopped";
        expect(tabAgentStateOf("blk")).toBe("stopped");
        h.state = "error";
        expect(tabAgentStateOf("blk")).toBe("crashed");
    });

    it("does not trust the launch mark alone, which can outlive the sign-in", () => {
        h.meta = { view: "agent", "agent:launch_blocked": "sign_in" };
        h.state = "idle";
        expect(tabAgentStateOf("blk")).toBe("idle");
    });
});
