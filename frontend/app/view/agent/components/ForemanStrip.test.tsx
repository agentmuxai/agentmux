// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import type { AttentionItem } from "@/app/notification/attention-list";
import type { EndedAsk } from "@/app/notification/ended-asks";
import type { WaitingApp } from "@/app/notification/waiting-for-you";
import type { AgentRuntime } from "@/types/rpc/AgentRuntime";
import type { JektHeldAgent } from "@/types/rpc/JektHeldAgent";
import type { UseRequest } from "@/types/rpc/UseRequest";
import type { VaultRequest } from "@/types/rpc/VaultRequest";
import { cleanup, fireEvent, render, screen } from "@solidjs/testing-library";
import { createSignal } from "solid-js";
import { afterEach, describe, expect, it, vi } from "vitest";

vi.mock("@/app/store/global", () => ({ getApi: () => ({ getAuthKey: () => "key" }) }));
vi.mock("@/app/statusbar/summary-go", () => ({ goToSummaryRow: vi.fn() }));
vi.mock("@/app/view/kanban/kanban-held", () => ({ useKanbanNeeds: () => () => 0 }));
vi.mock("@/app/statusbar/held-messages", () => ({ useHeldMessages: () => () => [] }));
vi.mock("@/app/notification/attention-go", () => ({ isParkedItem: (i: { blockId: string }) => i.blockId === "parked" }));
vi.mock("@/app/notification/attention-list", () => ({ attentionItems: () => [], sharedAttentionRows: () => [], attentionTint: (hex?: string) => hex }));
vi.mock("@/app/notification/ended-asks", () => ({ endedAsks: () => [] }));
vi.mock("@/app/notification/waiting-for-you", () => ({ waitingApps: () => [] }));
vi.mock("@/app/view/vault/vault-store", () => ({ vaultUses: () => [], vaultRequests: () => [] }));

import { ForemanStrip, ForemanPanelsFor } from "./ForemanStrip";

afterEach(() => {
    cleanup();
    vi.unstubAllGlobals();
});

const MINUTE = 60_000;
const item = (blockId: string, over: Partial<AttentionItem> = {}): AttentionItem => ({
    blockId,
    name: `Agent-${blockId}`,
    what: "asks you a question",
    since: Date.now() - MINUTE,
    kinds: [],
    local: true,
    ...over,
});

/** What the list is made from, empty unless a test says so. */
const data = (items: () => AttentionItem[] = () => [], tasks: () => number = () => 0, over: { uses?: () => UseRequest[] } = {}) => ({
    rows: () => [] as AgentRuntime[],
    items,
    apps: () => [] as WaitingApp[],
    uses: over.uses ?? (() => [] as UseRequest[]),
    requests: () => [] as VaultRequest[],
    tasks,
    ended: () => [] as EndedAsk[],
    held: () => [] as JektHeldAgent[],
});

const names = (c: HTMLElement) => [...c.querySelectorAll(".agent-foreman-strip-name")].map((n) => n.textContent);
const title = (c: HTMLElement) => c.querySelector(".agent-foreman-strip-title")?.textContent;

