// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
// @vitest-environment jsdom

/** Whichever page asks the host to close a window, what that window's panes hold is dealt with first. */

import { beforeAll, beforeEach, describe, expect, it, vi } from "vitest";

const hub = vi.hoisted(() => ({ order: [] as string[], stays: vi.fn(), fail: false }));
vi.mock("@/app/platform/ipc", () => ({
    invokeCommand: async (command: string, args?: { label?: string }) => {
        if (command === "get_backend_endpoints") return { ws: "127.0.0.1:2", web: "127.0.0.1:1" };
        if (command === "get_about_modal_details") return {};
        if (!command.startsWith("close_window")) return 1;
        hub.order.push(`${command} ${args?.label}`);
        if (hub.fail) throw new Error("the host refused");
    },
    listenEvent: async () => () => {},
}));
vi.mock("@/app/platform/pane-overlay", () => ({ registerPaneOverlay: () => ({ update: () => {}, release: () => {} }) }));
vi.mock("@/app/window/held-before-close", () => ({
    settleBeforeClosing: async (label: string, own: string) => {
        await Promise.resolve();
        hub.order.push(`settled ${label} from ${own}`);
        return hub.stays;
    },
}));

import { buildCefApi, initCefApi } from "./cef-api";

beforeAll(async () => await initCefApi());
beforeEach(() => {
    hub.order.length = 0;
    hub.fail = false;
    hub.stays.mockClear();
    window.history.replaceState({}, "", "/?windowLabel=main");
});

describe("closing a window through the host", () => {
    it.each([
        ["closeWindow", "close_window"],
        ["closeWindowByLabel", "close_window_by_label"],
    ] as const)("%s waits for the window's held messages first", async (call, command) => {
        await buildCefApi()[call]("window-2");

        expect(hub.order).toEqual(["settled window-2 from main", `${command} window-2`]);
        expect(hub.stays).not.toHaveBeenCalled();
    });

    it("has them put back when the window then does not close", async () => {
        hub.fail = true;

        await expect(buildCefApi().closeWindow("window-2")).rejects.toThrow("the host refused");

        expect(hub.stays).toHaveBeenCalled();
    });
});
