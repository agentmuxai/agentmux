// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { describe, expect, it, vi } from "vitest";

const openOrFocusPaneIdByView = vi.hoisted(() => vi.fn(async () => "settings-1"));
vi.mock("./block-component-registry", () => ({ openOrFocusPaneIdByView }));
// The deep links' window code, loaded on demand by the opener: only its claim matters here, and loading the real one
// under a full run can outlast a test's time.
vi.mock("@/app/deeplinks/open-deps", () => ({ claimedPlace: (meta: Record<string, unknown>) => ({ ...meta, "deeplink:claim": Date.now() }) }));

import { clearKeyboardRowRequest, keyboardRowRequest, openKeyboardSettings } from "./keyboard-focus-request";

describe("openKeyboardSettings", () => {
    it("goes to a Settings pane open in another tab instead of opening a second one", async () => {
        await openKeyboardSettings("app:newtab");
        // A command's line is a link's place: the pane's focus is claimed with it (SPEC_DEEP_LINK_FOCUS step 5).
        const place = { "settings:section": "keyboard", "deeplink:claim": expect.any(Number) };
        expect(openOrFocusPaneIdByView).toHaveBeenCalledWith("settings", { meta: { view: "settings", ...place } }, place, { switchTabs: true });
    });

    it("claims nothing when no command is asked for: the section's search is the pane's focus as always", async () => {
        openOrFocusPaneIdByView.mockClear();
        await openKeyboardSettings();
        expect(openOrFocusPaneIdByView).toHaveBeenCalledWith("settings", { meta: { view: "settings", "settings:section": "keyboard" } }, { "settings:section": "keyboard" }, { switchTabs: true });
    });

    it("asks the pane it opened, and only that pane, to show the command", async () => {
        clearKeyboardRowRequest();
        await openKeyboardSettings("app:newtab");
        expect(keyboardRowRequest()).toEqual({ command: "app:newtab", blockId: "settings-1" });
    });
});
