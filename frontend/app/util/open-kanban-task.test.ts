// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** A person's open of a task goes through the resolver's typed wrapper (R11a, R15), whoever asks for it. */

import { beforeEach, describe, expect, it, vi } from "vitest";

const openTask = vi.hoisted(() => vi.fn(async (..._args: unknown[]) => ({ outcome: "opened", label: "" })));
vi.mock("@/app/deeplinks/open", () => ({ openWrappers: async () => ({ openTask }) }));

import { openKanbanTask } from "./open-kanban-task";
import { openTaskLink } from "@/app/element/link-destinations";
import { openTaskEntity } from "@/app/links/entities/openers";

const PERSON = { kind: "person", via: "click" };

beforeEach(() => openTask.mockClear());

describe("openKanbanTask", () => {
    it("passes a refusal on, to a task link and to a recognised task", async () => {
        const refused = { outcome: "refused", label: "", reason: { code: "rate_limited", text: "Too many links at once." } };
        openTask.mockResolvedValueOnce(refused).mockResolvedValueOnce(refused);
        await expect(openTaskLink(12)).resolves.toBe("Too many links at once.");
        const result = await openTaskEntity({ kind: "task", number: 3 } as Parameters<typeof openTaskEntity>[0], {});
        expect(result).toEqual({ ok: false, reason: "Too many links at once." });
    });

    it("is a person's click on the task, on the board it names or the default one", async () => {
        await openKanbanTask({ number: 12 });
        expect(openTask).toHaveBeenLastCalledWith({ number: 12 }, { source: PERSON });
        await openKanbanTask({ number: 7, board: "work" });
        expect(openTask).toHaveBeenLastCalledWith({ number: 7, board: "work" }, { source: PERSON });
    });

    it("floats a new Kanban when asked", async () => {
        await openKanbanTask({ number: 12 }, { floating: true });
        expect(openTask).toHaveBeenLastCalledWith({ number: 12 }, { source: PERSON, floating: true });
    });

    it("is where a task link and a recognised task end, floating or not", async () => {
        await openTaskLink(14995);
        expect(openTask).toHaveBeenLastCalledWith({ number: 14995 }, { source: PERSON });
        await openTaskLink(12, { floating: true });
        expect(openTask).toHaveBeenLastCalledWith({ number: 12 }, { source: PERSON, floating: true });
        await openTaskEntity({ kind: "task", number: 3, board: "work" } as Parameters<typeof openTaskEntity>[0], {});
        expect(openTask).toHaveBeenLastCalledWith({ number: 3, board: "work" }, { source: PERSON });
        await openTaskEntity({ kind: "task", number: 4 } as Parameters<typeof openTaskEntity>[0], { floating: true });
        expect(openTask).toHaveBeenLastCalledWith({ number: 4 }, { source: PERSON, floating: true });
    });
});
