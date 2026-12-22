// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Mind → Pollination: whether it is on, the offers between agents newest first with how each ended, an offer opened to what
// it said, and the undo that puts both sides back.

import { cleanup, fireEvent, render, screen, waitFor } from "@solidjs/testing-library";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const setting = vi.hoisted(() => ({ enabled: false }));
const rpc = vi.hoisted(() => ({ PollinationCommand: vi.fn(), DreamRevertCommand: vi.fn() }));
const openMemory = vi.hoisted(() => vi.fn());
vi.mock("@/app/store/section-panes", () => ({ openMemory }));
vi.mock("@/app/store/global", async (orig) => ({
    ...(await orig<object>()),
    getSettingsKeyAtom: (key: string) => () => (key === "pollination:enabled" ? setting.enabled : undefined),
}));
vi.mock("@/app/store/rpc-api", () => ({ RpcApi: rpc }));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));

import { PollinationTab } from "./pollination-tab";

function offer(id: string, over: Record<string, unknown> = {}) {
    return {
        id,
        source_agent: "src",
        source_name: "Korp",
        receiver_agent: "rcv",
        receiver_name: "Rafe",
        source_note: "cache.md",
        kind: "fact",
        intent: "share",
        reason: "it is about their area",
        text: "---\nname: cache\n---\nClean the cache weekly.\n",
        state: "offered",
        outcome_reason: "",
        receipt: "",
        receiver_dream_id: "",
        receiver_op_id: "",
        pointer_dream_id: "",
        pointer_op_id: "",
        created_at_ms: 1_700_000_000_000,
        decided_at_ms: 0,
        expires_at_ms: 1_702_000_000_000,
        ...over,
    };
}

const kept = offer("o-kept", {
    source_note: "build.md",
    state: "accepted",
    intent: "hand_over",
    receipt: "build-kept.md:abc123",
    receiver_dream_id: "d1",
    receiver_op_id: "d1-op0",
    pointer_dream_id: "d2",
    pointer_op_id: "d2-op0",
    decided_at_ms: 1_700_000_100_000,
});
const declined = offer("o-declined", { state: "declined", outcome_reason: "not my area" });
const open = offer("o-open");

beforeEach(() => {
    setting.enabled = false;
    rpc.PollinationCommand.mockReset().mockResolvedValue({ answer: { offers: [kept, declined, open] } });
    rpc.DreamRevertCommand.mockReset().mockResolvedValue({ state: "applied", steps: 1, stale: [] });
    openMemory.mockReset();
});
afterEach(() => cleanup());

describe("Mind → Pollination", () => {
    it("says Pollination is off, names its setting and what it will do", async () => {
        render(() => <PollinationTab />);
        await screen.findByText("3 offers: 1 open, 1 kept, 1 declined");
        const line = screen.getByText(/Pollination is off/);
        expect(line).toHaveTextContent("pollination:enabled");
        expect(line).toHaveTextContent("move knowledge an agent picked up outside its specialty to the specialist who owns it");
    });

    it("says Pollination is on when the pollination:enabled setting is on", async () => {
        setting.enabled = true;
        render(() => <PollinationTab />);
        await screen.findByText("3 offers: 1 open, 1 kept, 1 declined");
        expect(screen.getByText(/Pollination is on/)).toHaveTextContent(
            "Dreams moves knowledge an agent picked up outside its specialty to the specialist who owns it"
        );
        expect(screen.queryByText(/Pollination is off/)).toBeNull();
    });

    it("reads the offers when it opens and lists them as srv sent them, with how each ended", async () => {
        render(() => <PollinationTab />);
        await screen.findAllByText("Korp → Rafe");
        expect(rpc.PollinationCommand).toHaveBeenCalledTimes(1);
        expect(rpc.PollinationCommand).toHaveBeenCalledWith({}, {});
        expect(screen.getAllByText("Korp → Rafe")).toHaveLength(3);
        expect(screen.getByText("Kept")).toBeInTheDocument();
        expect(screen.getByText("Declined")).toBeInTheDocument();
        expect(screen.getByText("Open")).toBeInTheDocument();
        expect(screen.getByText("Handed over")).toBeInTheDocument();
        // The offered text and the undo stay shut until an offer is opened.
        expect(screen.queryByText("Undo")).toBeNull();
        expect(screen.queryByText("What was offered")).toBeNull();
    });

    it("opens an offer to why it was made, what became of it and what was offered", async () => {
        render(() => <PollinationTab />);
        await screen.findAllByText("Korp → Rafe");
        fireEvent.click(screen.getByText("Declined"));
        expect(screen.getByText("Korp's reason: it is about their area")).toBeInTheDocument();
        expect(screen.getByText("Why it ended: not my area")).toBeInTheDocument();
        expect(screen.getByText("What was offered")).toBeInTheDocument();
        expect(screen.getByText(/Clean the cache weekly\./)).toBeInTheDocument();
        // A declined offer has nothing to undo.
        expect(screen.queryByText("Undo")).toBeNull();
    });

    it("says where a kept offer is held and that its source now holds a pointer, and offers the undo", async () => {
        render(() => <PollinationTab />);
        await screen.findAllByText("Korp → Rafe");
        fireEvent.click(screen.getByText("Kept"));
        expect(screen.getByText("Rafe holds it in build-kept.md")).toBeInTheDocument();
        expect(screen.getByText("Korp's note is now a pointer to it")).toBeInTheDocument();
        expect(screen.getByText("Undo")).toBeInTheDocument();
    });

    it("undoes the receiver's operation, which puts the source's note back too, and reads the offers again", async () => {
        render(() => <PollinationTab />);
        await screen.findAllByText("Korp → Rafe");
        fireEvent.click(screen.getByText("Kept"));
        fireEvent.click(screen.getByText("Undo"));
        await waitFor(() => expect(rpc.DreamRevertCommand).toHaveBeenCalledWith({}, { id: "d1", op_id: "d1-op0" }));
        await waitFor(() => expect(rpc.PollinationCommand).toHaveBeenCalledTimes(2));
    });

    it("says which files stopped an undo and changes nothing", async () => {
        rpc.DreamRevertCommand.mockResolvedValue({ state: "applied", steps: 0, stale: ["build.md"] });
        render(() => <PollinationTab />);
        await screen.findAllByText("Korp → Rafe");
        fireEvent.click(screen.getByText("Kept"));
        fireEvent.click(screen.getByText("Undo"));
        expect(await screen.findByText(/Edited since it was written: build\.md\. Nothing was undone/)).toBeInTheDocument();
        expect(rpc.PollinationCommand).toHaveBeenCalledTimes(1);
    });

    it("says an undo failed", async () => {
        rpc.DreamRevertCommand.mockRejectedValue(new Error("the pass that wrote the pointer is being decided"));
        render(() => <PollinationTab />);
        await screen.findAllByText("Korp → Rafe");
        fireEvent.click(screen.getByText("Kept"));
        fireEvent.click(screen.getByText("Undo"));
        expect(await screen.findByText(/The undo failed: the pass that wrote the pointer is being decided/)).toBeInTheDocument();
    });

    it("says so when nothing has been offered yet", async () => {
        rpc.PollinationCommand.mockResolvedValue({ answer: { offers: [] } });
        render(() => <PollinationTab />);
        expect(await screen.findByText("Nothing has been offered between agents yet.")).toBeInTheDocument();
    });

    it("says the offers could not be read, and Refresh reads them again", async () => {
        rpc.PollinationCommand.mockRejectedValueOnce(new Error("no store"));
        render(() => <PollinationTab />);
        expect(await screen.findByText("The offers could not be read: no store")).toBeInTheDocument();
        fireEvent.click(screen.getByText("Refresh"));
        await screen.findAllByText("Korp → Rafe");
        expect(rpc.PollinationCommand).toHaveBeenCalledTimes(2);
        expect(screen.queryByText(/could not be read/)).toBeNull();
    });
});

