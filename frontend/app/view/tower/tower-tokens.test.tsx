// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Tower's Tokens view: it reads srv's roll-up for the picked board and range, again on a new pick, and shows an
// error beside the last answer instead of replacing it.

import { cleanup, fireEvent, render, waitFor } from "@solidjs/testing-library";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const { tokens, list } = vi.hoisted(() => ({ tokens: vi.fn(), list: vi.fn() }));
vi.mock("@/app/store/rpc-api", () => ({ RpcApi: { KanbanTokensCommand: tokens, KanbanListCommand: list } }));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));

import { boardOptions, TokensView } from "./tower-tokens";
import { towerViewTabs } from "./tower-view-tabs";
import type { KanbanBoardInfo, KanbanTokensRollup } from "../kanban/kanban-types";

const answer = (over: Partial<KanbanTokensRollup> = {}): KanbanTokensRollup => ({
    board: "all",
    range: "30d",
    merged: { tasks: 3, median: 900_000, p90: 2_000_000 },
    by_kind: [{ kind: "build", tasks: 3, median: 900_000, p90: 2_000_000 }],
    stages: [{ name: "progress", total: 2_000_000 }],
    cache_hit: 0.9,
    not_counted: 0,
    apart: { cancelled: { tasks: 0, total: 0 }, failed: { tasks: 0, total: 0 } },
    top: [{ ref: "#7", title: "A build", total: 1_500_000 }],
    ...over,
});

beforeEach(() => {
    tokens.mockReset();
    list.mockReset();
    list.mockResolvedValue({ boards: [{ slug: "main", name: "Main", archived: false }] });
});
afterEach(cleanup);

describe("TokensView", () => {
    it("reads the roll-up for every board over 30 days and shows it", async () => {
        tokens.mockResolvedValue(answer());
        const { container } = render(() => <TokensView />);
        await waitFor(() => expect(container.textContent).toContain("3 merged tasks"));
        expect(tokens).toHaveBeenCalledWith({}, { board: "all", range: "30d" });
    });

    it("reads again when another range is picked, keeping the last answer until the new one arrives", async () => {
        tokens.mockResolvedValueOnce(answer()).mockReturnValueOnce(new Promise(() => {}));
        const { container, getByText } = render(() => <TokensView />);
        await waitFor(() => expect(container.textContent).toContain("3 merged tasks"));
        fireEvent.click(getByText("7 days"));
        await waitFor(() => expect(tokens).toHaveBeenLastCalledWith({}, { board: "all", range: "7d" }));
        expect(container.textContent).toContain("3 merged tasks");
    });

    it("says why when the read fails, and never invents figures", async () => {
        tokens.mockRejectedValue(new Error("refused"));
        const { container } = render(() => <TokensView />);
        await waitFor(() => expect(container.textContent).toContain("Could not read the tasks' tokens: refused"));
        expect(container.textContent).not.toContain("merged task");
    });
});

describe("the Tokens tab and board picker", () => {
    it("lists every board, then each live board by name", () => {
        const boards = [{ slug: "work", name: "Work" }] as KanbanBoardInfo[];
        expect(boardOptions(boards).map((o) => [o.value, o.label])).toEqual([
            ["all", "All boards"],
            ["work", "Work"],
        ]);
    });

    it("is a tab of this computer's own view only", () => {
        const local = { hasTasks: () => true, remote: () => false } as never;
        const remote = { hasTasks: () => true, remote: () => true } as never;
        expect(towerViewTabs(local).map((t) => t.id)).toContain("tokens");
        expect(towerViewTabs(remote).map((t) => t.id)).not.toContain("tokens");
    });
});
