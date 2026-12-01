// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Memory → Dreams: the record, newest first; one dream opens to what it proposes per file, and a ready dream is applied
// or rejected there, an applied one reverted. Opening a dream only reads.

import { cleanup, fireEvent, render, screen, waitFor } from "@solidjs/testing-library";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const rpc = vi.hoisted(() => ({
    DreamsListCommand: vi.fn(),
    DreamGetCommand: vi.fn(),
    DreamApplyCommand: vi.fn(),
    DreamRejectCommand: vi.fn(),
    DreamRevertCommand: vi.fn(),
    ListAgentDefinitionsCommand: vi.fn(),
}));
vi.mock("@/app/store/rpc-api", () => ({ RpcApi: rpc }));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));
vi.mock("@/app/store/mps", () => ({ onMuxEvent: vi.fn(() => () => {}), muxEventSubscribe: vi.fn(() => () => {}) }));

import { DreamsManager } from "./dreams-manager";

function dream(over: Record<string, unknown> = {}) {
    return {
        id: "d1",
        memory_kind: "personal",
        agent_id: "agent-1",
        trigger_kind: "nightly",
        state: "ready",
        hold_reason: "",
        error: "",
        model: "",
        account_id: "",
        requested_by: "",
        read_set: "[]",
        caps_hit: "[]",
        input_tokens: 0,
        output_tokens: 0,
        cost_usd: 0,
        cost_known: false,
        created_at_ms: 1_700_000_000_000,
        started_at_ms: null,
        ended_at_ms: null,
        decided_at_ms: null,
        decided_by: "",
        ...over,
    };
}

function op(over: Record<string, unknown> = {}) {
    return {
        id: "o1",
        seq: 0,
        op: "rewrite",
        filename: "notes.md",
        merged_from: "[]",
        base_hash: "h",
        base_text: "keep\nold line",
        new_text: "keep\nnew line",
        reason: "the old line is stale",
        evidence: "[]",
        flags: "[]",
        applied_version_id: "",
        ...over,
    };
}

beforeEach(() => {
    Object.values(rpc).forEach((f) => f.mockReset().mockResolvedValue(undefined));
    rpc.ListAgentDefinitionsCommand.mockResolvedValue([{ id: "agent-1", name: "Wren", slug: "wren" }]);
});
afterEach(() => cleanup());

