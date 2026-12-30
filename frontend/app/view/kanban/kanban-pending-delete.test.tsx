// @vitest-environment jsdom
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { cleanup, fireEvent, render } from "@solidjs/testing-library";
import { createSignal } from "solid-js";
import { afterEach, describe, expect, it, vi } from "vitest";

import { KanbanPendingDeletes } from "./kanban-pending-delete";
import type { KanbanSectionState } from "./kanban-section-state";
import type { KanbanBoardInfo } from "./kanban-types";

afterEach(cleanup);

const board = (slug: string, pending: number | null) =>
    ({ slug, name: slug.toUpperCase(), total: 3, pending_delete_at: pending }) as KanbanBoardInfo;

describe("a board counting down to deletion", () => {
    it("is said on the board, with the veto, and goes when the veto is in", () => {
        const [boards, setBoards] = createSignal([board("main", null), board("work", Date.now() + 9_000)]);
        const act = vi.fn(async () => ({}));
        const s = { boards, model: { act }, visible: () => true } as unknown as KanbanSectionState;
        const view = render(() => <KanbanPendingDeletes s={s} />);
        expect(view.container.textContent).toContain("WORK and its 3 task(s) are about to be deleted");
        expect(view.container.textContent).not.toContain("MAIN");
        fireEvent.click(view.getByRole("button", { name: /Keep it/ }));
        expect(act).toHaveBeenCalledWith({ action: "board_cancel_delete", board: "work" });
        setBoards([board("main", null), board("work", null)]);
        expect(view.container.textContent).toBe("");
    });

    it("counts down only while the board is shown, and is right at once when it is shown again", () => {
        vi.useFakeTimers();
        try {
            const [visible, setVisible] = createSignal(true);
            const s = { boards: () => [board("work", Date.now() + 60_000)], model: {}, visible } as unknown as KanbanSectionState;
            const view = render(() => <KanbanPendingDeletes s={s} />);
            const shown = () => view.container.textContent;
            vi.advanceTimersByTime(5_000);
            expect(shown()).toContain("55");
            setVisible(false);
            vi.advanceTimersByTime(20_000);
            expect(shown()).toContain("55");
            setVisible(true);
            expect(shown()).toContain("35");
        } finally {
            vi.useRealTimers();
        }
    });
});
