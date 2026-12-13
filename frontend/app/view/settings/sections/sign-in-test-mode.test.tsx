// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** Settings → Agents → Sign-in test mode: the switch for `browser:signintestmode`. */

import { cleanup, fireEvent, render, screen } from "@solidjs/testing-library";
import { afterEach, describe, expect, it, vi } from "vitest";

const setConfig = vi.fn();
let settings: Record<string, unknown> = {};
vi.mock("@/app/store/rpc-api", () => ({
    RpcApi: { SetConfigCommand: (...args: unknown[]) => setConfig(...args) },
}));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));
vi.mock("@/app/store/global", () => ({ settingsAtom: () => settings }));

import { AGENTS_SETTINGS, AgentsSection } from "./agents-section";
import { SIGN_IN_TEST_MODE_SETTING } from "./sign-in-test-mode";

const testSwitch = () => document.getElementById(`setting-${SIGN_IN_TEST_MODE_SETTING.id}`)?.querySelector('[role="switch"]') ?? null;

afterEach(() => {
    cleanup();
    setConfig.mockReset();
    settings = {};
});

describe("Sign-in test mode in Settings", () => {
    it("is off until the person turns it on, and turning it on writes browser:signintestmode", () => {
        render(() => <AgentsSection />);
        expect(screen.getByText((_, el) => el?.classList.contains("ui-field-label") && el.textContent === "Sign-in test mode")).toBeTruthy();
        expect(testSwitch()?.getAttribute("aria-checked")).toBe("false");
        fireEvent.click(testSwitch()!);
        expect(setConfig).toHaveBeenCalledWith({}, { "browser:signintestmode": true });
    });

    it("shows on when the setting is on, and turning it off writes false", () => {
        settings = { "browser:signintestmode": true };
        render(() => <AgentsSection />);
        expect(testSwitch()?.getAttribute("aria-checked")).toBe("true");
        fireEvent.click(testSwitch()!);
        expect(setConfig).toHaveBeenCalledWith({}, { "browser:signintestmode": false });
    });

    it("is found by searching for a sign-in", () => {
        expect(AGENTS_SETTINGS.signInTestMode.keywords).toContain("sign in");
    });
});
