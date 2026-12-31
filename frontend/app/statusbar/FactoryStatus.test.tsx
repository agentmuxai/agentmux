// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** The status bar's Factory item: nothing with no factory, the most pressing state, and a panel that leads to the tasks. */

import { cleanup, fireEvent, render, screen, waitFor } from "@solidjs/testing-library";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import type { KanbanTask } from "../view/kanban/kanban-types";
import { FactoryStatus } from "./FactoryStatus";

const world = vi.hoisted(() => ({
    boards: [] as unknown[],
    tasks: [] as unknown[],
    /** Why reading a board's tasks fails, or "". */
    fails: "",
    moved: [] as (() => void)[],
    level: "active",
    attention: [] as ((level: string) => void)[],
    reads: 0,
    /** Board list reads left to fail. */
    boardFails: 0,
}));
const opened = vi.hoisted(() => vi.fn());
const metaSet = vi.hoisted(() => vi.fn());

vi.mock("@/app/store/mps", () => ({
    onMuxEvent: (_event: string, handler: () => void) => {
        world.moved.push(handler);
        return () => undefined;
    },
}));
vi.mock("./status-bar-fit", () => ({ refitStatusBar: () => {} }));
vi.mock("@/app/attention/attention", () => ({
    attentionLevel: () => world.level,
    onAttention: (listener: (level: string) => void) => {
        world.attention.push(listener);
        return () => undefined;
    },
}));
vi.mock("@/app/deeplinks/open", () => ({
    openDestination: async (...args: unknown[]) => {
        opened(...args);
        return { outcome: "opened", label: "Factory", blockId: "pane-1" };
    },
}));
vi.mock("@/app/store/block-meta", () => ({ setBlockMeta: metaSet }));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));
vi.mock("@/app/store/rpc-api", () => ({
    RpcApi: {
        KanbanListCommand: (_client: unknown, req: { boards_only?: boolean }) => {
            world.reads += 1;
            if (req.boards_only) {
                if (world.boardFails-- > 0) return Promise.reject(new Error("no answer"));
                return Promise.resolve({ boards: world.boards });
            }
            return world.fails ? Promise.reject(new Error(world.fails)) : Promise.resolve({ tasks: world.tasks });
        },
    },
}));

const HOUR = 60 * 60 * 1000;
const shop = { id: "id-shop", slug: "shop", name: "Shop", factory: true, archived: false };
const plain = { id: "id-main", slug: "main", name: "Main", factory: false, archived: false };

let num = 0;
/** A task in `state`; `ago` is when its last step ended, for one that stopped. */
function task(state: string, ago?: number): KanbanTask {
    num += 1;
    const at = Date.now() - (ago ?? 0);
    return {
        id: `t${num}`,
        title: `task ${num}`,
        state,
        claimed_by: state === "claimed" ? "Pip" : "",
        holder: state === "claimed" ? { state: "working" } : null,
        created_at: at - HOUR,
        updated_at: at,
        steps: ago === undefined ? [] : [{ step: "needs", at, ended: true }],
        card: { num, requested_by_kind: "operator" },
    } as unknown as KanbanTask;
}

const chip = () => screen.findByTestId("status-factory");

beforeEach(() => {
    num = 0;
    world.boards = [plain, shop];
    world.tasks = [];
    world.fails = "";
    world.moved = [];
    world.level = "active";
    world.attention = [];
    world.reads = 0;
    world.boardFails = 0;
});

afterEach(() => {
    cleanup();
    vi.clearAllMocks();
});

