// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The AgentMux logo menu's shortcut labels must be the bindings keymodel.ts
 * actually registers. They used to be hand-written, and three were wrong:
 * "Ctrl+T" for New Tab on Windows/Linux (the binding is Cmd:t, i.e. Alt+T),
 * "⌘⇧N" for New Window on macOS and "⌘P" for Command Palette on macOS (both
 * bindings use Ctrl, which is Control on macOS too).
 *
 * These tests run the real registerGlobalKeys and the real key dispatcher
 * (appHandleKeyDown). Only the actions at the edges are mocked, so a label
 * that stops matching its binding fails here.
 */

import { readFileSync } from "node:fs";
import { join } from "node:path";
import { cleanup, render } from "@solidjs/testing-library";
import { createRoot, createSignal } from "solid-js";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const h = vi.hoisted(() => {
    const createTab = vi.fn();
    const openNewWindow = vi.fn(() => Promise.resolve());
    const openModal = vi.fn();
    const CommandPaletteModal = () => null;
    const store = {
        atoms: { modalOpen: () => false, isTermMultiInput: () => false, client: () => null },
        getAllBlockComponentModels: () => [],
        getApi: () => ({
            openNewWindow,
            setKeyboardChordMode: vi.fn(),
            toggleDevtools: vi.fn(),
            openExternal: vi.fn(),
            closeWindow: vi.fn(() => Promise.resolve()),
            getAboutModalDetails: () => about.read(),
        }),
        setControlShiftDelayAtom: vi.fn(),
        setIsTermMultiInput: vi.fn(),
        // A test can swap in a reactive source (`settings.read`).
        settingsAtom: () => settings.read(),
    };
    const settings = { read: (): Record<string, unknown> => ({}) };
    // What the host said about itself at startup.
    const about = { read: (): { keepsRunning?: boolean } => ({}) };
    const caps = { multiWindow: true };
    // This window's resolved theme and opacity, and the drag in progress
    // (window-appearance.ts / window-opacity-store.ts). A test can swap in
    // reactive sources.
    const win = {
        theme: (): string => "omarchy-anduril-bluechip",
        opacity: (): number => 1,
        live: (): number | undefined => undefined,
        setTheme: vi.fn((_: string) => Promise.resolve()),
        setOpacity: vi.fn(),
    };
    // ☰ → Workspaces: the list srv gave, and the actions (workspaces.ts).
    const workspaces = {
        list: [] as { id: string; name: string; current: boolean }[],
        refresh: vi.fn(() => Promise.resolve([])),
    };
    const actions = {
        newWorkspace: vi.fn(),
        switchWorkspace: vi.fn(),
        renameWorkspacePrompt: vi.fn(),
        deleteWorkspacePrompt: vi.fn(),
    };
    // Dev mode (store/dev-mode.ts); a test can swap in a reactive source.
    const dev = { read: (): boolean => false };
    const registry = { getBlockComponentModel: () => null, getFocusedBlockId: () => null, openOrFocusPaneByView: vi.fn() };
    return { about, registry, dev, workspaces, actions, createTab, openNewWindow, openModal, CommandPaletteModal, store, settings, caps, win, menu: { items: [] as MenuItem[], live: (): MenuItem[] => [], close: vi.fn() } };
});

