// @vitest-environment jsdom
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** What srv announces while the socket is down reaches nobody, so a list kept by events is read again after a reconnect. */

import { createRoot } from "solid-js";
import { beforeEach, describe, expect, it, vi } from "vitest";

const h = vi.hoisted(() => ({
    reconnect: new Set<() => void>(),
    answers: {} as Record<string, unknown>,
    calls: [] as string[],
    services: [] as string[],
}));
vi.mock("@/app/store/domain-store", async (original) => ({
    ...(await original<object>()),
    onReconnectRefresh: (f: () => void) => {
        h.reconnect.add(f);
        return () => void h.reconnect.delete(f);
    },
}));
vi.mock("@/app/store/mps", () => ({ onMuxEvent: () => () => {}, muxEventSubscribe: () => () => {} }));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));
vi.mock("@/app/store/rpc-api", () => ({
    RpcApi: new Proxy(
        {},
        {
            get: (_t, name: string) => async () => {
                h.calls.push(name);
                return h.answers[name] ?? {};
            },
        },
    ),
}));

import { installWaitingForYou, startWaitingForYou, waitingApps, waitingElsewhere, waitingPanes } from "@/app/notification/waiting-for-you";
import { dreamsPulse, startDreamsPulse } from "@/app/statusbar/dreams-pulse";
import { historyBadge, startHistoryBadge } from "@/app/statusbar/notification-history-view";
import { BundleViewModel } from "@/app/view/bundle/bundle-model";
import { RemotesViewModel } from "@/app/view/remotes/remotes-model";
import { SwarmViewModel } from "@/app/view/swarm/swarm-model";
import * as mos from "@/store/mos";

vi.spyOn(mos, "callBackendService").mockImplementation(async (service: string, method: string, args: unknown[]) => {
    h.services.push(`${service}.${method}:${String(args[0] ?? "")}`);
    return [] as never;
});

const settle = () => new Promise((r) => setTimeout(r, 200));
const reconnected = async () => {
    for (const f of [...h.reconnect]) f();
    await settle();
};
const wait = (key: string, block_id: string, kind = "consent", window_ids: string[] = []) => ({ key, block_id, kind, text: "", window_ids, since_ms: 0, active: true });

describe("after a reconnect", () => {
    beforeEach(() => {
        h.calls.length = 0;
        h.services.length = 0;
    });

    it("Waiting for you drops what ended meanwhile, adds what began, and keeps the agent's own question", async () => {
        h.answers.NotifyAttentionCommand = { attention: [wait("ended", "b1"), wait("app-ended", ""), wait("still", "b2"), wait("far", "b9", "consent", ["another-window"])] };
        installWaitingForYou();
        startWaitingForYou("b3", "question", "Which branch?");
        await settle();
        expect(waitingPanes().map((p) => p.blockId).sort()).toEqual(["b1", "b2", "b3"]);
        expect([waitingApps().length, waitingElsewhere().length]).toEqual([1, 1]);

        h.answers.NotifyAttentionCommand = { attention: [wait("still", "b2"), wait("began", "b4")] };
        await reconnected();
        expect(waitingPanes().map((p) => p.blockId).sort()).toEqual(["b2", "b3", "b4"]);
        expect([waitingApps().length, waitingElsewhere().length]).toEqual([0, 0]);
    });

    it("the unread badge and the dreams follow the new answer", async () => {
        h.answers.NotificationsListCommand = { unread: 3, rows: [] };
        h.answers.DreamsListCommand = { dreams: [{ state: "running" }] };
        startHistoryBadge();
        startDreamsPulse();
        await settle();
        expect([historyBadge().unread, dreamsPulse().running]).toEqual([3, 1]);

        h.answers.NotificationsListCommand = { unread: 0, rows: [] };
        h.answers.DreamsListCommand = { dreams: [] };
        await reconnected();
        expect([historyBadge().unread, dreamsPulse().running]).toEqual([0, 0]);
    });

    it("the Swarm reads every agent's state again, though the agents are the same, and keeps the list on screen", async () => {
        h.answers.AgentTrackedBlocksCommand = { block_ids: ["a1", "a2"] };
        const vm = new SwarmViewModel("swarm-1");
        await settle();
        h.services.length = 0;
        const loading: boolean[] = [];
        const read = reconnected();
        loading.push(vm.loadingAtom());
        await read;
        expect(h.services.filter((s) => s.startsWith("block.GetControllerStatus")).sort()).toEqual(["block.GetControllerStatus:a1", "block.GetControllerStatus:a2"]);
        expect(loading).toEqual([false]);
        vm.dispose();
        h.services.length = 0;
        await reconnected();
        expect(h.services).toEqual([]);
    });

    it("the bundles and the remotes are read again while their view is open", async () => {
        h.answers.ListBundlesCommand = [];
        h.answers.RemotesListCommand = [];
        const [bundles, remotes] = createRoot(() => [new BundleViewModel(), new RemotesViewModel({ blockId: "r1" })] as const);
        await settle();
        h.calls.length = 0;
        await reconnected();
        expect(h.calls).toEqual(expect.arrayContaining(["ListBundlesCommand", "RemotesListCommand"]));
        bundles.dispose();
        remotes.dispose();
        h.calls.length = 0;
        await reconnected();
        expect(h.calls).not.toContain("ListBundlesCommand");
        expect(h.calls).not.toContain("RemotesListCommand");
    });
});