describe("Memory → Dreams", () => {
    it("says so when there are no dreams", async () => {
        rpc.DreamsListCommand.mockResolvedValue({ dreams: [] });
        render(() => <DreamsManager />);
        expect(await screen.findByText(/No dreams yet/)).toBeTruthy();
    });

    it("lists each dream with whose memory, what started it and its state", async () => {
        rpc.DreamsListCommand.mockResolvedValue({
            dreams: [
                dream(),
                dream({ id: "d2", memory_kind: "global", agent_id: "", trigger_kind: "built_up", state: "held", hold_reason: "typing" }),
                dream({ id: "d3", state: "applied", input_tokens: 4000, output_tokens: 300, cost_known: true, cost_usd: 0.0043 }),
            ],
        });
        render(() => <DreamsManager />);
        expect((await screen.findAllByText("Wren")).length).toBe(2);
        expect(screen.getByText("Global Memory")).toBeTruthy();
        expect(screen.getByText("Ready for review")).toBeTruthy();
        expect(screen.getByText("Memory built up")).toBeTruthy();
        expect(screen.getByText("Held: you were typing")).toBeTruthy();
        expect(screen.getByText("$0.0043")).toBeTruthy();
        expect(rpc.DreamsListCommand).toHaveBeenCalledWith({}, { limit: 50 });
    });

    it("shows a hold reason it does not know as it was recorded", async () => {
        rpc.DreamsListCommand.mockResolvedValue({ dreams: [dream({ state: "held", hold_reason: "waiting for the moon" })] });
        render(() => <DreamsManager />);
        expect(await screen.findByText("waiting for the moon")).toBeTruthy();
    });

    it("opens a dream to its proposals with the change drawn, and decides nothing by itself", async () => {
        rpc.DreamsListCommand.mockResolvedValue({ dreams: [dream()] });
        rpc.DreamGetCommand.mockResolvedValue({ dream: dream(), ops: [op({ flags: '["unsupported"]' })] });
        render(() => <DreamsManager />);
        fireEvent.click(await screen.findByRole("button", { name: /Wren/ }));
        expect(await screen.findByText("notes.md")).toBeTruthy();
        expect(screen.getByText("the old line is stale")).toBeTruthy();
        expect(screen.getByText("unsupported")).toBeTruthy();
        expect(screen.getByText("- old line")).toBeTruthy();
        expect(screen.getByText("+ new line")).toBeTruthy();
        expect(rpc.DreamGetCommand).toHaveBeenCalledWith({}, { id: "d1" });
        const called = Object.keys(rpc).filter((k) => rpc[k as keyof typeof rpc].mock.calls.length > 0);
        expect(called.sort()).toEqual(["DreamGetCommand", "DreamsListCommand", "ListAgentDefinitionsCommand"]);
    });

    it("loads the next page from the last dream's time and id", async () => {
        const full = Array.from({ length: 50 }, (_, i) => dream({ id: `d${i}`, created_at_ms: 1000 - i }));
        rpc.DreamsListCommand
            .mockResolvedValueOnce({ dreams: full })
            .mockResolvedValueOnce({ dreams: [dream({ id: "last", created_at_ms: 1 })] });
        render(() => <DreamsManager />);
        fireEvent.click(await screen.findByRole("button", { name: "Load more" }));
        await waitFor(() => expect(rpc.DreamsListCommand).toHaveBeenCalledTimes(2));
        expect(rpc.DreamsListCommand).toHaveBeenLastCalledWith({}, { limit: 50, before_ms: 951, before_id: "d49" });
        await waitFor(() => expect(screen.queryByRole("button", { name: "Load more" })).toBeNull());
    });

    it("says why the record could not be read", async () => {
        rpc.DreamsListCommand.mockRejectedValue(new Error("FORBIDDEN: only the person reads the record"));
        render(() => <DreamsManager />);
        expect(await screen.findByText(/FORBIDDEN: only the person reads the record/)).toBeTruthy();
    });

    async function open(d: Record<string, unknown>, ops = [op()]) {
        rpc.DreamsListCommand.mockResolvedValue({ dreams: [d] });
        rpc.DreamGetCommand.mockResolvedValue({ dream: d, ops });
        render(() => <DreamsManager />);
        fireEvent.click(await screen.findByRole("button", { name: /Wren|Global/ }));
        await screen.findByText("notes.md");
    }

    it("applies a ready dream, moves its row to Applied and reads the dream again", async () => {
        await open(dream());
        rpc.DreamApplyCommand.mockResolvedValue({ state: "applied", steps: 1, stale: [] });
        fireEvent.click(screen.getByRole("button", { name: "Apply" }));
        await waitFor(() => expect(rpc.DreamApplyCommand).toHaveBeenCalledWith({}, { id: "d1" }));
        expect(await screen.findByText("Applied")).toBeTruthy();
        await waitFor(() => expect(rpc.DreamGetCommand).toHaveBeenCalledTimes(2));
        expect(screen.queryByRole("button", { name: "Apply" })).toBeNull();
        expect(screen.getByRole("button", { name: "Revert" })).toBeTruthy();
    });

    it("rejects a ready dream, and reverts an applied one", async () => {
        await open(dream());
        rpc.DreamRejectCommand.mockResolvedValue({ state: "rejected", steps: 0, stale: [] });
        fireEvent.click(screen.getByRole("button", { name: "Reject" }));
        await waitFor(() => expect(rpc.DreamRejectCommand).toHaveBeenCalledWith({}, { id: "d1" }));
        expect(await screen.findByText("Rejected")).toBeTruthy();
        expect(screen.queryByRole("button", { name: "Reject" })).toBeNull();
        cleanup();
        await open(dream({ state: "applied" }));
        rpc.DreamRevertCommand.mockResolvedValue({ state: "reverted", steps: 1, stale: [] });
        fireEvent.click(screen.getByRole("button", { name: "Revert" }));
        await waitFor(() => expect(rpc.DreamRevertCommand).toHaveBeenCalledWith({}, { id: "d1" }));
        expect(await screen.findByText("Reverted")).toBeTruthy();
    });

    it("names the files that stopped an apply and leaves the dream as it was", async () => {
        await open(dream());
        rpc.DreamApplyCommand.mockResolvedValue({ state: "ready", steps: 0, stale: ["notes.md", "b.md"] });
        fireEvent.click(screen.getByRole("button", { name: "Apply" }));
        expect(await screen.findByText(/Nothing was changed.*notes.md, b.md/)).toBeTruthy();
        expect(screen.getByText("Ready for review")).toBeTruthy();
        expect(screen.getByRole("button", { name: "Apply" })).toBeTruthy();
    });

    it("says why a decision failed", async () => {
        await open(dream());
        rpc.DreamApplyCommand.mockRejectedValue(new Error("dream.apply: the dream is held, not ready for review"));
        fireEvent.click(screen.getByRole("button", { name: "Apply" }));
        expect(await screen.findByText(/Couldn't apply this dream: dream.apply: the dream is held/)).toBeTruthy();
    });

    it("offers a Global Memory dream only Reject, and a held or failed dream nothing", async () => {
        await open(dream({ memory_kind: "global", agent_id: "" }));
        expect(screen.getByRole("button", { name: "Reject" })).toBeTruthy();
        expect(screen.queryByRole("button", { name: "Apply" })).toBeNull();
        cleanup();
        await open(dream({ state: "held", hold_reason: "typing" }));
        expect(screen.queryByRole("button", { name: "Reject" })).toBeNull();
        expect(screen.queryByRole("button", { name: "Apply" })).toBeNull();
    });

    it("says so when the dream cannot be read again after a decision", async () => {
        await open(dream());
        rpc.DreamApplyCommand.mockResolvedValue({ state: "applied", steps: 1, stale: [] });
        rpc.DreamGetCommand.mockRejectedValueOnce(new Error("store: busy"));
        fireEvent.click(screen.getByRole("button", { name: "Apply" }));
        expect(await screen.findByText(/Couldn't load the Dreams record: store: busy/)).toBeTruthy();
        expect(screen.getByText("Applied")).toBeTruthy();
    });
});
