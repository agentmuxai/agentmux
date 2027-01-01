// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
import { beforeEach, describe, expect, it, vi } from "vitest";

const blocks = vi.hoisted(() => new Map<string, { meta?: Record<string, unknown> }>());
const failing = vi.hoisted(() => new Set<string>());
const reveal = vi.hoisted(() => vi.fn());
const tell = vi.hoisted(() => vi.fn());
const openAgent = vi.hoisted(() => vi.fn());
const push = vi.hoisted(() => vi.fn());
const localPanes = vi.hoisted(() => new Map<string, string>());
const registryLocal = vi.hoisted(() => ({ current: null as { agent_id: string; block_id: string; tab_id?: string } | null }));
const openPaneList = vi.hoisted(() => ({ current: [] as { agent_id: string; block_id: string; tab_id?: string; tab_name?: string; window_ids?: string[] }[] }));
const epoch = vi.hoisted(() => ({ value: 0 }));
const gate = vi.hoisted(() => ({ hold: null as null | Promise<void>, reached: null as null | (() => void) }));
const metaGates = vi.hoisted(() => new Map<string, Promise<void>>());
const metaReached = vi.hoisted(() => new Map<string, () => void>());

vi.mock("@/app/store/global", () => ({
    MOS: {
        makeORef: (t: string, id: string) => `${t}:${id}`,
        getObjectValue: (oref: string) => blocks.get(oref.split(":")[1]),
        reloadMuxObject: async (oref: string) => {
            const id = oref.split(":")[1];
            if (failing.has(id)) throw new Error("no such block");
            const hold = metaGates.get(id);
            if (hold) {
                metaReached.get(id)?.();
                await hold;
            }
            return blocks.get(id);
        },
    },
    pushNotification: push,
}));
vi.mock("@/app/util/reveal-block", () => ({ revealBlock: reveal, tellRevealFailure: tell, selectionEpoch: () => epoch.value }));
vi.mock("@/app/store/agent-runtime-live", () => ({ openAgentInActiveTab: openAgent }));
vi.mock("@/app/store/agent-pane-state-store", () => ({ getOpenDefinitionMap: () => localPanes }));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));
vi.mock("@/app/store/rpc-api", () => ({
    RpcApi: {
        GetReactiveRegistrationsCommand: async () => {
            if (gate.hold) {
                gate.reached?.();
                await gate.hold;
            }
            return { local: registryLocal.current, remote: [], recent_mismatch: null };
        },
        AgentOpenPanesCommand: async () => ({ panes: openPaneList.current }),
    },
}));

import { attentionClick, blockToFocus, goToAttention, isParkedItem } from "./attention-go";

beforeEach(() => {
    blocks.clear();
    failing.clear();
    localPanes.clear();
    registryLocal.current = null;
    openPaneList.current = [];
    epoch.value = 0;
    gate.hold = null;
    gate.reached = null;
    metaGates.clear();
    metaReached.clear();
    reveal.mockReset();
    tell.mockReset();
    openAgent.mockReset();
    push.mockReset();
});

