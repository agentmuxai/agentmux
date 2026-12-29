// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { cleanup, render, screen } from "@solidjs/testing-library";
import { createRoot } from "solid-js";
import { afterEach, describe, expect, it, vi } from "vitest";

const started = vi.fn();
vi.mock("@/app/notification/waiting-for-you", () => ({
    startWaitingForYou: (...a: unknown[]) => started(...a),
    endWaitingForYou: vi.fn(),
}));
vi.mock("@/app/store/global", () => ({ MOS: { getMuxObjectAtom: () => () => ({ oid: "pane" }) } }));

import { __resetJektWaitState, noteJektWait } from "@/app/store/jekt-wait-state";
import { __resetPaneRequests, paneRequests } from "@/app/store/pane-requests";
import { PaneRequestDock } from "../pane-requests/PaneRequestDock";
import { __resetJektWaitingNotes, useJektWaitingForLeader } from "./useJektWaitingForLeader";

afterEach(() => {
    cleanup();
    __resetJektWaitingNotes();
    __resetPaneRequests();
    __resetJektWaitState();
    started.mockClear();
});

const mount = (blockId: string) =>
    createRoot((dispose) => {
        useJektWaitingForLeader(blockId);
        return dispose;
    });

describe("useJektWaitingForLeader", () => {
    it("says the pane waits for its leader, by name, and asks nothing of the person", () => {
        mount("w1");
        expect(paneRequests.of("w1")).toEqual([]);
        noteJektWait({ block_id: "w1", led: ["m1", "m2"], waiting: 2, lead: "AgentY", raised: [], collided: [], failed: [] });
        expect(paneRequests.of("w1")).toHaveLength(1);
        render(() => <PaneRequestDock blockId="w1" />);
        expect(screen.getByText("Waiting for your leader (AgentY)")).toBeTruthy();
        expect(screen.getByText("2 sensitive messages wait for them.")).toBeTruthy();
        // No wait is registered for the person: no tone, badge or notification.
        expect(started).not.toHaveBeenCalled();
    });

    it("goes when the leader has answered or raised the messages", () => {
        mount("w2");
        noteJektWait({ block_id: "w2", led: ["m1"], waiting: 1, lead: "AgentY", raised: [], collided: [], failed: [] });
        expect(paneRequests.of("w2")).toHaveLength(1);
        noteJektWait({ block_id: "w2", led: ["m1"], waiting: 0, lead: "", raised: [], collided: [], failed: [] });
        expect(paneRequests.of("w2")).toEqual([]);
    });

    it("keeps one note for a pane, and leaves another pane alone", () => {
        mount("w3");
        mount("w4");
        noteJektWait({ block_id: "w3", led: ["m1"], waiting: 1, lead: "AgentY", raised: [], collided: [], failed: [] });
        noteJektWait({ block_id: "w3", led: ["m1", "m2"], waiting: 2, lead: "AgentY", raised: [], collided: [], failed: [] });
        expect(paneRequests.of("w3")).toHaveLength(1);
        expect(paneRequests.of("w4")).toEqual([]);
    });
});
