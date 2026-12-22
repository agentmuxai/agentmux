// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { cleanup, render } from "@solidjs/testing-library";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

let setting = "shadow";
vi.mock("@/app/store/global", () => ({ getSettingsKeyAtom: () => () => setting }));

import { __resetTurnGateState, noteTurnGateMarked } from "@/app/store/turn-gate-state";
import { GateChip, gateNote } from "./swarm-gate-chip";

beforeEach(() => {
    setting = "shadow";
    __resetTurnGateState();
});
afterEach(() => cleanup());

describe("gateNote", () => {
    it("says nothing while the gate is off", () => {
        expect(gateNote("off", true, "codex")).toBeNull();
    });

    it("says an agent is marked, and under which mode", () => {
        expect(gateNote("shadow", true, "claude")?.label).toBe("Marked");
        expect(gateNote("shadow", true, "claude")?.title).toContain("shadow");
        expect(gateNote("enforce", true, "claude")?.title).toContain("wait for you");
    });

    it("says an agent whose own tools the gate does not hold is MuxAPI only, and nothing of one it covers", () => {
        expect(gateNote("enforce", false, "codex")?.label).toBe("MuxAPI only");
        expect(gateNote("shadow", false, "gemini")?.label).toBe("MuxAPI only");
        expect(gateNote("shadow", false, "claude")).toBeNull();
        expect(gateNote("shadow", false, "")).toBeNull();
    });
});

describe("GateChip", () => {
    it("shows the chip of a marked agent and drops it when the mark is lifted", () => {
        const { queryByTestId } = render(() => <GateChip blockId="w" provider="claude" />);
        expect(queryByTestId("swarm-gate-chip")).toBeNull();
        noteTurnGateMarked("w", true);
        expect(queryByTestId("swarm-gate-chip")?.textContent).toBe("Marked");
        noteTurnGateMarked("w", false);
        expect(queryByTestId("swarm-gate-chip")).toBeNull();
    });
});
