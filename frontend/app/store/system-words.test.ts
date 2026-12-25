// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Text that differs by system: the base key names no system, and each system's own key names only its own.

import { describe, expect, it } from "vitest";
import en from "@/app/i18n/locales/en.json";
import { keyForSystem } from "./system-words";

const dictionary = en as Record<string, string>;

/** What only one system has, by system. */
const OWN_WORDS = {
    win32: /Windows|WSL|Task Manager/,
    darwin: /macOS|Activity Monitor|menu bar|Keychain/,
    linux: /Linux|wl-clipboard|xclip|xsel/,
};
type System = keyof typeof OWN_WORDS;

/** Each text that differs by system, and the systems it has its own words for. A plural is checked in both forms. */
const DIFFERING: Array<[string, System[]]> = [
    ["settings.animations.help.system", ["win32", "darwin"]],
    ["settings.browser.profiles.description", ["win32"]],
    ["settings.notifications.showTray.description", ["win32", "darwin"]],
    ["settings.terminal.defaultShell.description", ["win32"]],
    ["settings.terminal.tmuxControl.description", ["win32"]],
    ["sections.connectors.remotesTip", ["win32"]],
    ["tower.view.groupAppTitle", ["win32"]],
    ["cmd.open.tower", ["win32", "darwin"]],
    ["cmd.new.tower", ["win32", "darwin"]],
    ["hostPopover.lanEnable", ["win32", "darwin"]],
    ["quitNotice.survivors", ["win32", "darwin", "linux"]],
    ["settingsTransfer.copyFailed", ["linux"]],
];

/** The dictionary's strings for a key: itself, or its plural forms. */
function strings(key: string): string[] {
    const forms = [dictionary[key], dictionary[`${key}.one`], dictionary[`${key}.other`]].filter((v) => v !== undefined);
    expect(forms, key).not.toHaveLength(0);
    return forms;
}

const SYSTEMS = Object.keys(OWN_WORDS) as System[];

describe("keyForSystem", () => {
    const own = { win32: "k.win32", linux: "k.linux" };

    it("is the base key until the system is known", () => {
        expect(keyForSystem(null, "k", own)).toBe("k");
    });

    it("is the system's own key where it has one, and the base key elsewhere", () => {
        expect(keyForSystem("win32", "k", own)).toBe("k.win32");
        expect(keyForSystem("linux", "k", own)).toBe("k.linux");
        expect(keyForSystem("darwin", "k", own)).toBe("k");
    });
});

describe.each(DIFFERING)("%s", (key, systems) => {
    it("names no system in its base words", () => {
        for (const text of strings(key)) {
            for (const system of SYSTEMS) expect(text).not.toMatch(OWN_WORDS[system]);
        }
    });

    it("names only its own system in each system's words", () => {
        for (const system of systems) {
            for (const text of strings(`${key}.${system}`)) {
                for (const other of SYSTEMS.filter((s) => s !== system)) expect(text).not.toMatch(OWN_WORDS[other]);
            }
        }
    });
});

describe("text that names no system anywhere", () => {
    it.each([
        "settings.notifications.osTest.description",
        "settings.notifications.taskbarAttention.description",
    ])("%s", (key) => {
        for (const system of SYSTEMS) expect(dictionary[key]).not.toMatch(OWN_WORDS[system]);
    });
});
