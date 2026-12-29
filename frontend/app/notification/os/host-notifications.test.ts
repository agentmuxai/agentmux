// @vitest-environment jsdom
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * AgentMux Web shows srv's notifications itself, through the browser: the desktop's are shown by its launcher, which a
 * browser tab has none of.
 */

import { buildWebApi } from "@/web-host/web-api";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const h = vi.hoisted(() => ({
    handlers: new Map<string, (data: unknown) => void>(),
    host: {} as Record<string, unknown>,
    ack: vi.fn(async (..._a: unknown[]) => ({})),
    reveal: vi.fn(async (..._a: unknown[]) => ({ ok: true })),
}));
vi.mock("@/app/store/mps", () => ({
    onMuxEvent: (event: string, handler: (data: unknown) => void) => (h.handlers.set(event, handler), () => h.handlers.delete(event)),
}));
vi.mock("@/app/util/reveal-block", () => ({ revealBlock: h.reveal }));
vi.mock("@/app/store/agent-pane-state-store", () => ({ addEventListener: () => () => {} }));
vi.mock("@/app/store/focusManager", () => ({ focusManager: { blockFocusAtom: () => null } }));
vi.mock("@/app/store/window-identity", () => ({ windowId: () => "w1" }));
vi.mock("@/app/store/global", () => ({ getApi: () => h.host, getSettingsKeyAtom: () => () => undefined, workspace: () => null }));
vi.mock("@/app/store/rpc-api", () => ({
    RpcApi: { NotifyAckCommand: h.ack, NotifyFocusCommand: async () => ({}), NotifyTakeActivationCommand: async () => ({}), NotifyEmitCommand: async () => ({}) },
}));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));
vi.mock("@/app/window/window-focus", () => ({ makeWindowFocusSignal: () => () => false }));

import { installOsNotifyBridge } from "./os-notify-bridge";

/** The browser's `Notification`, keeping what was made. */
class FakeNotification {
    static permission = "granted";
    static requestPermission = vi.fn(async () => FakeNotification.permission);
    static made: FakeNotification[] = [];
    onclick: (() => void) | null = null;
    closed = false;
    constructor(
        public title: string,
        public options: { tag?: string; body?: string }
    ) {
        FakeNotification.made.push(this);
    }
    close() {
        this.closed = true;
    }
}

const EVENT = {
    id: "n1",
    kind: "turn_completed",
    priority: "normal",
    block_id: "b7",
    agent_name: "Korp",
    title: "Korp finished",
    body: "The build passed.",
    summary: "Fixing the build",
    tag: "turn-b7",
    created_at_ms: 1,
};

let uninstall = () => {};
const install = () => {
    const web = buildWebApi();
    h.host = { systemNotifications: web.systemNotifications, getWindowLabel: web.getWindowLabel, focusWindow: web.focusWindow };
    uninstall = installOsNotifyBridge();
};

beforeEach(() => {
    FakeNotification.made = [];
    FakeNotification.permission = "granted";
    vi.stubGlobal("Notification", FakeNotification);
    h.ack.mockClear();
    h.reveal.mockClear();
});
afterEach(() => {
    uninstall();
    vi.unstubAllGlobals();
    vi.restoreAllMocks();
});

describe("notifications in AgentMux Web", () => {
    it("shows srv's notification through the browser, one per tag", () => {
        install();
        h.handlers.get("notification")!(EVENT);
        expect(FakeNotification.made).toHaveLength(1);
        expect(FakeNotification.made[0].title).toBe("Korp finished");
        expect(FakeNotification.made[0].options).toEqual({ tag: "turn-b7", body: "The build passed.\nFixing the build" });
    });

    it("on a click focuses the tab, tells srv, and shows the pane", async () => {
        const focus = vi.spyOn(window, "focus").mockImplementation(() => {});
        install();
        h.handlers.get("notification")!(EVENT);
        FakeNotification.made[0].onclick!();
        expect(focus).toHaveBeenCalled();
        expect(h.ack).toHaveBeenCalledWith(expect.anything(), { id: "n1", clicked: true });
        await vi.waitFor(() => expect(h.reveal).toHaveBeenCalledWith("b7", expect.anything()));
    });

    it("takes a notification down when srv retracts it", () => {
        install();
        h.handlers.get("notification")!(EVENT);
        h.handlers.get("notification:retract")!({ id: "n1", tag: "turn-b7" });
        expect(FakeNotification.made[0].closed).toBe(true);
    });

    it("shows nothing until the person has allowed it", () => {
        FakeNotification.permission = "default";
        install();
        h.handlers.get("notification")!(EVENT);
        expect(FakeNotification.made).toHaveLength(0);
        expect(FakeNotification.requestPermission).not.toHaveBeenCalled();
    });

    it("says a page over plain http can't: the browser answers \"denied\" there whatever the person allows", () => {
        FakeNotification.permission = "denied";
        vi.stubGlobal("isSecureContext", false);
        expect(buildWebApi().systemNotifications!.state()).toBe("unsupported");
    });

    it("says a phone's browser can't: it shows them only from a service worker, which this page has none of", () => {
        vi.spyOn(navigator, "userAgent", "get").mockReturnValue("Mozilla/5.0 (Linux; Android 15) Chrome/140 Mobile");
        expect(buildWebApi().systemNotifications!.state()).toBe("unsupported");
    });
});
