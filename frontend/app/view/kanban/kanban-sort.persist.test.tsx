// @vitest-environment jsdom
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// A section's sort choice kept in the pane's `kanban:sort` meta (SPEC_KANBAN_SECTION_SORT_2026_12_20.md
// D9): the pane instance writes it, a remount (restart) reads it back, and switching boards shows the
// other board's sorts.

import { cleanup, fireEvent, render, screen, waitFor, within } from "@solidjs/testing-library";
import { createSignal } from "solid-js";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const h = vi.hoisted(() => ({ board: null as any }));

vi.mock("@/app/store/rpc-api", () => ({
    RpcApi: {
        KanbanListCommand: async () => h.board,
        KanbanStageCountsCommand: async () => ({ board: "main", now: 0, stages: [] }),
        KanbanActCommand: async () => ({}),
        IdentityAccountAvailabilityCommand: async () => ({ episodes: [] }),
        ListAgentDefinitionsCommand: async () => [],
        SetConfigCommand: async () => undefined,
    },
}));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));
vi.mock("@/app/store/mps", () => ({ onMuxEvent: () => () => {} }));
vi.mock("@/app/store/config-signals", async (orig) => ({
    ...(await orig<typeof import("@/app/store/config-signals")>()),
    settingsAtom: () => ({}),
}));
vi.mock("@/app/util/reveal-block", () => ({ revealBlock: () => undefined }));
vi.mock("./kanban-card", () => ({
    AgentChip: (p: { name: string }) => <span class="stub-chip">{p.name}</span>,
    KanbanCard: (p: { task: KanbanTask }) => <div data-testid={`card-${p.task.id}`} />,
    UntrackedCard: () => null,
    agentStateWords: (s: string) => s,
}));
vi.mock("./kanban-drawer", () => ({ KanbanDrawer: () => null }));
vi.mock("./kanban-new-task", () => ({ KanbanNewTask: () => null }));

import type { PaneTabHostContext } from "@/app/store/pane-tab-registry";
import { resetBoardFollowing } from "./kanban-follow";
import { create } from "./kanban-instance";
import { toStageSet, defaultStages } from "./kanban-stages";
import type { KanbanTask } from "./kanban-types";

function task(id: string, num: number, over: Omit<Partial<KanbanTask>, "card"> & { card?: Partial<KanbanTask["card"]> } = {}): KanbanTask {
    const { card, ...rest } = over;
    return {
        id,
        title: id,
        payload: "",
        kind: "",
        target_agent: "",
        target_agent_uid: "",
        priority: 0,
        state: "review",
        claimed_by: "",
        claimed_by_uid: "",
        attempts: 0,
        max_attempts: 3,
        created_by: "operator",
        created_at: 1000,
        updated_at: 1000,
        result: "",
        holder: null,
        card: {
            num,
            repo: "",
            branch: "",
            pr_url: "",
            review_required: false,
            checklist: [],
            question: "",
            note: "",
            requested_by: "",
            requested_by_kind: "",
            request_text: "",
            filed_by: "",
            updated_at: 1000,
            after: [],
            ...card,
        },
        ...rest,
    } as unknown as KanbanTask;
}

function boardInfo(slug: string, name: string, isDefault = false) {
    return {
        id: slug,
        slug,
        name,
        tier: "local",
        readable: true,
        agents: [],
        default: isDefault,
        archived: false,
        open: 0,
        total: 0,
        stages: toStageSet(defaultStages()),
        stages_rev: 0,
        stages_default: true,
        stages_error: null,
    };
}

function settle(ms = 60) {
    return new Promise((r) => setTimeout(r, ms));
}

function mountPane(initial: Record<string, unknown>) {
    const [meta, setMetaSignal] = createSignal<Record<string, unknown>>(initial);
    const written: Record<string, unknown>[] = [];
    const ctx = {
        blockId: "k1",
        meta,
        setMeta: async (patch: Record<string, unknown>) => {
            written.push(patch);
            setMetaSignal((prev) => ({ ...prev, ...patch }));
        },
        visibility: () => "active",
    } as unknown as PaneTabHostContext;
    const instance = create(ctx);
    const view = render(() => <>{instance.component({ ctx })}</>);
    return { ...view, meta, written };
}

