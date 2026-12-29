// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { beforeEach, describe, expect, it, vi } from "vitest";

const h = vi.hoisted(() => ({ setConfig: [] as Record<string, unknown>[], refusal: "", pushed: [] as unknown[] }));
vi.mock("@/app/store/flash-notifications", () => ({ pushNotification: (n: unknown) => void h.pushed.push(n) }));

vi.mock("@/store/rpc-api", () => ({
    RpcApi: {
        SetConfigCommand: async (_client: unknown, data: Record<string, unknown>) => {
            h.setConfig.push(data);
            if (h.refusal) throw new Error(h.refusal);
        },
    },
}));
vi.mock("@/store/rpc-util", () => ({ TabRpcClient: {} }));

import { KANBAN_REMINDERS_SETTING, kanbanRemindersOn, setKanbanReminders } from "./kanban-reminders";

describe("the Kanban's backlog reminder setting", () => {
    beforeEach(() => {
        h.setConfig.length = 0;
        h.pushed.length = 0;
        h.refusal = "";
    });

    it("is off unless turned on, as srv reads it", () => {
        expect(kanbanRemindersOn(undefined)).toBe(false);
        expect(kanbanRemindersOn({})).toBe(false);
        expect(kanbanRemindersOn({ [KANBAN_REMINDERS_SETTING]: false })).toBe(false);
        expect(kanbanRemindersOn({ [KANBAN_REMINDERS_SETTING]: "true" })).toBe(false);
        expect(kanbanRemindersOn({ [KANBAN_REMINDERS_SETTING]: true })).toBe(true);
    });

    it("writes the one key both switches read", async () => {
        setKanbanReminders(true);
        setKanbanReminders(false);
        await vi.waitFor(() => expect(h.setConfig).toHaveLength(2));
        expect(h.setConfig).toEqual([{ "kanban:reminders": true }, { "kanban:reminders": false }]);
    });

    it("says so, with the line of settings.json that is wrong, when the switch was not saved", async () => {
        // srv writes nothing while the file has a mistake in it (crates/common/src/settings_file.rs).
        h.refusal = "setconfig write: settings.json has an error at line 4, column 3: expected `,` or `}`";
        setKanbanReminders(true);
        await vi.waitFor(() => expect(h.pushed).toHaveLength(1));
        expect(h.pushed[0]).toMatchObject({ title: "Setting not saved", message: "settings.json has an error at line 4, column 3: expected `,` or `}`" });
    });
});
