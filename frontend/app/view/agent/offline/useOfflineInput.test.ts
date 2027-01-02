// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const hub = vi.hoisted(() => ({
    meta: {} as Record<string, Record<string, unknown>>,
    writes: [] as { blockId: string; meta: Record<string, unknown> }[],
    handlers: new Map<string, (data: unknown) => void>(),
}));

vi.mock("@/app/store/global", () => ({
    getBlockMetaKeyAtom: (blockId: string, key: string) => () => hub.meta[blockId]?.[key],
    getSettingsKeyAtom: () => () => undefined,
}));
vi.mock("@/app/store/block-meta", () => ({
    setBlockMeta: vi.fn(async (blockId: string, meta: Record<string, unknown>) => {
        hub.writes.push({ blockId, meta });
    }),
}));
vi.mock("@/app/store/mps", () => ({
    onMuxEvent: (type: string, handler: (data: unknown) => void, scope: string) => {
        hub.handlers.set(`${type} ${scope}`, handler);
        return () => hub.handlers.delete(`${type} ${scope}`);
    },
}));
vi.mock("@/app/store/connectivity", () => ({ connectivity: () => null, loadConnectivity: async () => {} }));
vi.mock("@/app/store/agent-pane-state-store", () => ({ addEventListener: () => () => {} }));
vi.mock("../hooks/useApiRetryState", () => ({ useApiRetryState: () => () => null }));
vi.mock("@/store/muxbus-delivery", () => ({ clockTime: String }));

import { blockMetaStorage, blockRetryMarkStorage, dropReturnedHeld, HELD_INPUT_META_KEY, RETRY_MARK_META_KEY } from "./useOfflineInput";

const msg = (id: string) => ({ id, text: id, heldAt: 1 });

describe("blockMetaStorage", () => {
    beforeEach(() => {
        hub.meta = {};
        hub.writes = [];
    });

    it("reads held messages saved for this agent, as after a restart", () => {
        hub.meta["b1"] = { [HELD_INPUT_META_KEY]: { agentId: "agent-a", messages: [msg("one")], proven: true } };
        expect(blockMetaStorage("b1", () => "agent-a").held()).toEqual([msg("one")]);
    });

    it("never hands one agent's held messages to another the pane switched to", () => {
        hub.meta["b2"] = { [HELD_INPUT_META_KEY]: { agentId: "agent-a", messages: [msg("one")] } };
        expect(blockMetaStorage("b2", () => "agent-b").held()).toEqual([]);
    });

    it("saves with the agent, deletes the key when nothing is held, and reads its own write before the meta catches up", () => {
        const storage = blockMetaStorage("b3", () => "agent-a");
        storage.saveHeld([msg("one")]);
        expect(hub.writes.at(-1)).toEqual({ blockId: "b3", meta: { [HELD_INPUT_META_KEY]: { agentId: "agent-a", messages: [msg("one")] } } });
        // The meta atom still reads nothing: a remount sees the write anyway.
        expect(blockMetaStorage("b3", () => "agent-a").held()).toEqual([msg("one")]);
        storage.saveHeld([]);
        expect(hub.writes.at(-1)?.meta).toEqual({ [HELD_INPUT_META_KEY]: null });
        // A stale meta copy must not bring a sent message back.
        hub.meta["b3"] = { [HELD_INPUT_META_KEY]: { agentId: "agent-a", messages: [msg("one")] } };
        expect(blockMetaStorage("b3", () => "agent-a").held()).toEqual([]);
    });
});

describe("a stored value without the mark", () => {
    beforeEach(() => {
        hub.meta = {};
    });

    it("is read as possibly gone, a held message and a retry alike", () => {
        hub.meta["u1"] = { [HELD_INPUT_META_KEY]: { agentId: "agent-a", messages: [msg("one")] } };
        expect(blockMetaStorage("u1", () => "agent-a").held()).toEqual([{ ...msg("one"), unconfirmed: true }]);
        hub.meta["u2"] = { [RETRY_MARK_META_KEY]: { agentId: "agent-a", text: "go", at: 5, auto: false, state: "sent" } };
        expect(blockRetryMarkStorage("u2", () => "agent-a").mark()).toEqual({ text: "go", at: 5, auto: false, state: "unknown" });
    });
});