const column = (label: string) => screen.getByRole("region", { name: label });
const head = (label: string) => column(label).querySelector(".kanban-column__head") as HTMLElement;
const cardIds = () =>
    Array.from(column("Review").querySelectorAll("[data-testid^=card-]")).map((el) => el.getAttribute("data-testid"));

beforeEach(() => {
    resetBoardFollowing();
    class FakeResizeObserver {
        observe() {}
        disconnect() {}
    }
    (globalThis as any).ResizeObserver = FakeResizeObserver;
    h.board = {
        tasks: [
            task("r1", 1, { updated_at: 100 }),
            task("r2", 2, { updated_at: 300 }),
            task("w1", 10, { updated_at: 100, card: { board: "work" } }),
            task("w2", 20, { updated_at: 300, card: { board: "work" } }),
        ],
        agents: [],
        boards: [boardInfo("main", "Main", true), boardInfo("work", "Work")],
        board: "all",
        default_board: "main",
        stamp: 1,
        now: 1,
    };
});
afterEach(cleanup);

describe("kanban:sort in the pane's meta", () => {
    it("writes the choice, holds it through the meta round-trip, and reads it back after a remount", async () => {
        const first = mountPane({});
        await screen.findByRole("region", { name: "Review" });
        await settle();
        expect(cardIds()).toEqual(["card-r2", "card-r1"]);
        within(head("Review")).getByRole("button", { name: "Sort Review: manual order" });

        fireEvent.click(within(head("Review")).getByRole("button", { name: "Sort Review: manual order" }));
        const rows = await screen.findAllByRole("menuitemradio");
        fireEvent.click(rows[1]);
        await waitFor(() =>
            expect(first.written).toContainEqual({ "kanban:sort": { main: { review: "updated:desc" } } })
        );
        // updated desc: r3? no: r2 (300) before r1 (100); number asc would be r1 then r2.
        expect(cardIds()).toEqual(["card-r2", "card-r1"]);
        await within(head("Review")).findByRole("button", { name: "Sort Review: Date updated, newest first" });
        first.unmount();

        // A remount with what was stored is a restart: the sort is still on.
        const second = mountPane({ ...first.meta() });
        await screen.findByRole("region", { name: "Review" });
        await settle();
        await within(head("Review")).findByRole("button", { name: "Sort Review: Date updated, newest first" });

        // Choosing Manual order removes the entry from the pane's meta.
        fireEvent.click(within(head("Review")).getByRole("button", { name: "Sort Review: Date updated, newest first" }));
        const again = await screen.findAllByRole("menuitemradio");
        fireEvent.click(again[0]);
        await waitFor(() => expect(second.written).toContainEqual({ "kanban:sort": {} }));
        await within(head("Review")).findByRole("button", { name: "Sort Review: manual order" });
    });

    it("shows the other board's sorts when the board switches", async () => {
        mountPane({
            "kanban:sort": {
                main: { review: "updated:desc" },
                work: { review: "number:asc" },
            },
        });
        await screen.findByRole("region", { name: "Review" });
        await settle();
        await within(head("Review")).findByRole("button", { name: "Sort Review: Date updated, newest first" });
        expect(cardIds()).toEqual(["card-r2", "card-r1"]);

        fireEvent.click(screen.getByTestId("kanban-board-picker"));
        const items = await screen.findAllByRole("menuitemradio");
        const work = items.find((el) => el.textContent?.includes("Work"))!;
        fireEvent.click(work);
        await waitFor(() => expect(cardIds()).toEqual(["card-w1", "card-w2"]));
        await within(head("Review")).findByRole("button", { name: "Sort Review: Task number, lowest first" });
    });
});
