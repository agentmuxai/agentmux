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

import { destinationLabel } from "@/app/deeplinks/registry";
import { ERROR_CATALOG } from "@/app/errors/catalog";
import { t } from "@/app/i18n/i18n";
import { onSrvInfo } from "@/app/store/srv-info";
import { settingsEntriesFrom } from "@/app/modals/palette-settings";
import { SETTINGS_SECTION_LABELS, shownHere } from "./settings-model";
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

    it("calls the tray the menu bar on macOS, wherever Notifications names it", () => {
        const words = () => [
            SETTINGS_SECTION_LABELS.notifications,
            destinationLabel({ view: "settings", place: "section", values: { section: "notifications" } }, t),
            ERROR_CATALOG["AMX-LIFECYCLE-002"].retry as string,
            ...Object.values(NOTIFICATIONS_SETTINGS).flatMap((e) => [e.label, e.description ?? "", e.group ?? ""]),
        ];
        page.system = "darwin";
        expect(words().filter((w) => /\btray\b/i.test(w))).toEqual([]);
        expect(SETTINGS_SECTION_LABELS.notifications).toBe("Notifications & Menu Bar");
        expect(NOTIFICATIONS_SETTINGS.showTray.label).toBe("Show icon in the menu bar");
        expect(NOTIFICATIONS_SETTINGS.showTray.group).toBe("Menu bar");
        for (const system of ["win32", "linux"]) {
            page.system = system;
            expect(words().filter((w) => /menu bar/i.test(w)), system).toEqual([]);
            expect(SETTINGS_SECTION_LABELS.notifications).toBe("Notifications & Tray");
            expect(NOTIFICATIONS_SETTINGS.showTray.label).toBe("Show icon in the system tray");
        }
    });

    it("names Focus and the notification center only where the desktop has them", () => {
        const test = () => NOTIFICATIONS_SETTINGS.osTest.description!;
        for (const system of ["win32", "darwin"]) {
            page.system = system;
            expect(test(), system).toMatch(/Focus .* notification center/);
        }
        page.system = "linux";
        expect(test()).toContain("Do Not Disturb");
        expect(test()).not.toMatch(/Focus|notification center/);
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
        // tmux has no native Windows version, so "on this computer" does not hold there.
        expect(description()).not.toContain("tmux session (3.2 or newer, on this computer");
        server("linux");
        expect(description()).not.toContain("WSL");
    });
});