// SPEC_ATTENTION_TOAST_WITH_LINK_TO_AGENT_2026_11_02.md §3.4.
describe("goToAttention", () => {
    it("reveals the pane of an agent that has one", async () => {
        blocks.set("b1", { meta: {} });
        await goToAttention({ blockId: "b1", name: "Korp", agentId: "korp" });
        expect(reveal).toHaveBeenCalledWith("b1", { source: "attention", quiet: true });
        expect(openAgent).not.toHaveBeenCalled();
    });

    it("opens an agent that runs with no pane, which has nothing to reveal", async () => {
        blocks.set("b1", { meta: { "agent:parked": true } });
        openAgent.mockResolvedValue(undefined);
        await goToAttention({ blockId: "b1", name: "Korp", agentId: "korp" });
        expect(openAgent).toHaveBeenCalledWith({ agent_id: "korp", name: "Korp" });
        expect(reveal).not.toHaveBeenCalled();
        expect(push).not.toHaveBeenCalled();
    });

    it("opens an agent that has never had a pane and has no block to reveal", async () => {
        openAgent.mockResolvedValue(undefined);
        await goToAttention({ blockId: "", name: "Korp", agentId: "korp" });
        expect(openAgent).toHaveBeenCalledWith({ agent_id: "korp", name: "Korp" });
        expect(reveal).not.toHaveBeenCalled();
        expect(push).not.toHaveBeenCalled();
    });

    it("says why when opening is refused", async () => {
        blocks.set("b1", { meta: { "agent:parked": true } });
        openAgent.mockResolvedValue("Korp is open in another window");
        await goToAttention({ blockId: "b1", name: "Korp", agentId: "korp" });
        expect(push).toHaveBeenCalledWith(
            expect.objectContaining({ type: "error", title: "Couldn't open Korp", message: "Korp is open in another window" })
        );
    });

    it("reveals a pane it has no agent for, whatever the block says", async () => {
        blocks.set("b1", { meta: { "agent:parked": true } });
        await goToAttention({ blockId: "b1", name: "An agent" });
        expect(reveal).toHaveBeenCalledWith("b1", { source: "attention" });
    });

    it("reveals when the block cannot be loaded, instead of failing the click", async () => {
        failing.add("gone");
        await goToAttention({ blockId: "gone", name: "Korp", agentId: "korp" });
        expect(reveal).toHaveBeenCalledWith("gone", { source: "attention", quiet: true });
        expect(openAgent).not.toHaveBeenCalled();
    });

    it("focuses the shown pane when the registry row has no tab id", async () => {
        registryLocal.current = { agent_id: "geegee", block_id: "stale" };
        openPaneList.current = [{ agent_id: "geegee", block_id: "live-pane", tab_id: "tab-live", tab_name: "Geegee", window_ids: ["other-window"] }];
        reveal.mockImplementation(async (blockId: string) => (blockId === "live-pane" ? { ok: true } : { ok: false, reason: "not-found" }));
        await goToAttention({ blockId: "stale", name: "Geegee", agentId: "geegee" });
        expect(reveal).toHaveBeenCalledWith("live-pane", { source: "attention", quiet: true, tabId: "tab-live" });
        expect(openAgent).not.toHaveBeenCalled();
        expect(push).not.toHaveBeenCalled();
    });

    it("opens the agent when its pane is truly gone, instead of a notice that it is no longer open", async () => {
        reveal.mockResolvedValue({ ok: false, reason: "not-found" });
        openAgent.mockResolvedValue(undefined);
        await goToAttention({ blockId: "gone", name: "Geegee", agentId: "geegee" });
        expect(reveal).toHaveBeenCalledWith("gone", { source: "attention", quiet: true });
        expect(openAgent).toHaveBeenCalledWith({ agent_id: "geegee", name: "Geegee" });
        expect(push).not.toHaveBeenCalled();
        expect(tell).not.toHaveBeenCalled();
    });

    it("does not reveal or open a stale agent when the person selected another pane while the lookup ran", async () => {
        reveal.mockResolvedValueOnce({ ok: false, reason: "not-found" });
        openAgent.mockResolvedValue(undefined);
        let release!: () => void;
        gate.hold = new Promise<void>((resolve) => {
            release = resolve;
        });
        const reached = new Promise<void>((resolve) => {
            gate.reached = resolve;
        });
        const pending = goToAttention({ blockId: "gone", name: "Geegee", agentId: "geegee" });
        await reached;
        epoch.value += 1;
        release();
        await pending;
        expect(reveal).toHaveBeenCalledTimes(1);
        expect(reveal).toHaveBeenLastCalledWith("gone", { source: "attention", quiet: true });
        expect(openAgent).not.toHaveBeenCalled();
    });

    it("lets the newer attention click win when two metadata loads finish out of order", async () => {
        reveal.mockResolvedValue({ ok: true });
        let releaseA!: () => void;
        let releaseB!: () => void;
        let reachedA!: () => void;
        let reachedB!: () => void;
        metaGates.set("a", new Promise<void>((resolve) => (releaseA = resolve)));
        metaGates.set("b", new Promise<void>((resolve) => (releaseB = resolve)));
        const reachedAPromise = new Promise<void>((resolve) => (reachedA = resolve));
        const reachedBPromise = new Promise<void>((resolve) => (reachedB = resolve));
        metaReached.set("a", reachedA);
        metaReached.set("b", reachedB);
        const clickA = goToAttention({ blockId: "a", name: "A", agentId: "agent-a" });
        const clickB = goToAttention({ blockId: "b", name: "B", agentId: "agent-b" });
        await Promise.all([reachedAPromise, reachedBPromise]);
        releaseA();
        await Promise.resolve();
        expect(reveal).not.toHaveBeenCalled();
        releaseB();
        await Promise.all([clickA, clickB]);
        expect(reveal).toHaveBeenCalledTimes(1);
        expect(reveal).toHaveBeenCalledWith("b", { source: "attention", quiet: true });
    });

    it("lets a click that looks something up act only while no newer click and no selection of the person came after it", async () => {
        const first = attentionClick();
        expect(first()).toBe(true);
        const second = attentionClick();
        expect([first(), second()]).toEqual([false, true]);
        epoch.value++;
        expect(second()).toBe(false);
        const third = attentionClick();
        await goToAttention({ blockId: "", name: "Korp" });
        expect(third()).toBe(false);
    });

    it("labels a parked agent from what this window already has, and only when the click would open it", () => {
        blocks.set("b1", { meta: { "agent:parked": true } });
        blocks.set("b2", { meta: {} });
        expect(isParkedItem({ blockId: "b1", agentId: "korp" })).toBe(true);
        expect(isParkedItem({ blockId: "b1" })).toBe(false);
        expect(isParkedItem({ blockId: "b2", agentId: "korp" })).toBe(false);
        expect(isParkedItem({ blockId: "unknown", agentId: "korp" })).toBe(false);
    });
});

describe("blockToFocus", () => {
    const shown = [{ agent_id: "geegee", block_id: "live-pane" }];

    it("uses the shown pane, and that pane's tab, when the registry row names no tab", () => {
        expect(blockToFocus("stale", "geegee", [{ agent_id: "geegee", block_id: "stale" }], [{ ...shown[0], tab_id: "tab-live" }])).toEqual({
            blockId: "live-pane",
            tabId: "tab-live",
        });
    });

    it("keeps the click's block when nothing is shown and the registry row names no tab", () => {
        expect(blockToFocus("stale", "geegee", [{ agent_id: "geegee", block_id: "other" }], [])).toEqual({ blockId: "stale" });
    });
});