// keymodel.ts imports the store as "@/app/store/global", the menu as "@/store/global".
vi.mock("@/app/store/tab-actions", () => ({ createTab: h.createTab }));
vi.mock("@/app/store/block-layout-actions", () => ({ replaceBlock: vi.fn() }));
vi.mock("@/app/store/block-component-registry", () => h.registry);
// A bare view is opened through the resolver (deeplinks/open-view.ts).
vi.mock("@/app/deeplinks/open-view", () => ({ openViewForPerson: (view: string) => h.registry.openOrFocusPaneByView(view) }));
vi.mock("@/app/store/global", () => h.store);
vi.mock("@/store/global", () => h.store);
vi.mock("@/app/store/modalmodel", () => ({
    modalsModel: { hasOpenModals: () => false, isModalOpen: () => false, closeTopModal: vi.fn(), closeModalsOf: vi.fn() },
    openModal: h.openModal,
}));
vi.mock("@/app/modals/command-palette", () => ({ CommandPaletteModal: h.CommandPaletteModal }));
vi.mock("@/app/store/rpc-api", () => ({ RpcApi: { SetConfigCommand: vi.fn() } }));
vi.mock("@/app/store/dev-mode", () => ({ devModeOn: () => h.dev.read() }));
vi.mock("@/app/store/window-appearance", () => ({
    currentWindowLabel: () => "win-a",
    currentWindowTheme: () => h.win.theme(),
    currentWindowOpacity: () => h.win.opacity(),
    applyTheme: h.win.setTheme,
    openNewWindowFromHere: () => h.openNewWindow(),
}));
vi.mock("@/app/store/window-opacity-store", () => ({
    liveWindowOpacity: () => h.win.live(),
    setWindowOpacityFor: h.win.setOpacity,
}));
vi.mock("@/app/store/window-identity", () => ({ windowId: () => "w-a" }));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));
vi.mock("@/app/store/user-workspace", () => ({
    refreshWorkspaceList: h.workspaces.refresh,
    workspaceList: () => h.workspaces.list,
    workspaceName: () => "Default Workspace",
}));
vi.mock("./workspaces", () => h.actions);
// The commands the menu names and runs by id, with the names and actions command-registry.ts gives them.
vi.mock("@/app/store/command-registry", async () => {
    const { openCommandPalette } = await import("@/app/store/open-command-palette");
    const commands: Record<string, { label: string; execute: () => unknown }> = {
        "tab:new": { label: "New Tab", execute: () => h.createTab() },
        "window:new": { label: "New Window", execute: () => h.openNewWindow() },
        "view:command-palette": { label: "Command Palette", execute: () => void openCommandPalette() },
    };
    return {
        commandRegistry: {
            get: (id: string) => commands[id],
            // Like the real registry, a command that needs several windows declines on a host without them.
            run: vi.fn((id: string) => {
                if (!commands[id] || (id === "window:new" && !h.caps.multiWindow)) return false;
                void commands[id].execute();
                return true;
            }),
        },
    };
});
vi.mock("@/app/hook/useVoiceInput", () => ({ getVoiceSession: vi.fn() }));
vi.mock("@/util/host-caps", () => ({
    hostHas: (cap: string) => (cap === "multiWindow" ? h.caps.multiWindow : cap === "windowTransparency"),
}));
vi.mock("@/app/store/zoom", () => ({ zoomIn: vi.fn(), zoomOut: vi.fn(), zoomReset: vi.fn() }));
vi.mock("@/layout/index", () => ({
    getLayoutModelForStaticTab: () => ({ focusedNode: () => null }),
    NavigateDirection: { Up: 0, Right: 1, Down: 2, Left: 3 },
}));
vi.mock("@/app/store/keymodel-blockcreate", () => ({
    handleCmdN: vi.fn(),
    handleSplitHorizontal: vi.fn(),
    handleSplitVertical: vi.fn(),
}));
vi.mock("@/app/store/keymodel-nav", () => ({
    cyclePaneFocus: vi.fn(),
    genericClose: vi.fn(),
    getFocusedBlockInStaticTab: () => null,
    globalRefocus: vi.fn(),
    globalRefocusWithTimeout: vi.fn(),
    handleCmdI: vi.fn(),
    simpleCloseStaticTab: vi.fn(),
    switchBlockByBlockNum: vi.fn(),
    switchBlockInDirection: vi.fn(),
    switchTab: vi.fn(),
    switchTabAbs: vi.fn(),
}));
// The real FlyoutMenu positions a floating panel, which jsdom can't lay out.
// Capture the items it is given; it renders item.shortcut verbatim.
vi.mock("@/app/element/flyoutmenu", () => ({
    FlyoutMenu: (props: { items: MenuItem[]; anchorClass?: string; closeRef?: (close: () => void) => void; children?: unknown }) => {
        h.menu.items = props.items;
        h.menu.live = () => props.items;
        props.closeRef?.(h.menu.close);
        // The real one wraps its trigger in this anchor div.
        return <div class={`menu-anchor ${props.anchorClass ?? ""}`}>{props.children as never}</div>;
    },
}));

import { formatCommand } from "@/app/keybindings/registry";
import { registerGlobalKeys } from "@/app/store/keymodel";
import { commandRegistry } from "@/app/store/command-registry";
import { appHandleKeyDown, keyCommands } from "@/app/store/keymodel-dispatch";
import { adaptFromReactOrNativeKeyEvent, setKeyUtilPlatform } from "@/util/keyutil";
import { setPlatform } from "@/util/platformutil";
import { closeLogoMenu, LogoMenu } from "./logo-menu";

type Platform = "darwin" | "win32" | "linux";
type Keys = { key: string; code: string; ctrlKey?: boolean; altKey?: boolean; shiftKey?: boolean; metaKey?: boolean };

