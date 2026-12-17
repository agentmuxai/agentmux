// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// What the notifications item keeps: the badge from srv's event, the list read when the panel opens, the filters, and the
// calls for read, remove and clear.

import type { NotificationRow } from "@/types/rpc/NotificationRow";
import { beforeEach, describe, expect, it, vi } from "vitest";

const h = vi.hoisted(() => ({
    list: vi.fn(),
    markRead: vi.fn(),
    remove: vi.fn(),
    clear: vi.fn(),
    handlers: {} as Record<string, (payload: unknown) => void>,
}));
vi.mock("@/app/store/rpc-api", () => ({
    RpcApi: {
        NotificationsListCommand: (...a: unknown[]) => h.list(...a),
        NotificationsMarkReadCommand: (...a: unknown[]) => h.markRead(...a),
        NotificationsRemoveCommand: (...a: unknown[]) => h.remove(...a),
        NotificationsClearCommand: (...a: unknown[]) => h.clear(...a),
    },
}));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));
vi.mock("@/app/store/mps", () => ({
    onMuxEvent: (name: string, fn: (payload: unknown) => void) => {
        h.handlers[name] = fn;
        return () => {};
    },
}));

import {
    badgeText,
    clearHistory,
    filterRows,
    historyBadge,
    historyLoaded,
    historyRows,
    loadHistory,
    markHistoryRead,
    removeHistoryRow,
    setHistoryPanelOpen,
    startHistoryBadge,
    worstOf,
} from "./notification-history-view";

const row = (id: string, type: string, state: "unread" | "read" = "unread"): NotificationRow => ({
    id,
    at_ms: 1,
    source: "app",
    type,
    icon: "",
    title: id,
    text: "",
    message_key: "",
    message_params: "",
    action: "",
    state,
});

describe("the badge text", () => {
    it("is the count, and 99+ from 100", () => {
        expect(badgeText(3)).toBe("3");
        expect(badgeText(99)).toBe("99");
        expect(badgeText(100)).toBe("99+");
    });
});

describe("worstOf and filterRows", () => {
    const list = [row("a", "info"), row("b", "warning"), row("c", "error", "read"), row("d", "error")];

    it("names the worst unread type: a read error does not count", () => {
        expect(worstOf(list)).toBe("error");
        expect(worstOf(list.filter((r) => r.id !== "d"))).toBe("warning");
        expect(worstOf([row("a", "info")])).toBe("");
        expect(worstOf([row("c", "error", "read")])).toBe("");
    });

    it("shows all, the unread, or the errors (read or not)", () => {
        expect(filterRows(list, "all").map((r) => r.id)).toEqual(["a", "b", "c", "d"]);
        expect(filterRows(list, "unread").map((r) => r.id)).toEqual(["a", "b", "d"]);
        expect(filterRows(list, "errors").map((r) => r.id)).toEqual(["c", "d"]);
    });
});

describe("the reads", () => {
    beforeEach(() => {
        for (const m of [h.list, h.markRead, h.remove, h.clear]) m.mockReset();
    });

    it("reads once at the start, then follows notifications:changed, and reads the list again only while the panel is open", async () => {
        h.list.mockResolvedValue({ rows: [row("a", "warning")], unread: 1 });
        startHistoryBadge();
        await vi.waitFor(() => expect(historyBadge()).toEqual({ unread: 1, worst: "warning" }));
        expect(h.list).toHaveBeenCalledTimes(1);
        h.handlers["notifications:changed"]({ unread: 4, worst: "error" });
        expect(historyBadge()).toEqual({ unread: 4, worst: "error" });
        expect(h.list).toHaveBeenCalledTimes(1);
        h.list.mockResolvedValue({ rows: [row("b", "error"), row("a", "warning")], unread: 5 });
        setHistoryPanelOpen(true);
        h.handlers["notifications:changed"]({ unread: 5, worst: "error" });
        await vi.waitFor(() => expect(historyRows().map((r) => r.id)).toEqual(["b", "a"]));
        expect(historyLoaded()).toBe(true);
        setHistoryPanelOpen(false);
        expect(historyLoaded()).toBe(false);
    });

    it("keeps what it had when srv does not answer", async () => {
        h.list.mockRejectedValue(new Error("away"));
        await loadHistory();
        expect(historyBadge().unread).toBe(5);
    });

    it("marks rows read and takes the count from the answer", async () => {
        h.markRead.mockResolvedValue({ unread: 0, worst: "" });
        await markHistoryRead();
        expect(h.markRead).toHaveBeenCalledWith({}, {});
        expect(historyBadge()).toEqual({ unread: 0, worst: "" });
        h.markRead.mockResolvedValue({ unread: 2, worst: "warning" });
        await markHistoryRead(["x"]);
        expect(h.markRead).toHaveBeenLastCalledWith({}, { ids: ["x"] });
        expect(historyBadge()).toEqual({ unread: 2, worst: "warning" });
    });

    it("removes a row at once and tells srv", async () => {
        h.list.mockResolvedValue({ rows: [row("a", "info"), row("b", "info")], unread: 2 });
        await loadHistory();
        h.remove.mockResolvedValue({ unread: 1, worst: "" });
        await removeHistoryRow("a");
        expect(historyRows().map((r) => r.id)).toEqual(["b"]);
        expect(h.remove).toHaveBeenCalledWith({}, { id: "a" });
        expect(historyBadge().unread).toBe(1);
    });

    it("clears every row", async () => {
        h.clear.mockResolvedValue({ unread: 0, worst: "" });
        await clearHistory();
        expect(historyRows()).toEqual([]);
        expect(historyBadge().unread).toBe(0);
    });

    it("reads the list again when a remove fails, so the panel is not left wrong", async () => {
        h.list.mockResolvedValue({ rows: [row("a", "info")], unread: 1 });
        h.remove.mockRejectedValue(new Error("away"));
        await removeHistoryRow("a");
        await vi.waitFor(() => expect(historyRows().map((r) => r.id)).toEqual(["a"]));
    });
});
