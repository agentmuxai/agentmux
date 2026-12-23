// @vitest-environment jsdom
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { cleanup, fireEvent, render, waitFor } from "@solidjs/testing-library";
import { createSignal } from "solid-js";
import { afterEach, describe, expect, it, vi } from "vitest";

import type { KanbanSectionState } from "./kanban-section-state";
import { BoardShare, type ShareStatus } from "./kanban-share";
import type { KanbanBoardInfo, KanbanShareStatus } from "./kanban-types";

afterEach(cleanup);

const board = { id: "b1", slug: "work", name: "Work" } as KanbanBoardInfo;

function setup(start: KanbanShareStatus) {
    const act = vi.fn(async (req: { action: string }) =>
        req.action === "share_preview" ? { board: "Work", cards: 4, computers: ["Area54"] } : { ok: true }
    );
    const [status, setStatus] = createSignal(start);
    const share = { status, refresh: vi.fn(async () => {}) } as ShareStatus;
    const s = { model: { act } } as unknown as KanbanSectionState;
    const view = render(() => <BoardShare s={s} b={board} share={share} />);
    return { act, view, setStatus, share };
}

describe("sharing a board", () => {
    it("says how many cards go to which computers before anything is switched on", async () => {
        const { act, view } = setup({ boards: [], waiting: [] });
        fireEvent.click(view.getByRole("button", { name: /Share on this network/ }));
        await waitFor(() => expect(view.container.textContent).toContain("Cards to send: 4. Computers: Area54."));
        expect(act).toHaveBeenCalledTimes(1);
        expect(act).toHaveBeenCalledWith({ action: "share_preview", board: "work" });
        fireEvent.click(view.getByRole("button", { name: "Share" }));
        await waitFor(() => expect(act).toHaveBeenCalledWith({ action: "share_on", board: "work" }));
    });

    it("sends nothing when the person backs out", async () => {
        const { act, view } = setup({ boards: [], waiting: [] });
        fireEvent.click(view.getByRole("button", { name: /Share on this network/ }));
        await waitFor(() => expect(view.getByRole("button", { name: "Cancel" })).toBeTruthy());
        fireEvent.click(view.getByRole("button", { name: "Cancel" }));
        expect(act).toHaveBeenCalledTimes(1);
        expect(view.getByRole("button", { name: /Share on this network/ })).toBeTruthy();
    });

    it("shows a shared board, stops it, and lets a waiting computer in on the person's yes", async () => {
        const { act, view, share } = setup({
            boards: [{ board: "b1", on: true, by: "", founded_here: true, computers: 1, dropped: 0 }],
            waiting: [
                { board: "b1", machine: "m2", label: "Mac" },
                { board: "other", machine: "m3", label: "Elsewhere" },
            ],
        });
        expect(view.container.textContent).toContain("Shared, other computers: 1");
        expect(view.container.textContent).toContain("Switched on by you");
        expect(view.container.textContent).toContain("Mac asks to join this board");
        expect(view.container.textContent).not.toContain("Elsewhere");
        fireEvent.click(view.getByRole("button", { name: "Let it in" }));
        await waitFor(() => expect(act).toHaveBeenCalledWith({ action: "share_allow", board: "work", machine: "m2" }));
        await waitFor(() => expect(share.refresh).toHaveBeenCalled());
        fireEvent.click(view.getByRole("button", { name: "Stop sharing" }));
        await waitFor(() => expect(act).toHaveBeenCalledWith({ action: "share_off", board: "work" }));
    });

    it("says on the board which agent switched it, and offers to share it again once off", () => {
        const { view, setStatus } = setup({ boards: [{ board: "b1", on: true, by: "Naki-2", founded_here: true, computers: 0, dropped: 0 }], waiting: [] });
        expect(view.container.textContent).toContain("Switched on by Naki-2");
        setStatus({ boards: [{ board: "b1", on: false, by: "Loap-3", founded_here: true, computers: 0, dropped: 0 }], waiting: [] });
        expect(view.container.textContent).toContain("Switched off by Loap-3");
        expect(view.queryByRole("button", { name: "Stop sharing" })).toBeNull();
        expect(view.getByRole("button", { name: /Share on this network/ })).toBeTruthy();
        setStatus({ boards: [{ board: "b1", on: true, by: null, founded_here: false, computers: 1, dropped: 0 }], waiting: [] });
        expect(view.container.textContent).not.toContain("Switched");
    });
});
