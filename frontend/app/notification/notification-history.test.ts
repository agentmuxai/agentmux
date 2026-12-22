// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import type { NotificationRow } from "@/types/rpc/NotificationRow";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import {
    flush,
    isRecorded,
    markNotificationRead,
    MAX_QUEUED_ROWS,
    MAX_RECORD_ATTEMPTS,
    queuedRows,
    recordNotification,
    resetNotificationHistory,
    setHistoryRecording,
    RETRY_MS,
    rowOf,
    startNotificationHistory,
    type HistoryApi,
} from "./notification-history";

const toast = (over: Partial<NotificationType> = {}): NotificationType => ({
    id: "t1",
    icon: "triangle-exclamation",
    title: "Could not move",
    message: "The agent could not be moved.",
    timestamp: "",
    type: "error",
    ...over,
});

type Fake = HistoryApi & { recorded: NotificationRow[]; read: string[][]; failing: boolean };

function fakeApi(): Fake {
    const fake: Fake = {
        recorded: [],
        read: [],
        failing: false,
        record: async (row) => {
            if (fake.failing) throw new Error("EC-TIME: timeout waiting for response");
            fake.recorded.push(row);
        },
        markRead: async (ids) => {
            fake.read.push(ids);
        },
    };
    return fake;
}

const settle = () => new Promise((r) => setTimeout(r, 0));

describe("what is recorded", () => {
    it("is a toast with an id unless its sender says it is not", () => {
        expect(isRecorded({ id: "a" })).toBe(true);
        expect(isRecorded({ id: "a", history: true })).toBe(true);
        expect(isRecorded({ id: "a", history: false })).toBe(false);
        expect(isRecorded({})).toBe(false);
    });

    it("becomes a row with the toast's words, its source and its key and params", () => {
        const row = rowOf(toast({ source: "agents", messageKey: "agent.moved", messageParams: { name: "Wren" } }), 1234);
        expect(row).toMatchObject({
            id: "t1",
            at_ms: 1234,
            source: "agents",
            type: "error",
            icon: "triangle-exclamation",
            title: "Could not move",
            text: "The agent could not be moved.",
            message_key: "agent.moved",
            message_params: '{"name":"Wren"}',
            action: "",
            state: "unread",
        });
    });

    it("keeps a durable action as JSON, and drops one the parser would not take back", () => {
        const kept = rowOf(toast({ durableAction: { kind: "open-settings", page: "agents" } }), 1);
        expect(JSON.parse(kept.action)).toEqual({ kind: "open-settings", page: "agents" });
        expect(rowOf(toast({ durableAction: { kind: "open-url", url: "http://insecure.example" } }), 1).action).toBe("");
    });

    it("defaults the source to app, the type to info and the params to none", () => {
        const row = rowOf(toast({ type: undefined }), 1);
        expect(row.source).toBe("app");
        expect(row.type).toBe("info");
        expect(row.message_params).toBe("");
    });
});

