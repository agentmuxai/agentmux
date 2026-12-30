// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { describe, expect, it, vi } from "vitest";
import type { AttentionItem } from "@/app/notification/attention-list";
import type { WidgetPackageInfo } from "@/app/store/rpc-api/widgets";
import { summarize, type SummaryInput } from "@/app/statusbar/summary";
import type { AgentRuntime } from "@/types/rpc/AgentRuntime";
import type { JektHeldAgent } from "@/types/rpc/JektHeldAgent";
import type { UseRequest } from "@/types/rpc/UseRequest";
import type { VaultRequest } from "@/types/rpc/VaultRequest";
import { BridgeError, ERR, handleBridgeRequest, type BridgeHost, type BridgeState } from "./widget-bridge";
import { WaitingIds, waitingClick, waitingRows } from "./widget-waiting";

const item = (blockId: string, over: Partial<AttentionItem> = {}): AttentionItem => ({
    blockId, name: "Builder", what: "asks PRIVATE question", since: 100, kinds: [], local: true, ...over,
});
const input = (over: Partial<SummaryInput> = {}): SummaryInput => ({ running: 0, items: [], apps: [], uses: [], requests: [], tasks: 0, ...over });

/** One of every kind of row, each with words and ids a widget must not get. */
const everything = () =>
    summarize(
        input({
            items: [
                item("PRIVATE-block-1"),
                item("PRIVATE-block-2", { name: "PRIVATE page title", pane: true, kinds: ["browser"], since: 90 }),
            ],
            apps: [{ key: "PRIVATE-app", kind: "upgrade", what: "PRIVATE words", since: 80 }],
            uses: [{ id: "PRIVATE-use", agent: "Mailer", block_id: "", entry_label: "PRIVATE login", requested_ms: 70, goes_ahead: false, deadline_ms: 0 } as UseRequest],
            requests: [{ id: "PRIVATE-req", agent: "Mailer", kind: "login", label: "PRIVATE bank", why: "PRIVATE why", requested_ms: 60, block_id: "", vault: "" } as VaultRequest],
            agents: [{ agent_id: "PRIVATE-uid", state: "signed_out", desired: "running", name: "Tester", provider: "claude", icon: "", runtime: "host" } as AgentRuntime],
            held: [{ agent_id: "PRIVATE-held", agent_name: "Sleeper", reason: "not_running", count: 3, since_ms: 50 } as JektHeldAgent],
            tasks: 4,
        })
    );

describe("what waits on the person, for a widget", () => {
    it("says the kind, the agent and since when, oldest first, and nothing of what is asked", () => {
        const rows = waitingRows(everything(), new WaitingIds());
        expect(rows.map(({ kind, agent, since, count }) => [kind, agent, since, count])).toEqual([
            ["messages", "Sleeper", 50, 1],
            ["vault", "Mailer", 60, 1],
            ["vault", "Mailer", 70, 1],
            ["ask", null, 80, 1],
            ["browser", null, 90, 1],
            ["ask", "Builder", 100, 1],
            ["sign_in", "Tester", null, 1],
            ["tasks", null, null, 4],
        ]);
        expect(JSON.stringify(rows)).not.toContain("PRIVATE");
        for (const r of rows) expect(Object.keys(r).sort()).toEqual(["agent", "count", "id", "kind", "since"]);
    });

    it("keeps a row's id while it waits, and never gives an ended row's id to another", () => {
        const ids = new WaitingIds();
        const [a, b] = waitingRows(summarize(input({ items: [item("a", { since: 1 }), item("b", { since: 2 })] })), ids);
        const [stillB, c] = waitingRows(summarize(input({ items: [item("b", { since: 2 }), item("c", { since: 3 })] })), ids);
        expect(stillB.id).toBe(b.id);
        expect([a.id, b.id]).not.toContain(c.id);
    });

    it("finds where a row is answered, and nothing for one that ended", () => {
        const ids = new WaitingIds();
        const s = summarize(input({ items: [item("a")] }));
        const [row] = waitingRows(s, ids);
        expect(waitingClick(s, ids, row.id)).toMatchObject({ to: "pane", item: { blockId: "a" } });
        expect(waitingClick(summarize(input()), ids, row.id)).toBeNull();
    });
});

describe("the bridge's waiting methods", () => {
    const pkg = (granted: string[]) => ({ id: "acme.inbox", name: "Inbox", granted, panes: [] }) as unknown as WidgetPackageInfo;
    const state = (): BridgeState => ({ ready: true, inFlight: 0 });
    function host(granted: string[], over: Partial<BridgeHost> = {}) {
        const go = vi.fn(async () => {});
        const summary = summarize(input({ items: [item("a")] }));
        return { h: { pkg: pkg(granted), waiting: async () => ({ summary: () => summary, go }), ...over } as unknown as BridgeHost, go };
    }
    const error = (r: unknown) => (r as { error: { code: number; data?: unknown } }).error;

    it("are refused without the permission, before the list is read", async () => {
        const waiting = vi.fn();
        const { h } = host(["agents:read", "tasks:read", "panes"], { waiting });
        for (const method of ["waiting.list", "waiting.open"]) {
            const e = error(await handleBridgeRequest(h, state(), method, { id: "w1" }));
            expect(e.code, method).toBe(ERR.PERMISSION_DENIED);
            expect(e.data).toEqual({ permission: "waiting:read" });
        }
        expect(waiting).not.toHaveBeenCalled();
    });

    it("list the rows, open the one asked for, and refuse one that no longer waits", async () => {
        const { h, go } = host(["waiting:read"]);
        const s = state();
        const listed = (await handleBridgeRequest(h, s, "waiting.list", {})) as { result: { waiting: { id: string }[] } };
        expect(listed.result.waiting).toHaveLength(1);
        expect(await handleBridgeRequest(h, s, "waiting.open", { id: listed.result.waiting[0].id })).toEqual({ result: {} });
        expect(go).toHaveBeenCalledWith(expect.objectContaining({ to: "pane" }));
        expect(error(await handleBridgeRequest(h, s, "waiting.open", { id: "w99" })).code).toBe(ERR.NOT_FOUND);
        expect(error(await handleBridgeRequest(h, s, "waiting.open", {})).code).toBe(ERR.INVALID_PARAMS);
        expect(go).toHaveBeenCalledTimes(1);
    });

    it("pass on the host's refusal to move the person without a click", async () => {
        const refuse = async () => {
            throw new BridgeError(ERR.UNAVAILABLE, "only from a click");
        };
        const summary = summarize(input({ items: [item("a")] }));
        const { h } = host(["waiting:read"], { waiting: async () => ({ summary: () => summary, go: refuse }) });
        const s = state();
        await handleBridgeRequest(h, s, "waiting.list", {});
        expect(error(await handleBridgeRequest(h, s, "waiting.open", { id: "w1" })).code).toBe(ERR.UNAVAILABLE);
    });
});
