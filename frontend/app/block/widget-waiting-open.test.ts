// @vitest-environment jsdom
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { afterEach, describe, expect, it, vi } from "vitest";

// Everything below the opener is a stand-in that records: the places it may show, and every way to act. The status bar's
// own opener (`summary-go`) is the real one, so a change there that acts is caught here.
const places = vi.hoisted(() => vi.fn());
const acts = vi.hoisted(() => vi.fn());
const reveal = vi.hoisted(() => vi.fn());
const inAWindow = vi.hoisted(() => vi.fn(async () => false));
vi.mock("@/app/util/reveal-block", () => ({
    revealBlock: (...a: unknown[]) => (places("pane", a[0]), reveal(...a)),
    isInAWindow: inAWindow,
    selectionEpoch: () => 0,
    tellRevealFailure: () => {},
}));
vi.mock("@/app/deeplinks/open-view", () => ({ openViewForPerson: async (view: string) => places("view", view) }));
vi.mock("@/app/view/settings/open-settings", () => ({ openSettingsAt: async (section: string) => places("settings", section) }));
vi.mock("@/app/view/vault/open-vault", () => ({ openVaultAt: async (id: string) => places("vault", id) }));
vi.mock("@/app/store/app-update", () => ({ openVersionPanel: () => places("version panel") }));
// Ways to act: any call to srv, starting an agent, and the shared path that starts one.
vi.mock("@/app/store/rpc-api", () => ({ RpcApi: new Proxy({}, { get: (_t, name) => async (...a: unknown[]) => acts(String(name), ...a) }) }));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));
vi.mock("@/app/store/agent-runtime-live", () => ({ openAgentInActiveTab: async (a: unknown) => acts("start agent", a), sharedAgentRuntime: () => ({ rows: () => [] }) }));
vi.mock("@/app/notification/attention-go", () => ({ goToAttention: async (i: unknown) => acts("goToAttention", i), attentionClick: () => () => true }));

import type { AttentionItem } from "@/app/notification/attention-list";
import { summarize, type SummaryInput } from "@/app/statusbar/summary";
import { KIND_PLACES } from "@/app/statusbar/summary-kinds";
import type { AgentRuntime } from "@/types/rpc/AgentRuntime";
import type { JektHeldAgent } from "@/types/rpc/JektHeldAgent";
import type { UseRequest } from "@/types/rpc/UseRequest";
import type { VaultRequest } from "@/types/rpc/VaultRequest";
import { ERR } from "./widget-bridge";
import { onlyFromAClick, showWaitingPlace } from "./widget-waiting-open";

afterEach(() => vi.clearAllMocks());

const item = (blockId: string, over: Partial<AttentionItem> = {}): AttentionItem => ({ blockId, name: "Builder", what: "", since: 1, kinds: [], local: true, ...over });
const agent = (id: string, state: AgentRuntime["state"], block_id?: string) =>
    ({ agent_id: id, state, desired: "running", name: id, provider: "claude", icon: "", runtime: "host", block_id }) as AgentRuntime;
const base: SummaryInput = { running: 0, items: [], apps: [], uses: [], requests: [], tasks: 0 };

/** Every kind of row there is: each part, each kind of request with no pane, with and without a pane to show. */
const rows = summarize({
    ...base,
    items: [item("ask", { agentId: "a1" }), item("page", { kinds: ["browser"], pane: true }), item("asker", { agentId: "a2", kinds: ["vault"] })],
    apps: Object.keys(KIND_PLACES).map((kind) => ({ key: `app-${kind}`, kind, what: "", since: 1 })),
    uses: [
        { id: "use-pane", agent: "a2", block_id: "asker", entry_label: "", requested_ms: 1, goes_ahead: true, deadline_ms: 9 } as UseRequest,
        { id: "use-free", agent: "a3", block_id: "", entry_label: "", requested_ms: 1, goes_ahead: true, deadline_ms: 9 } as UseRequest,
    ],
    requests: [
        { id: "req", agent: "a3", kind: "login", label: "", why: "", requested_ms: 1, block_id: "", pane: "", vault: "" } as VaultRequest,
        { id: "req-pane", agent: "a4", kind: "login", label: "", why: "", requested_ms: 1, block_id: "", pane: "a4-pane", vault: "" } as VaultRequest,
    ],
    agents: [agent("out", "signed_out", "out-pane"), agent("out-parked", "signed_out"), agent("spent", "limited", "spent-pane")],
    held: [{ agent_id: "asleep", agent_name: "asleep", reason: "not_running", count: 1, since_ms: 1 } as JektHeldAgent],
    tasks: 2,
}).parts.flatMap((p) => p.rows);

describe("opening what waits, from a widget", () => {
    it("has a row of every part to try", () => {
        expect(new Set(rows.map((r) => r.part))).toEqual(new Set(["asks", "browser", "vault", "signedout", "quota", "held", "tasks"]));
    });

    it.each(rows.map((r) => [r.key, r.click] as const))("%s: shows a place and does nothing else, its pane on screen or not", async (_key, click) => {
        for (const result of [{ ok: true }, { ok: false, reason: "not-found" }, { ok: false, reason: "remote-failed" }]) {
            vi.clearAllMocks();
            reveal.mockResolvedValue(result);
            await showWaitingPlace(click);
            expect(places).toHaveBeenCalled();
            expect(acts).not.toHaveBeenCalled();
        }
    });

    it("shows the list of agents for one whose pane is not on screen, and never opens the agent", async () => {
        reveal.mockResolvedValue({ ok: false, reason: "not-found" });
        await showWaitingPlace({ to: "pane", item: item("gone", { agentId: "a1" }) });
        expect(places.mock.calls).toEqual([["pane", "gone"], ["view", "swarm"]]);
    });

    it("shows a Vault request in its agent's pane while a window shows it, else in the Vault", async () => {
        reveal.mockResolvedValue({ ok: true });
        inAWindow.mockResolvedValueOnce(true);
        await showWaitingPlace({ to: "vault", id: "r", pane: "p" });
        await showWaitingPlace({ to: "vault", id: "r", pane: "p" });
        expect(places.mock.calls).toEqual([["pane", "p"], ["vault", "r"]]);
    });

    it("leaves the person where they went meanwhile", async () => {
        reveal.mockResolvedValue({ ok: false, reason: "superseded" });
        await showWaitingPlace({ to: "pane", item: item("late") });
        expect(places.mock.calls).toEqual([["pane", "late"]]);
    });
});

describe("only from a click", () => {
    it("acts during a click, and refuses without one, or when nothing can say there was one", async () => {
        const act = vi.fn(async () => "done");
        await expect(onlyFromAClick("it moves you", act, { isActive: true })).resolves.toBe("done");
        for (const none of [{ isActive: false }, undefined]) {
            await expect(onlyFromAClick("it moves you", act, none)).rejects.toMatchObject({ code: ERR.UNAVAILABLE });
        }
        // jsdom has no `navigator.userActivation`: the default reads as no proof.
        await expect(onlyFromAClick("it moves you", act)).rejects.toMatchObject({ code: ERR.UNAVAILABLE });
        expect(act).toHaveBeenCalledTimes(1);
    });
});