describe("sending", () => {
    let api: Fake;
    beforeEach(() => {
        api = fakeApi();
        resetNotificationHistory(api);
    });
    afterEach(() => resetNotificationHistory());

    it("waits until the window starts the history, then sends in order", async () => {
        recordNotification(toast({ id: "a" }), 1);
        recordNotification(toast({ id: "b" }), 2);
        await settle();
        expect(api.recorded).toEqual([]);
        expect(queuedRows().map((r) => r.id)).toEqual(["a", "b"]);
        startNotificationHistory();
        await settle();
        expect(api.recorded.map((r) => r.id)).toEqual(["a", "b"]);
        expect(queuedRows()).toEqual([]);
    });

    it("keeps nothing while the setting notify:history is off, and starts again when it is on", async () => {
        startNotificationHistory();
        let on = false;
        setHistoryRecording(() => on);
        recordNotification(toast({ id: "a" }), 1);
        on = true;
        recordNotification(toast({ id: "b" }), 2);
        await settle();
        expect(api.recorded.map((r) => r.id)).toEqual(["b"]);
    });

    it("sends nothing for a toast that is not a record", async () => {
        startNotificationHistory();
        recordNotification(toast({ id: "a", history: false }));
        recordNotification(toast({ id: undefined }));
        await settle();
        expect(api.recorded).toEqual([]);
    });

    it("keeps rows while srv is away and sends them when it is back", async () => {
        vi.useFakeTimers();
        try {
            api.failing = true;
            startNotificationHistory();
            recordNotification(toast({ id: "a" }), 1);
            recordNotification(toast({ id: "b" }), 2);
            await vi.advanceTimersByTimeAsync(0);
            expect(queuedRows().map((r) => r.id)).toEqual(["a", "b"]);
            api.failing = false;
            await vi.advanceTimersByTimeAsync(RETRY_MS);
            expect(api.recorded.map((r) => r.id)).toEqual(["a", "b"]);
            expect(queuedRows()).toEqual([]);
        } finally {
            vi.useRealTimers();
        }
    });

    it("drops a row srv keeps refusing after a bounded number of attempts, and sends the rest", async () => {
        vi.useFakeTimers();
        try {
            const refused = new Set<string>();
            api.record = async (row) => {
                if (row.id === "bad") {
                    refused.add(row.id);
                    throw new Error("srv keeps refusing this row");
                }
                api.recorded.push(row);
            };
            startNotificationHistory();
            recordNotification(toast({ id: "bad" }), 1);
            recordNotification(toast({ id: "b" }), 2);
            // One refusal per retry round: the bad row is dropped at the bound, then "b" goes in the same flush.
            for (let i = 0; i < MAX_RECORD_ATTEMPTS + 2; i++) await vi.advanceTimersByTimeAsync(RETRY_MS);
            expect(refused.size).toBe(1);
            expect(api.recorded.map((r) => r.id)).toEqual(["b"]);
            expect(queuedRows()).toEqual([]);
        } finally {
            vi.useRealTimers();
        }
    });

    it("never drops a row for calls that did not get through, however long srv is away", async () => {
        vi.useFakeTimers();
        try {
            let away = true;
            let calls = 0;
            api.record = async (row) => {
                calls++;
                if (away) throw new Error("EC-TIME: timeout waiting for response");
                api.recorded.push(row);
            };
            startNotificationHistory();
            recordNotification(toast({ id: "a" }), 1);
            recordNotification(toast({ id: "b" }), 2);
            await vi.advanceTimersByTimeAsync((MAX_RECORD_ATTEMPTS + 3) * RETRY_MS);
            expect(calls).toBeGreaterThan(MAX_RECORD_ATTEMPTS);
            expect(queuedRows().map((r) => r.id)).toEqual(["a", "b"]);
            away = false;
            await vi.advanceTimersByTimeAsync(RETRY_MS);
            expect(api.recorded.map((r) => r.id)).toEqual(["a", "b"]);
            expect(queuedRows()).toEqual([]);
        } finally {
            vi.useRealTimers();
        }
    });

    it("keeps 50 waiting rows, the oldest going first", () => {
        for (let i = 0; i < MAX_QUEUED_ROWS + 3; i++) recordNotification(toast({ id: `n${i}` }), i);
        const ids = queuedRows().map((r) => r.id);
        expect(ids).toHaveLength(MAX_QUEUED_ROWS);
        expect(ids[0]).toBe("n3");
        expect(ids[MAX_QUEUED_ROWS - 1]).toBe(`n${MAX_QUEUED_ROWS + 2}`);
    });

    it("replaces a waiting row of the same id, so a rewritten toast is one row", () => {
        recordNotification(toast({ id: "a", message: "first" }), 1);
        recordNotification(toast({ id: "b" }), 2);
        recordNotification(toast({ id: "a", message: "second" }), 3);
        expect(queuedRows().map((r) => [r.id, r.text])).toEqual([
            ["b", "The agent could not be moved."],
            ["a", "second"],
        ]);
    });

    it("sends flush once at a time", async () => {
        startNotificationHistory();
        recordNotification(toast({ id: "a" }), 1);
        await Promise.all([flush(), flush(), flush()]);
        expect(api.recorded.map((r) => r.id)).toEqual(["a"]);
    });
});

describe("read", () => {
    let api: Fake;
    beforeEach(() => {
        api = fakeApi();
        resetNotificationHistory(api);
    });
    afterEach(() => resetNotificationHistory());

    it("asks srv to mark a sent row read", async () => {
        startNotificationHistory();
        recordNotification(toast({ id: "a" }), 1);
        await settle();
        markNotificationRead(toast({ id: "a" }));
        await settle();
        expect(api.read).toEqual([["a"]]);
    });

    it("marks a row that still waits read in the queue, and again once srv has it", async () => {
        recordNotification(toast({ id: "a" }), 1);
        markNotificationRead(toast({ id: "a" }));
        expect(queuedRows()[0].state).toBe("read");
        expect(api.read).toEqual([]);
        startNotificationHistory();
        await settle();
        expect(api.recorded[0].state).toBe("read");
        expect(api.read).toEqual([["a"]]);
    });

    it("does not ask about a toast that is not a record", async () => {
        markNotificationRead(toast({ id: "a", history: false }));
        await settle();
        expect(api.read).toEqual([]);
    });
});