const ITEMS: {
    label: string;
    command: string;
    shown: Record<Platform, string>;
    // The physical keys a user presses after reading the label.
    press: Record<Platform, Keys>;
    // The action both the menu item and the key binding must perform.
    action: () => ReturnType<typeof vi.fn>;
    // A label this item used to show, which no longer fires the binding.
    oldLabel?: { platforms: Platform[]; keys: Keys };
}[] = [
    {
        label: "New Tab",
        command: "tab:new",
        shown: { darwin: "⌘T", win32: "Ctrl+Shift+T", linux: "Ctrl+Shift+T" },
        press: {
            darwin: { key: "t", code: "KeyT", metaKey: true },
            win32: { key: "T", code: "KeyT", ctrlKey: true, shiftKey: true },
            linux: { key: "T", code: "KeyT", ctrlKey: true, shiftKey: true },
        },
        action: () => h.createTab,
        // Alt+T is the shell's transpose-words (report §11.2).
        oldLabel: { platforms: ["win32", "linux"], keys: { key: "t", code: "KeyT", altKey: true } },
    },
    {
        label: "New Window",
        command: "window:new",
        shown: { darwin: "⇧⌘N", win32: "Ctrl+Shift+N", linux: "Ctrl+Shift+N" },
        press: {
            darwin: { key: "N", code: "KeyN", metaKey: true, shiftKey: true },
            win32: { key: "N", code: "KeyN", ctrlKey: true, shiftKey: true },
            linux: { key: "N", code: "KeyN", ctrlKey: true, shiftKey: true },
        },
        action: () => h.openNewWindow,
        oldLabel: { platforms: ["darwin"], keys: { key: "N", code: "KeyN", ctrlKey: true, shiftKey: true } },
    },
    {
        label: "Command Palette",
        command: "view:command-palette",
        shown: { darwin: "⇧⌘P", win32: "Ctrl+Shift+P", linux: "Ctrl+Shift+P" },
        press: {
            darwin: { key: "P", code: "KeyP", metaKey: true, shiftKey: true },
            win32: { key: "P", code: "KeyP", ctrlKey: true, shiftKey: true },
            linux: { key: "P", code: "KeyP", ctrlKey: true, shiftKey: true },
        },
        action: () => h.openModal,
        oldLabel: { platforms: ["darwin"], keys: { key: "p", code: "KeyP", ctrlKey: true } },
    },
];

function menuItem(label: string): MenuItem {
    const item = h.menu.items.find((it) => it.label === label);
    expect(item, `menu item "${label}"`).toBeDefined();
    return item;
}

function pressKeys(keys: Keys): boolean {
    return appHandleKeyDown(adaptFromReactOrNativeKeyEvent(new KeyboardEvent("keydown", keys)));
}

describe.each(["darwin", "win32", "linux"] as Platform[])("AgentMux logo menu shortcut labels on %s", (platform) => {
    beforeEach(() => {
        setKeyUtilPlatform(platform);
        setPlatform(platform);
        keyCommands.clear();
        registerGlobalKeys();
        h.menu.items = [];
        render(() => <LogoMenu />);
        vi.clearAllMocks();
    });

    afterEach(() => {
        cleanup();
        setKeyUtilPlatform("darwin");
        setPlatform("darwin");
    });

    describe.each(ITEMS)("$label", (spec) => {
        it("shows the command's shortcut from the shortcut table", () => {
            const mac = platform === "darwin" ? "mac" : "other";
            // The key runs the command through the registry when keymodel has no handler of its own.
            const reachable = keyCommands.has(spec.command) || commandRegistry.get(spec.command) !== undefined;
            expect(reachable, `the key reaches ${spec.command}`).toBe(true);
            expect(menuItem(spec.label).shortcut).toBe(formatCommand(spec.command, mac));
            expect(menuItem(spec.label).shortcut).toBe(spec.shown[platform]);
        });

        it("pressing the keys on the label does what clicking the item does", async () => {
            const action = spec.action();
            expect(pressKeys(spec.press[platform])).toBe(true);
            // The palette is loaded when it is asked for (open-command-palette.ts), so its key lands a tick later.
            await vi.waitFor(() => expect(action).toHaveBeenCalledTimes(1));

            menuItem(spec.label).onClick(new MouseEvent("click"));
            await vi.waitFor(() => expect(action).toHaveBeenCalledTimes(2));
            expect(action.mock.calls[1]).toEqual(action.mock.calls[0]);
        });

        if (spec.oldLabel?.platforms.includes(platform)) {
            it("the label it used to show does not fire the action", () => {
                pressKeys(spec.oldLabel.keys);
                expect(spec.action()).not.toHaveBeenCalled();
            });
        }
    });

    it("shows a shortcut on exactly the items that have one", () => {
        const shown = h.menu.items.filter((item) => item.shortcut);
        expect(shown.map((item) => item.label)).toEqual(["New Tab", "New Window", "Command Palette"]);
    });

    // SPEC_WORKSPACES_2026_10_23.md §3: these open from the widget bar instead.
    it("leaves out the panes the widget bar opens", () => {
        const labels = h.menu.items.map((item) => item.label);
        for (const gone of ["Settings", "Connectors", "Memory", "Toolchain"]) {
            expect(labels).not.toContain(gone);
        }
    });

    it("still opens Settings from its shortcut", () => {
        const comma = platform === "darwin" ? { metaKey: true } : { ctrlKey: true };
        expect(pressKeys({ key: ",", code: "Comma", ...comma })).toBe(true);
        expect(h.registry.openOrFocusPaneByView).toHaveBeenCalledTimes(1);
    });
});

