// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { describe, expect, it, vi } from "vitest";

vi.mock("@/app/store/mps", () => ({ onMuxEvent: vi.fn() }));
vi.mock("@/app/store/mps-history", () => ({ readMuxEventHistory: vi.fn(async () => []) }));
vi.mock("@/app/store/rpc-api", () => ({ RpcApi: {} }));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));
const notices = vi.hoisted(() => [] as { message: string }[]);
vi.mock("@/app/store/global", () => ({ atoms: { muxWindow: () => undefined }, workspace: () => undefined, pushNotification: (n: { message: string }) => void notices.push(n) }));

import type { DeepLinkOpenEvent } from "@/types/rpc/DeepLinkOpenEvent";
import { carryOut, isMine, startDeepLinkOpens, storedHandled, targetOf, wireOutcome, type BridgeDeps } from "./agent-open-bridge";

const NOW = 1_000_000;

function ev(over: Partial<DeepLinkOpenEvent> = {}): DeepLinkOpenEvent {
    return {
        request_id: "r1",
        link: "agentmux://settings/recording",
        agent_id: "sorrel",
        caller_block_id: "conv",
        tab_id: "t1",
        window_id: "w1",
        target: "beside",
        expires_at_ms: BigInt(NOW + 5000),
        ...over,
    };
}

function deps(over: Partial<BridgeDeps> = {}): BridgeDeps & { answered: [string, unknown][] } {
    const answered: [string, unknown][] = [];
    return {
        answered,
        now: () => NOW,
        windowId: () => "w1",
        holdsTab: (t) => t === "t1",
        lastUsed: () => false,
        open: vi.fn(async () => ({ outcome: "opened" as const, label: "Settings › Recording", blockId: "b9" })),
        openForOs: vi.fn(async () => ({ outcome: "reused" as const, label: "Help", blockId: "h1" })),
        answer: async (id, out) => void answered.push([id, out]),
        ...over,
    };
}

describe("opens sent before the window listened", () => {
    it("carries out the held ones still this window's, once each", async () => {
        const os = { agent_id: "", source: "os" as const, caller_block_id: undefined, tab_id: undefined, window_id: undefined };
        const d = deps({
            lastUsed: () => true,
            // The host's word that srv refused a link another program handed over.
            refusals: (show) => {
                show({ reason: "No such view.", remedy: "Update AgentMux." });
                show({ reason: null });
            },
            held: async () => [
                ev({ ...os, request_id: "started-it", link: "agentmux://kanban" }),
                ev({ request_id: "expired", expires_at_ms: BigInt(NOW - 1) }),
                ev({ request_id: "elsewhere", window_id: "w2" }),
                ev({ request_id: "agent-at-start" }),
                ev({ request_id: "agent-at-start" }),
            ],
        });
        startDeepLinkOpens(d);
        expect(notices.map((n) => n.message)).toEqual(["No such view. Update AgentMux."]);
        await vi.waitFor(() => expect(d.answered.map(([id]) => id)).toEqual(["started-it", "agent-at-start"]));
        expect(d.openForOs).toHaveBeenCalledWith("agentmux://kanban");
        expect(d.open).toHaveBeenCalledTimes(1);
    });
});

describe("the requests a window carried out", () => {
    function storage(): Pick<Storage, "getItem" | "setItem"> & { data: Map<string, string> } {
        const data = new Map<string, string>();
        return { data, getItem: (k) => data.get(k) ?? null, setItem: (k, v) => void data.set(k, v) };
    }

    it("are kept across a reload, so a held open is not carried out twice", async () => {
        const store = storage();
        const first = deps();
        await carryOut(ev(), first, storedHandled(store));
        const reloaded = deps();
        await carryOut(ev(), reloaded, storedHandled(store));
        expect(first.answered).toHaveLength(1);
        expect(reloaded.answered).toHaveLength(0);
    });

    it("keep only the newest, and start empty from what isn't a list of ids", () => {
        const store = storage();
        const handled = storedHandled(store);
        for (let i = 0; i < 60; i++) handled.add(`r${i}`);
        const kept = storedHandled(store);
        expect(kept.has("r59") && kept.has("r10")).toBe(true);
        expect(kept.has("r9")).toBe(false);
        store.setItem("deeplink:handled", "{not json");
        expect(storedHandled(store).has("r59")).toBe(false);
        store.setItem("deeplink:handled", JSON.stringify([1, "r1"]));
        expect(storedHandled(store).has("r1")).toBe(true);
    });

    it("are still kept in memory when storage refuses them", async () => {
        const refusing = {
            getItem: (): string | null => {
                throw new Error("blocked");
            },
            setItem: () => {
                throw new Error("full");
            },
        };
        const handled = storedHandled(refusing);
        const d = deps();
        await carryOut(ev(), d, handled);
        await carryOut(ev(), d, handled);
        expect(d.answered).toHaveLength(1);
    });
});

