// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { describe, expect, it, vi } from "vitest";
import { MENU_ICON } from "@/app/util/menu-icons";

vi.mock("@/app/store/rpc-api", () => ({ RpcApi: {} }));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));
vi.mock("@/app/store/contextmenu", () => ({ ContextMenuModel: { showContextMenu: vi.fn() } }));
vi.mock("@/app/store/block-layout-actions", () => ({ createNewPaneBlock: vi.fn() }));

import { buildHostSessionsMenu } from "./hostSessions";

describe("buildHostSessionsMenu", () => {
    const actions = () => ({ open: vi.fn(), end: vi.fn() });

    it("says so when there are none, or the host could not be asked", () => {
        expect(buildHostSessionsMenu("box", [], "b1", actions())).toEqual([
            { label: "No durable sessions on box", enabled: false },
        ]);
        const [err] = buildHostSessionsMenu("box", "Permission denied (publickey).", "b1", actions());
        expect(err.label).toContain("Permission denied");
        expect(err.enabled).toBe(false);
    });

    it("puts what the last action did above the list", () => {
        const menu = buildHostSessionsMenu("box", [], "b1", actions(), "Ended amx-1");
        expect(menu.map((m) => m.label ?? m.type)).toEqual([
            "Ended amx-1",
            "separator",
            "No durable sessions on box",
        ]);
    });

    it("offers an orphan to open or end, and a held session only to end", () => {
        const a = actions();
        const menu = buildHostSessionsMenu(
            "box",
            [
                { id: "amx-orphan", bytes: 2048, backend: "helper" },
                { id: "amx-mine", bytes: 10, blockid: "b1", backend: "helper" },
                { id: "amx-theirs", bytes: 10, blockid: "b2", backend: "helper" },
                { id: "amx-done", bytes: 10, exited: 0, backend: "helper" },
            ],
            "b1",
            a
        );
        expect(menu.map((m) => m.label?.split(" · ")[2])).toEqual([
            "no pane",
            "this pane",
            "another pane",
            "ended (exit 0)",
        ]);
        expect(menu[0].submenu?.map((m) => m.label)).toEqual(["Open in a New Pane", "End Session (stops its shell)"]);
        expect(menu[0].submenu?.map((m) => m.icon)).toEqual([MENU_ICON.open, MENU_ICON.endSession]);
        menu[0].submenu?.[0].click?.();
        expect(a.open).toHaveBeenCalledWith("amx-orphan", "helper");
        expect(menu[1].submenu?.map((m) => m.label)).toEqual(["End Session (stops its shell)"]);
        menu[2].submenu?.[0].click?.();
        expect(a.end).toHaveBeenCalledWith("amx-theirs");
        // An exited session is shown, not offered.
        expect(menu[3].enabled).toBe(false);
        expect(menu[3].submenu).toBeUndefined();
    });

    it("marks a tmux session instead of a size, and ends it", () => {
        const a = actions();
        const menu = buildHostSessionsMenu(
            "box",
            [
                { id: "amx-tmux", bytes: 0, backend: "tmux" },
                { id: "amx-helper", bytes: 1024, backend: "helper" },
            ],
            "b1",
            a
        );
        expect(menu[0].label).toBe("amx-tmux · tmux · no pane");
        expect(menu[1].label).toContain("KB");
        // Opening it records tmux, so the new pane reattaches it rather than starting a helper
        // shell with the same id (§4.5).
        menu[0].submenu?.[0].click?.();
        expect(a.open).toHaveBeenCalledWith("amx-tmux", "tmux");
        menu[0].submenu?.[1].click?.();
        expect(a.end).toHaveBeenCalledWith("amx-tmux");
    });
});
