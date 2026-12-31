// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** The Factory's Work tab: the tasks of the factories' boards, read with their steps, as a list and as a timeline. */

import { cleanup, fireEvent, render, screen, waitFor } from "@solidjs/testing-library";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import type { KanbanBoardInfo, KanbanTask } from "../kanban/kanban-types";
import { FactoryWork } from "./factory-work";
import { cutBoards, FINISHED_LIMIT, workItem } from "./factory-work-data";

const world = vi.hoisted(() => ({
    tasks: [] as unknown[],
    asked: [] as { board?: string; steps?: boolean; finished_since?: number }[],
}));

vi.mock("@/app/store/mps", () => ({ onMuxEvent: () => () => undefined }));
const opened = vi.fn();
vi.mock("@/app/deeplinks/open", () => ({ openDestination: async (...args: unknown[]) => opened(...args) }));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));
vi.mock("@/app/store/rpc-api", () => ({
    RpcApi: {
        KanbanListCommand: (_client: unknown, req: { board?: string; steps?: boolean; finished_since?: number }) => {
            world.asked.push(req);
            return Promise.resolve({ tasks: world.tasks });
        },
        KanbanTaskCommand: () => Promise.resolve({ task: {}, events: [] }),
    },
}));

const HOUR = 60 * 60 * 1000;
const board = { id: "id-shop", slug: "shop", name: "Shop" } as KanbanBoardInfo;

function task(id: string, state: string, steps: [number, string, Partial<{ waiting: boolean; ended: boolean }>?][], more: object = {}): KanbanTask {
    const now = Date.now();
    return {
        id,
        title: `task ${id}`,
        kind: "",
        state,
        attempts: 1,
        claimed_by: state === "claimed" ? "Pip" : "",
        created_at: now - 5 * HOUR,
        updated_at: now,
        holder: state === "claimed" ? { state: "working" } : null,
        card: { num: 1, pr_url: "", question: "", requested_by_kind: "operator", requested_by: "", filed_by: "", after: [] },
        steps: steps.map(([ago, step, extra]) => ({ at: now - ago * HOUR, step, waiting: false, ended: false, who: "", rebuilt: false, ...extra })),
        ...more,
    } as unknown as KanbanTask;
}

const show = () => render(() => <FactoryWork active boards={[board]} zoom={undefined} onOpen={() => undefined} />);

beforeEach(() => {
    world.asked = [];
    world.tasks = [
        task("working", "claimed", [[5, "backlog"], [2, "progress"]]),
        task("waiting-to-be-taken", "open", [[5, "backlog"]], { start_why: "Every builder agent is busy" }),
    ];
});
afterEach(cleanup);

describe("the Work tab", () => {
    it("asks each factory's board for its tasks with their steps, back to the range chosen", async () => {
        show();
        await waitFor(() => expect(screen.getByText("task working")).toBeTruthy());
        expect(world.asked[0]).toMatchObject({ board: "shop", steps: true });
        expect(world.asked[0].finished_since).toBeGreaterThan(Date.now() - 8 * 24 * HOUR);
        expect(screen.getByText("task waiting-to-be-taken")).toBeTruthy();
        expect(screen.getByText("Every builder agent is busy")).toBeTruthy();
    });

    it("draws only what has started in the timeline, and says how many haven't", async () => {
        show();
        await waitFor(() => expect(screen.getByText("task working")).toBeTruthy());
        fireEvent.click(screen.getByText("Timeline"));
        expect(screen.getByText("task working")).toBeTruthy();
        expect(screen.queryByText("task waiting-to-be-taken")).toBeNull();
        expect(screen.getByText(/only in the List: 1/)).toBeTruthy();
        expect(screen.getByText(/isn't recorded/)).toBeTruthy();
    });

    it("opens a picked task inside the app", async () => {
        show();
        await waitFor(() => expect(screen.getByText("task working")).toBeTruthy());
        fireEvent.click(screen.getByText("task working"));
        fireEvent.click(screen.getByText("Open task"));
        expect(opened.mock.calls[0]?.[0]).toBe("agentmux://kanban/board/shop/task/1");
    });
});

describe("a task as work", () => {
    it("began with its first step past waiting to be taken, and ended with the row that ends it", () => {
        const done = workItem(task("done", "done", [[5, "backlog"], [3, "progress"], [1, "merged", { ended: true }]]), board);
        expect(done.result).toBe("done");
        expect(Math.round((done.endedAt! - done.startedAt!) / HOUR)).toBe(2);
    });

    it("waits for the person when its holder asked, and has not started while it waits to be taken", () => {
        expect(workItem(task("asked", "blocked", [[2, "needs", { waiting: true }]]), board).result).toBe("needs_attention");
        const open = workItem(task("open", "open", [[2, "backlog"]]), board);
        expect([open.result, open.startedAt]).toEqual(["queued", null]);
    });
});

describe("finished work that does not fit one read", () => {
    it("names the board whose finished tasks are not all listed", () => {
        const full = Array.from({ length: FINISHED_LIMIT }, () => ({ state: "done" }) as KanbanTask);
        const bakery = { ...board, slug: "bakery", name: "Bakery" };
        expect(cutBoards([full, full.slice(1)], [board, bakery])).toEqual(["Shop"]);
    });
});

describe("a factory asked for", () => {
    it("is shown once, and said to have been, so a later visit to the tab is not sent back to it", async () => {
        const used = vi.fn();
        render(() => <FactoryWork active boards={[board]} zoom={undefined} onOpen={() => undefined} asked={{ slug: "shop" }} onAsked={used} />);
        await waitFor(() => expect(used).toHaveBeenCalledTimes(1));
    });
});