// SPEC_HOST_API_SEAM_2026_09_26.md: on a host without multiWindow there is no
// "New Window" item, and its key isn't taken, so it reaches the terminal.
describe("on a host without multiWindow", () => {
    beforeEach(() => {
        h.caps.multiWindow = false;
        setKeyUtilPlatform("win32");
        setPlatform("win32");
        keyCommands.clear();
        registerGlobalKeys();
        h.menu.items = [];
        render(() => <LogoMenu />);
        vi.clearAllMocks();
    });

    afterEach(() => {
        cleanup();
        h.caps.multiWindow = true;
        setKeyUtilPlatform("darwin");
        setPlatform("darwin");
    });

    it("leaves New Window out of the menu", () => {
        const labels = h.menu.items.map((i) => i.label);
        expect(labels).not.toContain("New Window");
        expect(labels).toContain("New Tab");
    });

    it("declines Ctrl+Shift+N without opening a window", () => {
        expect(pressKeys({ key: "N", code: "KeyN", ctrlKey: true, shiftKey: true })).toBe(false);
        expect(h.openNewWindow).not.toHaveBeenCalled();
    });
});

// When AgentMux keeps running after its last window closes, the item that closes this window must not say "Exit".
// Only the host knows whether it will: with no tray it quits, whatever the "Keep running" setting says.
describe("the menu's last item", () => {
    afterEach(() => {
        h.settings.read = () => ({});
        h.about.read = () => ({});
        cleanup();
    });
    const last = () => h.menu.items[h.menu.items.length - 1];

    it("is Exit", () => {
        render(() => <LogoMenu />);
        expect(last().label).toBe("Exit");
    });

    it("says Close Window when the host keeps running after its windows close", () => {
        h.about.read = () => ({ keepsRunning: true });
        render(() => <LogoMenu />);
        expect(last().label).toBe("Close Window");
    });

    it("is Exit with the setting on when the host does not keep running (no tray, or not restarted yet)", () => {
        h.settings.read = () => ({ "app:runinbackground": true });
        h.about.read = () => ({ keepsRunning: false });
        render(() => <LogoMenu />);
        expect(last().label).toBe("Exit");
    });
});

// SPEC_WORKSPACES_2026_10_23.md §3.2: ☰ → Workspaces replaces Layouts, in
// its place after Opacity.
describe("Workspaces entry", () => {
    const workspaces = () => h.menu.items.find((i) => i.label === "Workspaces");
    const sub = (label: string) => workspaces()?.subItems?.find((i) => i.label === label);

    afterEach(() => {
        h.workspaces.list = [];
        cleanup();
    });

    it("sits after Opacity, with New, Open, Rename and Delete (Export and Import are in Settings)", () => {
        render(() => <LogoMenu />);
        const labels = h.menu.items.map((i) => i.label);
        expect(labels).not.toContain("Layouts");
        const at = labels.indexOf("Workspaces");
        expect(at).toBe(labels.indexOf("Opacity") + 1);
        expect(h.menu.items[at + 1].divider).toBe(true);
        expect(workspaces()?.subItems?.map((i) => i.label)).toEqual([
            "New Workspace…",
            "Open Workspace",
            "",
            "Rename workspace…",
            "Delete workspace…",
        ]);
        const all = JSON.stringify(workspaces()?.subItems?.map((i) => i.label));
        for (const gone of ["Save layout…", "Open layout…", "Restore layout from another build…"]) {
            expect(all).not.toContain(gone);
        }
    });

    it("asks srv for the workspaces when it mounts", () => {
        h.workspaces.refresh.mockClear();
        render(() => <LogoMenu />);
        expect(h.workspaces.refresh).toHaveBeenCalledTimes(1);
    });

    it("Open Workspace lists every workspace, the open one checked, and opens one when chosen", async () => {
        h.workspaces.list = [
            { id: "b", name: "Reviews", current: true },
            { id: "a", name: "Default Workspace", current: false },
        ];
        render(() => <LogoMenu />);
        const open = sub("Open Workspace")?.subItems ?? [];
        expect(open.map((i) => [i.label, i.checked])).toEqual([
            ["Reviews", true],
            ["Default Workspace", false],
        ]);
        open[1].onClick?.(new MouseEvent("click"));
        await vi.waitFor(() => expect(h.actions.switchWorkspace).toHaveBeenCalledWith(h.workspaces.list[1]));
    });

    it("Open Workspace shows the open one before srv has answered", () => {
        render(() => <LogoMenu />);
        expect(sub("Open Workspace")?.subItems?.map((i) => [i.label, i.checked])).toEqual([["Default Workspace", true]]);
    });

    it("each item runs its action", async () => {
        render(() => <LogoMenu />);
        const runs: [string, keyof typeof h.actions][] = [
            ["New Workspace…", "newWorkspace"],
            ["Rename workspace…", "renameWorkspacePrompt"],
            ["Delete workspace…", "deleteWorkspacePrompt"],
        ];
        for (const [label, action] of runs) {
            sub(label)?.onClick?.(new MouseEvent("click"));
            await vi.waitFor(() => expect(h.actions[action]).toHaveBeenCalledTimes(1));
        }
    });
});

