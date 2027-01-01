// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** `tabIdleOf`: an agent tab's hover card says "Idle" only for an agent that can start a turn. */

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

import { tabIdleOf } from "./pane-chrome-hooks";

describe("tabIdleOf", () => {
    beforeEach(() => {
        h.meta = { view: "agent" };
        h.state = undefined;
    });

    it("is idle when nothing says otherwise", () => {
        expect(tabIdleOf("blk")).toBe(true);
        h.state = "idle";
        expect(tabIdleOf("blk")).toBe(true);
    });

    it("is not idle when srv says signed out, though the block stores no failure", () => {
        h.meta = { view: "agent", "agent:launch_blocked": "sign_in" };
        h.state = "signed_out";
        expect(tabIdleOf("blk")).toBe(false);
    });

    it("is not idle at a launch that stopped at sign-in with nothing running, which srv calls stopped", () => {
        h.meta = { view: "agent", "agent:launch_blocked": "sign_in" };
        h.state = "stopped";
        expect(tabIdleOf("blk")).toBe(false);
    });

    it("is not idle when srv says out of quota", () => {
        h.state = "limited";
        expect(tabIdleOf("blk")).toBe(false);
    });

    it("is not idle when srv says the agent was stopped or crashed", () => {
        h.state = "stopped";
        expect(tabIdleOf("blk")).toBe(false);
        h.state = "error";
        expect(tabIdleOf("blk")).toBe(false);
    });

    it("does not trust the launch mark alone, which can outlive the sign-in", () => {
        h.meta = { view: "agent", "agent:launch_blocked": "sign_in" };
        h.state = "idle";
        expect(tabIdleOf("blk")).toBe(true);
    });
});
