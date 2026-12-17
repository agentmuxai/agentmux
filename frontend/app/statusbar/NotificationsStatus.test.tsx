// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The notifications item and its panel: a bell with a count (99+ from 100), red for an unread error and amber for a warning,
// a click that opens the panel, its filters, a row's X, a Clear that asks inside the panel, and everything read on close.

import { cleanup, fireEvent, render, screen } from "@solidjs/testing-library";
import type { NotificationRow } from "@/types/rpc/NotificationRow";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const h = vi.hoisted(() => ({
    list: vi.fn(),
    markRead: vi.fn(),
    remove: vi.fn(),
    clear: vi.fn(),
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
vi.mock("@/app/store/mps", () => ({ onMuxEvent: () => () => {} }));
const d = vi.hoisted(() => ({ run: vi.fn(), panes: new Set<string>() }));
vi.mock("@/app/notification/durable-action", async (orig) => ({
    ...(await orig<typeof import("@/app/notification/durable-action")>()),
    runDurableAction: (...a: unknown[]) => d.run(...a),
}));
vi.mock("@/app/notification/notices", () => ({
    openNotices: () => [],
    noticePanelRequest: () => 0,
    snoozeNotice: async () => {},
    dismissNotice: async () => {},
}));
vi.mock("./durable-lookup", () => ({ checkPaneTargets: async () => {}, liveTargets: { paneExists: (id: string) => d.panes.has(id), agentExists: () => true } }));

import { notificationsTip, NotificationsStatus } from "./NotificationsStatus";
import { sourceLabel, whenText } from "./NotificationsPanel";

const row = (id: string, type: string, state: "unread" | "read" = "unread", over: Partial<NotificationRow> = {}): NotificationRow => ({
    id,
    at_ms: Date.now() - 4 * 60_000,
    source: "agents",
    type,
    icon: "",
    title: `Title ${id}`,
    text: `Words of ${id}`,
    message_key: "",
    message_params: "",
    action: "",
    state,
    ...over,
});

const answer = (rows: NotificationRow[]) => ({ rows, unread: rows.filter((r) => r.state === "unread").length });

beforeEach(() => {
    for (const m of [h.list, h.markRead, h.remove, h.clear]) m.mockReset();
    h.markRead.mockResolvedValue({ unread: 0, worst: "" });
    h.remove.mockResolvedValue({ unread: 0, worst: "" });
    h.clear.mockResolvedValue({ unread: 0, worst: "" });
});
afterEach(cleanup);

describe("the bell", () => {
    it("says its name with nothing unread, and how many with some", () => {
        expect(notificationsTip(0)).toContain("Notifications");
        expect(notificationsTip(1)).toBe("1 unread notification");
        expect(notificationsTip(3)).toBe("3 unread notifications");
    });

    it("shows no badge with nothing unread, and the count with some, red for an error", async () => {
        h.list.mockResolvedValue(answer([row("a", "error"), row("b", "info")]));
        render(() => <NotificationsStatus />);
        const bell = screen.getByTestId("status-notifications");
        expect(bell.getAttribute("aria-haspopup")).toBe("dialog");
        expect(bell.getAttribute("aria-expanded")).toBe("false");
        await vi.waitFor(() => expect(screen.getByTestId("status-notifications-badge").textContent).toBe("2"));
        expect(bell.getAttribute("data-worst")).toBe("error");
        expect(bell.getAttribute("aria-label")).toBe("2 unread notifications");
    });
});

describe("the panel", () => {
    const open = async (rows: NotificationRow[]) => {
        h.list.mockResolvedValue(answer(rows));
        render(() => <NotificationsStatus />);
        fireEvent.click(screen.getByTestId("status-notifications"));
        await vi.waitFor(() => expect(screen.getAllByTestId("notif-row").length).toBeGreaterThan(0));
    };

    it("lists the rows, the unread ones marked new, and closes with the bell", async () => {
        await open([row("a", "error"), row("b", "info", "read")]);
        expect(screen.getByRole("dialog").getAttribute("aria-label")).toBe("Notifications");
        const rows = screen.getAllByTestId("notif-row");
        expect(rows).toHaveLength(2);
        expect(rows[0].getAttribute("data-fresh")).toBe("");
        expect(rows[1].getAttribute("data-fresh")).toBeNull();
        expect(rows[0].textContent).toContain("Title a");
        expect(rows[0].textContent).toContain("agents");
        fireEvent.click(screen.getByTestId("status-notifications"));
        expect(screen.queryByRole("dialog")).toBeNull();
    });

    it("marks everything read when it closes", async () => {
        await open([row("a", "error")]);
        fireEvent.click(screen.getByTestId("status-notifications"));
        await vi.waitFor(() => expect(h.markRead).toHaveBeenCalledWith({}, {}));
    });

    it("filters to the unread and to the errors", async () => {
        await open([row("a", "error", "read"), row("b", "info"), row("c", "warning")]);
        fireEvent.click(screen.getByText(/^Unread/));
        expect(screen.getAllByTestId("notif-row").map((r) => r.textContent)).toEqual([expect.stringContaining("Title b"), expect.stringContaining("Title c")]);
        fireEvent.click(screen.getByText(/^Errors/));
        expect(screen.getAllByTestId("notif-row")).toHaveLength(1);
        expect(screen.getByTestId("notif-row").textContent).toContain("Title a");
    });

    it("removes a row with its X", async () => {
        await open([row("a", "info"), row("b", "info")]);
        fireEvent.click(screen.getAllByLabelText("Remove this notification")[0]);
        await vi.waitFor(() => expect(h.remove).toHaveBeenCalledWith({}, { id: "a" }));
        expect(screen.getAllByTestId("notif-row")).toHaveLength(1);
    });

    it("asks inside the panel before it clears, and Keep leaves the list", async () => {
        await open([row("a", "info"), row("b", "info")]);
        fireEvent.click(screen.getByText("Clear…"));
        expect(screen.getByText("Clear all 2 notifications?")).toBeTruthy();
        expect(h.clear).not.toHaveBeenCalled();
        fireEvent.click(screen.getByText("Keep"));
        expect(screen.getAllByTestId("notif-row")).toHaveLength(2);
        fireEvent.click(screen.getByText("Clear…"));
        fireEvent.click(screen.getByText("Clear"));
        await vi.waitFor(() => expect(h.clear).toHaveBeenCalled());
        expect(screen.queryAllByTestId("notif-row")).toHaveLength(0);
    });

    it("shows a row's button while its target exists, runs it, reads the row and closes the panel", async () => {
        d.panes.add("b1");
        const act = JSON.stringify({ kind: "open-pane", blockId: "b1" });
        await open([row("a", "info", "unread", { action: act }), row("b", "info", "unread", { action: JSON.stringify({ kind: "open-pane", blockId: "gone" }) })]);
        const buttons = screen.getAllByText("Show");
        expect(buttons).toHaveLength(1);
        fireEvent.click(buttons[0]);
        await vi.waitFor(() => expect(d.run).toHaveBeenCalledWith({ kind: "open-pane", blockId: "b1" }));
        expect(h.markRead).toHaveBeenCalledWith({}, { ids: ["a"] });
        expect(screen.queryByRole("dialog")).toBeNull();
    });

    it("says what the empty list means", async () => {
        h.list.mockResolvedValue(answer([]));
        render(() => <NotificationsStatus />);
        fireEvent.click(screen.getByTestId("status-notifications"));
        await vi.waitFor(() => expect(screen.getByText(/kept here for 30 days/)).toBeTruthy());
    });
});

describe("a row's words", () => {
    it("labels a known source with the app's word and an unknown one as written", () => {
        expect(sourceLabel("vault")).toBe("vault");
        expect(sourceLabel("widget")).toBe("widget");
    });

    it("shows a date, not a relative time, from a week on", () => {
        const now = Date.now();
        expect(whenText(now - 60 * 60_000, now)).not.toBe(new Date(now - 60 * 60_000).toLocaleString());
        expect(whenText(now - 8 * 86_400_000, now)).toBe(new Date(now - 8 * 86_400_000).toLocaleString());
    });
});