// Theme and Opacity stay open while the user tries values (REPORT_THEME_MENU_
// RUNTIME_PANEL_TOOL_PREVIEW_TWEAKS_2026_10_07.md §1). A choice moves only the
// checkmark: rebuilding the items would remount the open submenu under the
// cursor, so the item list must survive a settings change.
describe("Theme and Opacity", () => {
    const sub = (label: string) => h.menu.items.find((i) => i.label === label)?.subItems ?? [];

    it("keep the menu open; Workspaces' items close it", () => {
        render(() => <LogoMenu />);
        expect(sub("Theme").length).toBeGreaterThan(1);
        expect(sub("Theme").every((i) => i.keepOpen === true)).toBe(true);
        expect(sub("Opacity").every((i) => i.keepOpen === true)).toBe(true);
        expect(sub("Workspaces").some((i) => i.keepOpen)).toBe(false);
        cleanup();
    });

    it("move the checkmark when this window's theme changes, without rebuilding the items", () => {
        const [theme, setTheme] = createSignal("omarchy-anduril-bluechip");
        h.win.theme = theme;
        createRoot((dispose) => {
            render(() => <LogoMenu />);
            const before = h.menu.items;
            expect(sub("Theme").filter((i) => i.checked)).toHaveLength(1);

            setTheme("__none__");
            expect(h.menu.items).toBe(before);
            expect(sub("Theme").filter((i) => i.checked)).toHaveLength(0);
            dispose();
        });
        h.win.theme = () => "omarchy-anduril-bluechip";
        cleanup();
    });
});

// SPEC_PER_WINDOW_THEME_AND_OPACITY_2026_10_12: both submenus act on this
// window only, never on the setting every window reads.
describe("Theme and Opacity are this window's", () => {
    const sub = (label: string) => h.menu.items.find((i) => i.label === label)?.subItems ?? [];

    afterEach(() => {
        h.win.setTheme.mockClear();
        h.win.setOpacity.mockClear();
        h.win.live = () => undefined;
        h.win.opacity = () => 1;
    });

    it("a theme sets this window's theme, not the setting", async () => {
        const { RpcApi } = await import("@/app/store/rpc-api");
        render(() => <LogoMenu />);
        const dracula = sub("Theme").find((i) => i.label !== sub("Theme")[0].label)!;
        dracula.onClick!(undefined as never);
        await Promise.resolve();
        expect(h.win.setTheme).toHaveBeenCalledTimes(1);
        expect(RpcApi.SetConfigCommand).not.toHaveBeenCalled();
        cleanup();
    });

    it("an opacity sets and stores this window's opacity, through the slider's setter", async () => {
        const { RpcApi } = await import("@/app/store/rpc-api");
        render(() => <LogoMenu />);
        sub("Opacity").find((i) => i.label === "70%")!.onClick!(undefined as never);
        expect(h.win.setOpacity).toHaveBeenCalledWith({ label: "win-a", windowId: "w-a" }, 0.7, "commit");
        expect(RpcApi.SetConfigCommand).not.toHaveBeenCalled();
        cleanup();
    });

    it("says menus turn solid after a restart while the OS fades the window, and says nothing once the page does", () => {
        const labels = () => sub("Opacity").map((i) => i.label);
        try {
            window.__AGENTMUX_PAGE_FADE__ = false;
            render(() => <LogoMenu />);
            expect(labels().at(-1)).toBe("Menus turn solid after a restart");
            expect(sub("Opacity").every((i) => i.keepOpen === true)).toBe(true);
            cleanup();

            window.__AGENTMUX_PAGE_FADE__ = true;
            render(() => <LogoMenu />);
            expect(labels()).not.toContain("Menus turn solid after a restart");
            expect(labels().at(-1)).toBe("35%");
        } finally {
            delete window.__AGENTMUX_PAGE_FADE__;
            cleanup();
        }
    });

    it("the check follows this window's opacity, and a slider drag in progress", () => {
        const [live, setLive] = createSignal<number | undefined>(undefined);
        h.win.opacity = () => 0.8;
        h.win.live = live;
        createRoot((dispose) => {
            render(() => <LogoMenu />);
            const checked = () => sub("Opacity").filter((i) => i.checked).map((i) => i.label);
            expect(checked()).toEqual(["80%"]);
            setLive(0.55);
            expect(checked()).toEqual(["55%"]);
            // Between steps: the nearest step is checked.
            setLive(0.72);
            expect(checked()).toEqual(["70%"]);
            dispose();
        });
        cleanup();
    });
});

