// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** Settings → Agents → Debug attach: the switch for `debug:attach:enabled`. */

import { cleanup, fireEvent, render, screen } from "@solidjs/testing-library";
import { afterEach, describe, expect, it, vi } from "vitest";

const setConfig = vi.fn();
let settings: Record<string, unknown> = {};

vi.mock("@/app/store/rpc-api", () => ({
    RpcApi: { SetConfigCommand: (...args: unknown[]) => setConfig(...args) },
}));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));
vi.mock("@/app/store/global", () => ({ settingsAtom: () => settings }));
vi.mock("@/app/store/dev-mode", () => ({ devModeOn: () => false }));

// The instruction sets manager needs the pane's modal layer; this test is about the rows around it.
vi.mock("@/app/view/bundle/bundle-manager", () => ({ BundleManager: () => null }));
import { AGENTS_SETTINGS, AgentsSection } from "./agents-section";
import { DEBUG_ATTACH_SETTING } from "./debug-attach-setting";

const attachSwitch = () => document.getElementById(`setting-${DEBUG_ATTACH_SETTING.id}`)?.querySelector('[role="switch"]') ?? null;

afterEach(() => {
    cleanup();
    setConfig.mockReset();
    settings = {};
});

describe("Debug attach in Settings", () => {
    it("is on until the person turns it off, and turning it off writes debug:attach:enabled", () => {
        render(() => <AgentsSection />);
        expect(screen.getByText("Debug attach")).toBeTruthy();
        expect(attachSwitch()?.getAttribute("aria-checked")).toBe("true");
        fireEvent.click(attachSwitch()!);
        expect(setConfig).toHaveBeenCalledWith({}, { "debug:attach:enabled": false });
    });

    it("shows off when the setting is false, and turning it on writes true", () => {
        settings = { "debug:attach:enabled": false };
        render(() => <AgentsSection />);
        expect(attachSwitch()?.getAttribute("aria-checked")).toBe("false");
        fireEvent.click(attachSwitch()!);
        expect(setConfig).toHaveBeenCalledWith({}, { "debug:attach:enabled": true });
    });

    it("is found by search", () => {
        expect(AGENTS_SETTINGS.debugAttach).toBe(DEBUG_ATTACH_SETTING);
        expect(DEBUG_ATTACH_SETTING.keywords).toContain("debug:attach:enabled");
    });
});