describe("messages held in a pane its agent left", () => {
    const words = (text: string, held: boolean) => ({ text, files: [], held });
    const back = (to: string, messages: ReturnType<typeof words>[]) =>
        hub.handlers.get("agent-words-returned block:b20")?.({ from_block: "b20", to_block: to, agent_id: "agent-a", in_draft: true, messages });
    const returned = (to: string, ...texts: string[]) => back(to, texts.map((text) => words(text, true)));

    beforeEach(() => {
        hub.meta = {};
        hub.writes = [];
    });

    it("leave its list once srv has put them in the other pane's message box, and are not stored again", () => {
        const storage = blockMetaStorage("b20", () => "agent-a");
        storage.saveHeld([msg("one"), msg("same"), { ...msg("again"), text: "same" }, msg("too long")]);
        const stop = dropReturnedHeld("b20", storage);
        returned("b21", "from the queue", "one", "same");
        expect(storage.held()).toEqual([{ ...msg("again"), text: "same" }, msg("too long")]);
        returned("b21", "same");
        expect(hub.writes.at(-1)?.meta).toEqual({ [HELD_INPUT_META_KEY]: { agentId: "agent-a", messages: [msg("too long")] } });
        // The move failed: the agent is still here, and what the pane holds is its own.
        const writes = hub.writes.length;
        back("b20", [words("too long", false)]);
        expect([storage.held(), hub.writes.length]).toEqual([[msg("too long")], writes]);
        stop();
        expect(hub.handlers.size).toBe(0);
    });

    it.each(["b21", "b20"])("end the send of the one that was going out just then, whether the move worked or not (%s)", (to) => {
        const storage = blockMetaStorage("b20", () => "agent-a");
        const going = { ...msg("same"), unconfirmed: true, attempt: "1_0", sentAs: "send-1" };
        storage.saveHeld([going, { ...msg("later"), text: "same" }]);
        const over = vi.fn();
        const stop = dropReturnedHeld("b20", storage, over);
        back(to, [words("same", false), words("same", true)]);
        expect(storage.held()).toEqual([{ ...msg("later"), text: "same" }]);
        expect(over.mock.calls).toEqual([["send-1"]]);
        stop();
    });

    it("stay when they had no room there, and the send of the one that was going out just then is over", () => {
        const storage = blockMetaStorage("b20", () => "agent-a");
        const going = { ...msg("too long"), unconfirmed: true, attempt: "1_0", sentAs: "send-1" };
        storage.saveHeld([going, msg("later")]);
        const over = vi.fn();
        const stop = dropReturnedHeld("b20", storage, over);
        const event = { from_block: "b20", to_block: "b21", agent_id: "agent-a", in_draft: true, messages: [], still_held: [going.id] };
        hub.handlers.get("agent-words-returned block:b20")?.(event);
        expect(storage.held()).toEqual([going, msg("later")]);
        expect(over.mock.calls).toEqual([["send-1"]]);
        stop();
    });

    it("stay when only a queued one with the same words went", () => {
        const storage = blockMetaStorage("b20", () => "agent-a");
        storage.saveHeld([msg("same"), msg("other")]);
        const stop = dropReturnedHeld("b20", storage);
        back("b21", [words("same", false), words("other", true)]);
        expect(storage.held()).toEqual([msg("same")]);
        stop();
    });
});

describe("a block's held list once no pane uses it", () => {
    beforeEach(() => {
        hub.meta = {};
        hub.writes = [];
        vi.useFakeTimers();
    });
    afterEach(() => {
        vi.useRealTimers();
    });

    it("is read from the meta again, because srv edits it while the block is parked", async () => {
        const storage = blockMetaStorage("b9", () => "agent-a");
        storage.saveHeld([msg("one"), msg("two")]);
        await vi.advanceTimersByTimeAsync(0);
        // srv sent "one" while the block was parked: the meta has only "two", marked possibly gone.
        const two = { ...msg("two"), unconfirmed: true, attempt: "srv_1" };
        hub.meta["b9"] = { [HELD_INPUT_META_KEY]: { agentId: "agent-a", messages: [two], proven: true } };
        // A pane attaching right away still reads its own write, which the meta atom may not have caught up to.
        expect(blockMetaStorage("b9", () => "agent-a").held()).toEqual([msg("one"), msg("two")]);
        await vi.advanceTimersByTimeAsync(2500);
        expect(blockMetaStorage("b9", () => "agent-a").held()).toEqual([two]);
    });
});

describe("blockRetryMarkStorage", () => {
    beforeEach(() => {
        hub.meta = {};
        hub.writes = [];
    });

    const mark = { text: "go", at: 5, auto: true, state: "sending" as const };

    it("stores the retry with its agent before it goes, and every mount sees it on its way", () => {
        const storage = blockRetryMarkStorage("r1", () => "agent-a");
        storage.saveMark(mark);
        expect(hub.writes.at(-1)).toEqual({ blockId: "r1", meta: { [RETRY_MARK_META_KEY]: { agentId: "agent-a", ...mark } } });
        expect(blockRetryMarkStorage("r1", () => "agent-a").mark()).toEqual(mark);
        storage.saveMark(null);
        expect(hub.writes.at(-1)?.meta).toEqual({ [RETRY_MARK_META_KEY]: null });
    });

    it("reads one an earlier load left on its way as possibly gone, and never another agent's", () => {
        hub.meta["r2"] = { [RETRY_MARK_META_KEY]: { agentId: "agent-a", ...mark, proven: true } };
        expect(blockRetryMarkStorage("r2", () => "agent-a").mark()).toEqual({ ...mark, state: "unknown" });
        hub.meta["r3"] = { [RETRY_MARK_META_KEY]: { agentId: "agent-a", ...mark } };
        expect(blockRetryMarkStorage("r3", () => "agent-b").mark()).toBeNull();
    });
});