describe("closeLogoMenu", () => {
    afterEach(() => cleanup());

    it("closes a mounted AgentMux logo, and nothing once it is unmounted", () => {
        const { unmount } = render(() => <LogoMenu position="right" />);
        h.menu.close.mockClear();
        closeLogoMenu();
        expect(h.menu.close).toHaveBeenCalledTimes(1);

        unmount();
        h.menu.close.mockClear();
        closeLogoMenu();
        expect(h.menu.close).not.toHaveBeenCalled();
    });
});

// SPEC_DEV_MODE_SETTING_2026_10_28.md §4.1: DevTools is a dev-mode item.
describe("DevTools follows dev mode", () => {
    const labels = () => h.menu.items.map((item) => item.label);

    afterEach(() => {
        h.dev.read = () => false;
        cleanup();
    });

    it("is not in the menu while dev mode is off", () => {
        createRoot((dispose) => {
            render(() => <LogoMenu />);
            expect(labels()).not.toContain("DevTools");
            expect(labels()).toContain("Command Palette");
            expect(labels()).toContain("Online Docs");
            dispose();
        });
    });

    it("is in the menu, between Command Palette and Online Docs, while it is on", () => {
        h.dev.read = () => true;
        createRoot((dispose) => {
            render(() => <LogoMenu />);
            const at = labels().indexOf("DevTools");
            expect(at).toBeGreaterThan(-1);
            expect(labels()[at - 1]).toBe("Command Palette");
            expect(labels()[at + 1]).toBe("Online Docs");
            dispose();
        });
    });

    it("appears when dev mode is turned on, and Theme is not rebuilt by anything else", () => {
        const [on, setOn] = createSignal(false);
        const [theme, setTheme] = createSignal("omarchy-anduril-bluechip");
        h.dev.read = on;
        h.win.theme = theme;
        createRoot((dispose) => {
            render(() => <LogoMenu />);
            expect(labels()).not.toContain("DevTools");
            const before = h.menu.live();
            setTheme("__none__");
            expect(h.menu.live()).toBe(before);
            setOn(true);
            expect(h.menu.live()).not.toBe(before);
            expect(h.menu.live().map((item) => item.label)).toContain("DevTools");
            dispose();
        });
        h.win.theme = () => "omarchy-anduril-bluechip";
    });
});