describe("the window's side of an agent's open", () => {
    it("carries out an open for this window and answers srv with the outcome", async () => {
        const d = deps();
        await carryOut(ev(), d, new Set());
        expect(d.open).toHaveBeenCalledWith({ link: "agentmux://settings/recording", target: { kind: "beside" }, agentId: "sorrel", pane: "conv", requestId: "r1" });
        expect(d.answered).toEqual([["r1", { outcome: "opened", label: "Settings › Recording", block_id: "b9" }]]);
    });

    it("leaves an open for another window, an expired one, and one it already carried out", async () => {
        const d = deps();
        const seen = new Set<string>();
        await carryOut(ev({ window_id: "w2" }), d, seen);
        await carryOut(ev({ expires_at_ms: BigInt(NOW) }), d, seen);
        await carryOut(ev(), d, seen);
        await carryOut(ev(), d, seen);
        expect(d.open).toHaveBeenCalledTimes(1);
    });

    it("finds its window by the tab when srv named none, else by the person's last use", () => {
        expect(isMine(ev({ window_id: undefined }), deps())).toBe(true);
        expect(isMine(ev({ window_id: undefined, tab_id: "t9" }), deps())).toBe(false);
        expect(isMine(ev({ window_id: undefined, tab_id: undefined }), deps({ lastUsed: () => true }))).toBe(true);
        expect(isMine(ev({ window_id: undefined, tab_id: undefined }), deps())).toBe(false);
    });

    it("carries a link another program handed over by the operating system's rules, in the window srv names", async () => {
        const d = deps();
        const os = { link: "agentmux://help", agent_id: "", source: "os" as const, caller_block_id: undefined, tab_id: undefined };
        await carryOut(ev({ ...os, request_id: "r-os" }), d, new Set());
        expect(d.openForOs).toHaveBeenCalledWith("agentmux://help");
        expect(d.open).not.toHaveBeenCalled();
        expect(d.answered).toEqual([["r-os", { outcome: "reused", label: "Help", block_id: "h1" }]]);
        // With no window named, the one the person has in front takes it.
        await carryOut(ev({ ...os, request_id: "r-os2", window_id: undefined }), d, new Set());
        expect(d.openForOs).toHaveBeenCalledTimes(1);
        await carryOut(ev({ ...os, request_id: "r-os3", window_id: undefined }), deps({ lastUsed: () => true }), new Set());
    });

    it("reads srv's target", () => {
        expect(targetOf({ target: "pane:b3", caller_block_id: "conv" })).toEqual({ kind: "pane", blockId: "b3" });
        expect(targetOf({ target: "new", caller_block_id: "conv" })).toEqual({ kind: "new" });
        expect(targetOf({ target: "beside", caller_block_id: "conv", tab_id: "t1" })).toEqual({ kind: "beside" });
        // A caller with no pane opens in the tab srv chose for it.
        expect(targetOf({ target: "beside", tab_id: "t1" })).toEqual({ kind: "tab", tabId: "t1" });
    });

    it("answers a refusal when the open throws, never nothing", async () => {
        const d = deps({ open: vi.fn(async () => Promise.reject(new Error("no layout"))) });
        await carryOut(ev(), d, new Set());
        expect(d.answered[0][1]).toMatchObject({ outcome: "refused", reason_code: "not_open", reason: "no layout" });
    });

    it("writes the reason and the place as srv records them", () => {
        expect(
            wireOutcome({ outcome: "opened", label: "Vault", blockId: "b1", place: "missing", reason: { code: "would_replace", text: "beside" }, remedy: { text: "turn it on" } })
        ).toEqual({ outcome: "opened", label: "Vault", block_id: "b1", place: "missing", reason_code: "would_replace", reason: "beside", remedy: "turn it on" });
    });
});