describe("ForemanStrip", () => {
    it("says one line when nothing waits", () => {
        const { container } = render(() => <ForemanStrip blockId="mine" data={data()} />);
        expect(container.textContent).toBe("Nothing needs you.");
        expect(container.querySelector("button")).toBeNull();
    });

    it("lists what other panes ask, oldest first, and leaves out its own pane's", () => {
        const items = () => [item("new"), item("mine"), item("old", { since: Date.now() - 10 * MINUTE, local: false })];
        const { container } = render(() => <ForemanStrip blockId="mine" data={data(items)} />);
        expect(names(container)).toEqual(["Agent-old", "Agent-new"]);
        expect(title(container)).toBe("Needs you (2)");
        expect(container.querySelector(".agent-foreman-strip-what")!.textContent).toContain("another window");
    });

    it("goes to where each row is answered", () => {
        const go = vi.fn();
        const { container } = render(() => <ForemanStrip blockId="mine" data={data(() => [item("a")], () => 2)} go={go} />);
        fireEvent.click(container.querySelector(".agent-foreman-strip-go")!);
        expect(go).toHaveBeenLastCalledWith({ to: "pane", item: expect.objectContaining({ blockId: "a" }) });
        expect(screen.getByText("Board: 2 tasks need you")).toBeTruthy();
        expect(title(container)).toBe("Needs you (3)");
        fireEvent.click(screen.getByText("Open board"));
        expect(go).toHaveBeenLastCalledWith({ to: "kanban" });
    });

    it("shows three rows and the rest behind +N more", () => {
        const items = () => ["a", "b", "c", "d", "e"].map((id, i) => item(id, { since: Date.now() - (9 - i) * MINUTE }));
        const { container } = render(() => <ForemanStrip blockId="mine" data={data(items)} />);
        expect(names(container)).toEqual(["Agent-a", "Agent-b", "Agent-c"]);
        fireEvent.click(screen.getByText("+2 more"));
        expect(names(container)).toHaveLength(5);
        fireEvent.click(screen.getByText("Show fewer"));
        expect(names(container)).toHaveLength(3);
    });

    it("keeps a row's button, and the keyboard on it, when the list changes around it", () => {
        const [items, setItems] = createSignal([item("a", { since: 1_000 })]);
        const { container } = render(() => <ForemanStrip blockId="mine" data={data(items)} />);
        const button = container.querySelector(".agent-foreman-strip-go") as HTMLButtonElement;
        setItems([item("a", { since: 1_000 }), item("b", { since: 2_000 })]);
        expect(container.querySelector(".agent-foreman-strip-go")).toBe(button);
    });

    it("folds to one line in a short pane, until Show", () => {
        vi.stubGlobal(
            "ResizeObserver",
            class {
                observe() {}
                disconnect() {}
            }
        );
        const height = vi.spyOn(HTMLElement.prototype, "clientHeight", "get").mockReturnValue(300);
        const { container } = render(() => <ForemanStrip blockId="mine" data={data(() => [item("a")], () => 3)} />);
        expect(title(container)).toBe("4 need you");
        expect(names(container)).toEqual([]);
        fireEvent.click(screen.getByText("Show"));
        expect(names(container)).toEqual(["Agent-a"]);
        expect(screen.getByText("Hide")).toBeTruthy();
        height.mockRestore();
    });

    it("says where to answer a Vault request in a browser tab, which cannot open the Vault", () => {
        const uses = () => [{ id: "u1", agent: "Builder", block_id: "", entry_label: "Token", requested_ms: Date.now() - MINUTE, goes_ahead: false, deadline_ms: 0 } as UseRequest];
        const { container } = render(() => <ForemanStrip blockId="mine" data={data(undefined, undefined, { uses })} browserTab />);
        expect(container.textContent).toContain("Answer in the AgentMux app");
        expect(container.querySelector(".agent-foreman-strip-go")).toBeNull();
    });
});

describe("ForemanPanelsFor", () => {
    const block = (seat: unknown) => () => ({ meta: { "agent:seat": seat } }) as unknown as Block;

    it("is drawn in the foreman's pane only, and follows the seat", () => {
        const [seat, setSeat] = createSignal<unknown>({ role: "leader" });
        const { container } = render(() => <ForemanPanelsFor blockId="mine" block={() => block(seat())()} />);
        expect(container.querySelector(".agent-foreman-strip")).toBeNull();
        setSeat({ role: "foreman" });
        expect(container.querySelector(".agent-foreman-strip")).not.toBeNull();
        setSeat(undefined);
        expect(container.querySelector(".agent-foreman-strip")).toBeNull();
    });

    it("is not drawn over another computer's agent", () => {
        const { container } = render(() => <ForemanPanelsFor blockId="mine" block={block({ role: "foreman" })} remote />);
        expect(container.querySelector(".agent-foreman-strip")).toBeNull();
    });
});