function proposal(id: string, over: Record<string, unknown> = {}) {
    return {
        dream_id: `${id}-global`,
        op_id: `${id}-global-op0`,
        title: "Ask before a lab",
        text: "# Ask before a lab\n\nGet the operator's yes first.",
        reason: "From a lessons pass of agent a: it cost an hour",
        state: "ready",
        created_at_ms: 1_700_000_200_000,
        ...over,
    };
}

describe("Mind → Pollination: entries proposed for Global Memory", () => {
    it("lists what waits for the person with how many, and what became of the rest", async () => {
        rpc.PollinationCommand.mockResolvedValue({
            answer: { offers: [], proposals: [proposal("p1"), proposal("p2", { title: "Run the gates", state: "applied" })] },
        });
        render(() => <PollinationTab />);
        expect(await screen.findByText("Proposed for Global Memory: 1 waiting for you, 2 in all")).toBeInTheDocument();
        expect(screen.getByText("Ask before a lab")).toBeInTheDocument();
        expect(screen.getByText("Waiting for you")).toBeInTheDocument();
        expect(screen.getByText("Run the gates")).toBeInTheDocument();
        expect(screen.getByText("Added")).toBeInTheDocument();
        expect(screen.queryByText("Nothing has been offered between agents yet.")).toBeNull();
        expect(screen.getByText(/Nothing is added until you apply it in Dreams/)).toBeInTheDocument();
    });

    it("opens a waiting entry to why, the text, and a way to Dreams, where it is decided", async () => {
        rpc.PollinationCommand.mockResolvedValue({ answer: { offers: [], proposals: [proposal("p1")] } });
        render(() => <PollinationTab />);
        fireEvent.click(await screen.findByText("Ask before a lab"));
        expect(screen.getByText("Why: From a lessons pass of agent a: it cost an hour")).toBeInTheDocument();
        expect(screen.getByText("What would be added to Global Memory")).toBeInTheDocument();
        expect(screen.getByText(/Get the operator's yes first\./)).toBeInTheDocument();
        fireEvent.click(screen.getByText("Review in Dreams"));
        expect(openMemory).toHaveBeenCalledWith("dreams");
    });

    it("has nothing to review for an entry that was applied or rejected", async () => {
        rpc.PollinationCommand.mockResolvedValue({ answer: { offers: [], proposals: [proposal("p1", { state: "rejected" })] } });
        render(() => <PollinationTab />);
        fireEvent.click(await screen.findByText("Ask before a lab"));
        expect(screen.getByText("Rejected")).toBeInTheDocument();
        expect(screen.queryByText("Review in Dreams")).toBeNull();
    });

    it("shows proposals and offers together, and nothing of either when there are none", async () => {
        rpc.PollinationCommand.mockResolvedValue({ answer: { offers: [kept], proposals: [proposal("p1")] } });
        render(() => <PollinationTab />);
        expect(await screen.findByText("Ask before a lab")).toBeInTheDocument();
        expect(screen.getByText("1 offers: 0 open, 1 kept, 0 declined")).toBeInTheDocument();
        cleanup();
        rpc.PollinationCommand.mockResolvedValue({ answer: { offers: [] } });
        render(() => <PollinationTab />);
        expect(await screen.findByText("Nothing has been offered between agents yet.")).toBeInTheDocument();
        expect(screen.queryByText(/Proposed for Global Memory/)).toBeNull();
    });
});
