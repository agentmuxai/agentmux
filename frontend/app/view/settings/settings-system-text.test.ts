// @vitest-environment jsdom
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Settings on each system: a row that does nothing there is left out, of the section and of both searches, and a
// description names only what that system has. Keys and the browser go by the page's system; shells by the server's.

import { beforeEach, describe, expect, it, vi } from "vitest";

const page = vi.hoisted(() => ({ system: "win32" }));
vi.mock("@/util/platformutil", () => ({
    getPlatform: () => page.system,
    isMacOS: () => page.system === "darwin",
    isLinux: () => page.system === "linux",
    isWindows: () => page.system === "win32",
}));

import { onSrvInfo } from "@/app/store/srv-info";
import { settingsEntriesFrom } from "@/app/modals/palette-settings";
import { shownHere } from "./settings-model";
import { BROWSER_SETTINGS } from "./sections/browser-section";
import { NOTIFICATIONS_SETTINGS } from "./sections/notifications-settings-index";
import { TERMINAL_SETTINGS } from "./sections/terminal-settings-index";

const server = (platform?: string) => onSrvInfo({ version: "1", platform });

beforeEach(() => {
    page.system = "win32";
    server(undefined);
    (window as any).api = {};
});

describe("a row that does nothing on this system", () => {
    it("Option as Meta is there on macOS only", () => {
        for (const [system, there] of [["darwin", true], ["win32", false], ["linux", false]] as const) {
            page.system = system;
            expect(shownHere(TERMINAL_SETTINGS.macOptionIsMeta), system).toBe(there);
        }
    });

    it("the taskbar dot is there in the Windows app only, not in a browser", () => {
        for (const [system, there] of [["win32", true], ["darwin", false], ["linux", false]] as const) {
            page.system = system;
            expect(shownHere(NOTIFICATIONS_SETTINGS.taskbarAttention), system).toBe(there);
        }
        page.system = "win32";
        (window as any).api = { systemNotifications: { state: () => "default" } };
        expect(shownHere(NOTIFICATIONS_SETTINGS.taskbarAttention)).toBe(false);
    });

    it("is not offered by the command palette either", () => {
        const [entry] = settingsEntriesFrom([TERMINAL_SETTINGS.macOptionIsMeta]);
        expect(entry.when?.()).toBe(false);
        page.system = "darwin";
        expect(entry.when?.()).toBe(true);
    });

    it("every other row is there", () => {
        expect(shownHere(TERMINAL_SETTINGS.defaultShell)).toBe(true);
    });
});

describe("a description by the page's system", () => {
    it("says where the tray icon is", () => {
        const tray = () => NOTIFICATIONS_SETTINGS.showTray.description!;
        expect(tray()).toContain("overflow");
        expect(tray()).not.toContain("menu bar");
        page.system = "darwin";
        expect(tray()).toContain("in the menu bar");
        expect(tray()).not.toContain("Windows");
        page.system = "linux";
        expect(tray()).toContain("system tray");
        expect(tray()).not.toMatch(/Windows|menu bar/);
    });

    it("mentions the Incognito tab on Windows only", () => {
        const profiles = () => BROWSER_SETTINGS.profiles.description!;
        expect(profiles()).toContain("Incognito");
        page.system = "linux";
        expect(profiles()).not.toContain("Incognito");
    });
});

describe("a description by the server's system", () => {
    it.each([
        ["default shell", () => TERMINAL_SETTINGS.defaultShell.description!],
        ["tmux sessions", () => TERMINAL_SETTINGS.tmuxControl.description!],
    ])("%s: WSL only where the server runs on Windows, and not before it has said", (_name, description) => {
        expect(description()).not.toContain("WSL");
        server("win32");
        expect(description()).toContain("WSL");
        server("linux");
        expect(description()).not.toContain("WSL");
    });
});