// The menu button shows the AgentMux mark (the app icon's four blocks), not three bars.
describe("the menu button's glyph", () => {
    const button = () => document.querySelector<HTMLButtonElement>(".logo-menu-btn")!;

    beforeEach(() => {
        h.menu.items = [];
        render(() => <LogoMenu />);
    });

    afterEach(() => cleanup());

    it("is a button inside one anchor box that is the flex item in its bar; the button has no placement of its own", () => {
        const anchor = button().parentElement!;
        expect(anchor.classList.contains("menu-anchor")).toBe(true);
        expect(anchor.classList.contains("logo-menu-anchor")).toBe(true);
        expect(anchor.classList.contains("logo-menu-anchor--right")).toBe(false);
        expect(button().getAttribute("style")).toBeNull();
        expect(button().className).toBe("logo-menu-btn");
    });

    it("keeps its title, is one button, and draws the glyph for the eye only", () => {
        expect(button().getAttribute("title")).toBe("Menu");
        const mark = button().querySelector(".logo-menu-mark")!;
        expect(mark.getAttribute("aria-hidden")).toBe("true");
        expect(scssText()).toMatch(/> span \{\s*position: absolute;\s*background: currentColor;/);
    });

    it("is the app icon's four blocks, as four boxes in one mark that is for the eye only", () => {
        const mark = button().querySelector(".logo-menu-mark")!;
        expect(mark.getAttribute("aria-hidden")).toBe("true");
        expect([...mark.children].map((c) => c.className)).toEqual([
            "logo-menu-mark-bar",
            "logo-menu-mark-left",
            "logo-menu-mark-upper",
            "logo-menu-mark-lower",
        ]);
        expect(button().querySelector("svg")).toBeNull();
    });

    it("sizes its cell in whole device pixels at any chrome zoom, so no edge of the mark drifts against another", () => {
        const scss = readFileSync(join(process.cwd(), "frontend/app/window/logo-menu.scss"), "utf8");
        expect(scss).toMatch(/--mark-cell: max\(var\(--snap-chrome\), round\(nearest, 4px, var\(--snap-chrome\)\)\);/);
        expect(scss).toMatch(/--mark-size: calc\(5 \* var\(--mark-cell\)\);/);
        expect(scss).toMatch(/\.logo-menu-mark \{[^}]*\n {8}width: var\(--mark-size\);\n {8}height: var\(--mark-size\);/);
    });

    const scssText = () => readFileSync(join(process.cwd(), "frontend/app/window/logo-menu.scss"), "utf8");

    /** The value of a custom property declared in the stylesheet, with the line breaks and comments of the source gone. */
    function declared(scss: string, name: string): string {
        const m = scss.match(new RegExp(`${name}:\\s*([^;]+);`));
        expect(m, name).not.toBeNull();
        return m![1].replace(/\s+/g, " ").trim();
    }

    /** Evaluates the CSS math the stylesheet writes (calc, max, min, round(nearest|down), sign, var, + - * /), in px. */
    function evaluate(expr: string, vars: Record<string, string>): number {
        const tokens = expr.match(/var\(--[a-z-]+\)|[a-z]+\(|\d*\.?\d+(?:px)?|[-+*/(),]|[a-z]+/g)!;
        let at = 0;
        const next = () => tokens[at++];
        const peek = () => tokens[at];
        const list = (): number[] => {
            const values = [sum()];
            while (peek() === ",") (next(), values.push(sum()));
            expect(next()).toBe(")");
            return values;
        };
        const atom = (): number => {
            const token = next();
            if (token === "(") return list()[0];
            if (token.startsWith("var(")) return evaluate(vars[token.slice(4, -1)], vars);
            if (/^[a-z]+\($/.test(token)) {
                const name = token.slice(0, -1);
                if (name === "calc") return list()[0];
                if (name === "round") {
                    const strategy = next();
                    expect(next()).toBe(",");
                    const [value, step] = list();
                    const q = value / step;
                    return (strategy === "down" ? Math.floor(q + 1e-9) : Math.floor(q + 0.5 + 1e-9)) * step;
                }
                const args = list();
                if (name === "max") return Math.max(...args);
                if (name === "min") return Math.min(...args);
                if (name === "sign") return Math.sign(args[0]);
                throw new Error(`unknown function ${name}`);
            }
            return parseFloat(token);
        };
        const product = (): number => {
            let value = atom();
            while (peek() === "*" || peek() === "/") value = next() === "*" ? value * atom() : value / atom();
            return value;
        };
        function sum(): number {
            let value = product();
            while (peek() === "+" || peek() === "-") value = next() === "+" ? value + product() : value - product();
            return value;
        }
        return sum();
    }

    it("places each of the four blocks on whole device pixels with one gap between them, at every chrome zoom and pixel ratio", () => {
        const scss = readFileSync(join(process.cwd(), "frontend/app/window/logo-menu.scss"), "utf8");
        const vars: Record<string, string> = {};
        for (const name of ["--mark-cell", "--mark-size", "--mark-gap", "--mark-bar", "--mark-left", "--mark-right-block"]) vars[name] = declared(scss, name);
        // Each rect's x, y, width and height, as the stylesheet writes them.
        const rects = [1, 2, 3, 4].map((n) => {
            const name = ["bar", "left", "upper", "lower"][n - 1];
            const block = scss.match(new RegExp(`\\.logo-menu-mark-${name} \\{([^}]*)\\}`))?.[1];
            expect(block, `block ${name}`).toBeTruthy();
            return Object.fromEntries(
                [["x", "left"], ["y", "top"], ["width", "width"], ["height", "height"]].map(([k, p]) => [k, block!.match(new RegExp(`${p}: ([^;]+);`))![1].trim()]),
            );
        });
        const whole = (v: number, snap: number) => Math.abs(v / snap - Math.round(v / snap)) < 1e-6;
        for (const dpr of [1, 1.25, 1.5, 2, 3]) {
            for (const zoom of [0.5, 0.6, 0.75, 0.8, 0.9, 1, 1.1, 1.25, 1.33, 1.5, 1.75, 2]) {
                const snap = 1 / (dpr * zoom);
                const at = `dpr ${dpr}, zoom ${zoom}`;
                const env = { ...vars, "--snap-chrome": `${snap}px` };
                const size = evaluate("var(--mark-size)", env);
                const gap = evaluate("var(--mark-gap)", env);
                const [bar, left, upper, lower] = rects.map((r) => ({
                    x: evaluate(r.x, env),
                    y: evaluate(r.y, env),
                    w: evaluate(r.width, env),
                    h: evaluate(r.height, env),
                }));
                // The mark is what it was: 20px, rounded to whole device pixels (never over 2.5 device pixels off).
                expect(whole(size, snap), at).toBe(true);
                expect(Math.abs(size - 20), at).toBeLessThanOrEqual(2.5 * snap + 1e-6);
                // Every edge of every block is on a whole device pixel, and no block is empty.
                for (const r of [bar, left, upper, lower]) {
                    for (const v of [r.x, r.y, r.x + r.w, r.y + r.h]) expect(whole(v, snap), at).toBe(true);
                    expect(r.w, at).toBeGreaterThan(0);
                    expect(r.h, at).toBeGreaterThan(0);
                }
                // One gap, a whole number of device pixels and at least one, between the bar and the blocks under it, the left
                // and right blocks, and the two right blocks.
                expect(whole(gap, snap) && gap >= snap - 1e-6, at).toBe(true);
                expect(left.y - (bar.y + bar.h), at).toBeCloseTo(gap, 6);
                expect(upper.y - (bar.y + bar.h), at).toBeCloseTo(gap, 6);
                expect(upper.x - (left.x + left.w), at).toBeCloseTo(gap, 6);
                expect(lower.y - (upper.y + upper.h), at).toBeCloseTo(gap, 6);
                // They tile the mark's square: the bar spans it, the left block and the lower right block reach its foot and
                // its right edge.
                expect(bar.w, at).toBeCloseTo(size, 6);
                expect(left.y + left.h, at).toBeCloseTo(size, 6);
                expect(lower.y + lower.h, at).toBeCloseTo(size, 6);
                expect(upper.x + upper.w, at).toBeCloseTo(size, 6);
                // Each is within a device pixel and a half of the 20 x 20 grid's shape at that size.
                const unit = size / 20;
                for (const [r, shape] of [
                    [bar, [0, 0, 20, 6]],
                    [left, [0, 7, 10, 13]],
                    [upper, [11, 7, 9, 6]],
                    [lower, [11, 14, 9, 6]],
                ] as const) {
                    const got = [r.x, r.y, r.w, r.h];
                    shape.forEach((s, i) => expect(Math.abs(got[i] - s * unit), `${at} ${shape}`).toBeLessThanOrEqual(1.5 * snap + gap));
                }
            }
        }
    });

    it("leaves an even number of device pixels around the mark, so centring it never lands on half a pixel (1x at 150%)", () => {
        const scss = readFileSync(join(process.cwd(), "frontend/app/window/logo-menu.scss"), "utf8");
        // The anchor is the mark plus twice a whole number of device pixels (round(down, ..., --snap-chrome)).
        expect(scss).toMatch(
            /\.logo-menu-anchor \{[^}]*height: calc\(\s*5 \* var\(--mark-cell\) \+ 2 \* round\(down, calc\(\(100% \+ var\(--space-1-5\) - var\(--snap-chrome\) - 5 \* var\(--mark-cell\)\) \/ 2\), var\(--snap-chrome\)\)\s*\);/,
        );
    });

    it("puts the mark's left edge on a whole device pixel at every chrome zoom and pixel ratio (left of the tabs)", () => {
        const scss = scssText();
        const rule = scss.match(/\.logo-menu-anchor:not\(\.logo-menu-anchor--right\) \{([^}]*)\}/)?.[1];
        expect(rule, "the left anchor rule").toBeTruthy();
        const prop = (name: string) => rule!.match(new RegExp(`${name}: ([^;]+);`))![1].replace(/\s+/g, " ").trim();
        const vars: Record<string, string> = {};
        for (const name of ["--mark-cell", "--mark-size"]) vars[name] = declared(scss, name);
        const whole = (v: number, snap: number) => Math.abs(v / snap - Math.round(v / snap)) < 1e-6;
        for (const dpr of [1, 1.25, 1.5, 2, 3]) {
            for (const zoom of [0.5, 0.6, 0.75, 0.8, 0.9, 1, 1.1, 1.25, 1.33, 1.5, 1.75, 2]) {
                const snap = 1 / (dpr * zoom);
                const at = `dpr ${dpr}, zoom ${zoom}`;
                const env = { ...vars, "--snap-chrome": `${snap}px` };
                const size = evaluate("var(--mark-size)", env);
                const margin = evaluate(prop("margin-left"), env);
                const width = evaluate(prop("width"), env);
                // The margin is a whole number of device pixels, and at least one.
                expect(whole(margin, snap) && margin >= snap - 1e-6, at).toBe(true);
                // The room each side of the mark in the anchor is a whole number of device pixels too (never negative),
                // so the mark's origin, the margin plus that room, is whole.
                const room = (width - size) / 2;
                expect(room, at).toBeGreaterThanOrEqual(-1e-6);
                expect(whole(room, snap), at).toBe(true);
                expect(whole(margin + room, snap), at).toBe(true);
                // And it is what it was where the pixels were whole already: 26px wide around the 20px mark at 1x, 100%.
                if (dpr === 1 && zoom === 1) expect([margin, width], at).toEqual([1, 26]);
            }
        }
    });

    it("takes its colour from the theme's primary colour, as the three bars did, brighter on hover", () => {
        const scss = readFileSync(join(process.cwd(), "frontend/app/window/logo-menu.scss"), "utf8");
        expect(scss).toMatch(/\.logo-menu-btn \{[^}]*color: var\(--accent-color\);/);
        expect(scss).toMatch(/&:hover \{\s*color: color-mix\(in srgb, var\(--accent-color\), white 25%\);/);
        expect(scss).not.toMatch(/brand-mark/);
    });
});