describe("FactoryStatus", () => {
    it("is not there with no factory", async () => {
        world.boards = [plain];
        world.tasks = [task("claimed")];
        render(() => <FactoryStatus />);
        await new Promise((done) => setTimeout(done, 0));
        expect(screen.queryByTestId("status-factory")).toBeNull();
    });

    it.each([
        ["a task that waits, over the others", () => [task("claimed"), task("failed", HOUR), task("blocked")], "1 waiting for you"],
        ["a failure of the last day, over work", () => [task("claimed"), task("failed", HOUR)], "1 stopped"],
        ["work, when an old failure and a cancelled task are all that stopped", () => [task("claimed"), task("claimed"), task("failed", 25 * HOUR), task("cancelled", HOUR)], "2 working"],
        ["the name alone, with nothing going on", () => [task("open"), task("done", HOUR)], "Factory"],
    ])("says %s", async (_what, tasks, words) => {
        world.tasks = tasks();
        render(() => <FactoryStatus />);
        await waitFor(async () => expect((await chip()).querySelector(".status-factory-words")?.textContent).toBe(words));
    });

    it("lists five of a factory's tasks, the waiting first, and opens the Work tab for the rest", async () => {
        world.tasks = [...Array.from({ length: 6 }, () => task("claimed")), task("review")];
        render(() => <FactoryStatus />);
        await waitFor(async () => expect((await chip()).textContent).toContain("1 waiting for you"));
        fireEvent.click(await chip());
        const lines = await waitFor(() => {
            const found = [...document.querySelectorAll(".status-factory-panel__line")];
            expect(found).toHaveLength(6);
            return found;
        });
        expect(lines[0].textContent).toContain("task 7");
        expect(lines[0].textContent).toContain("waiting for you");
        expect(lines[5].textContent).toBe("and 2 more");
        fireEvent.click(lines[5]);
        await waitFor(() => expect(metaSet).toHaveBeenCalledWith("pane-1", { "factory:section": "work", "factory:workOf": "shop" }));
    });

    it("says the tasks could not be read, not that nothing is going on", async () => {
        world.fails = "no answer";
        render(() => <FactoryStatus />);
        const item = await chip();
        expect(item.getAttribute("aria-label")).toBe("Factories: could not read the tasks");
        fireEvent.click(item);
        await screen.findByText("Could not read the tasks");
        expect(screen.queryByText("Nothing going on")).toBeNull();
    });

    it("keeps the focus on a line when the tasks are read again", async () => {
        vi.useFakeTimers({ shouldAdvanceTime: true });
        try {
            world.tasks = [task("claimed")];
            render(() => <FactoryStatus />);
            fireEvent.click(await chip());
            const line = (await screen.findByText("task 1")).closest("button")!;
            line.focus();
            // The same task, read again as a new object.
            world.tasks = [{ ...(world.tasks[0] as KanbanTask), title: "task 1, renamed" }];
            world.moved.forEach((moved) => moved());
            await vi.advanceTimersByTimeAsync(6_000);
            await screen.findByText("task 1, renamed");
            expect(document.activeElement).toBe(line);
        } finally {
            vi.useRealTimers();
        }
    });

    it("says an agent has started to wait, which moves no queue, and reads nothing for a window nobody sees", async () => {
        vi.useFakeTimers({ shouldAdvanceTime: true });
        try {
            world.tasks = [task("claimed")];
            render(() => <FactoryStatus />);
            await waitFor(async () => expect((await chip()).textContent).toContain("1 working"));
            const see = (level: string) => {
                world.level = level;
                world.attention.forEach((listener) => listener(level));
            };
            see("away");
            const before = world.reads;
            world.tasks = [{ ...(world.tasks[0] as KanbanTask), holder: { state: "waiting" } } as KanbanTask];
            await vi.advanceTimersByTimeAsync(65_000);
            expect(world.reads).toBe(before);
            see("active");
            await waitFor(async () => expect((await chip()).textContent).toContain("1 waiting for you"));
            world.tasks = [{ ...(world.tasks[0] as KanbanTask), holder: { state: "working" } } as KanbanTask];
            await vi.advanceTimersByTimeAsync(31_000);
            await waitFor(async () => expect((await chip()).textContent).toContain("1 working"));
        } finally {
            vi.useRealTimers();
        }
    });

    it("appears once a failed first read of the boards succeeds, and closes its panel with its last factory", async () => {
        vi.useFakeTimers({ shouldAdvanceTime: true });
        try {
            world.boardFails = 1;
            world.tasks = [task("claimed")];
            render(() => <FactoryStatus />);
            await vi.advanceTimersByTimeAsync(31_000);
            fireEvent.click(await chip());
            await screen.findByRole("dialog");
            world.boards = [plain];
            await vi.advanceTimersByTimeAsync(31_000);
            await waitFor(() => expect(screen.queryByTestId("status-factory")).toBeNull());
            world.boards = [plain, shop];
            await vi.advanceTimersByTimeAsync(31_000);
            await chip();
            expect(screen.queryByRole("dialog")).toBeNull();
        } finally {
            vi.useRealTimers();
        }
    });

    it("opens a line's task on its board", async () => {
        world.tasks = [task("claimed")];
        render(() => <FactoryStatus />);
        await waitFor(async () => expect((await chip()).textContent).toContain("1 working"));
        fireEvent.click(await chip());
        fireEvent.click(await screen.findByText("task 1"));
        await waitFor(() => expect(opened.mock.calls[0]?.[0]).toBe("agentmux://kanban/board/shop/task/1"));
    });
});
