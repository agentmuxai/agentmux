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
let devMode = true;
vi.mock("@/app/store/dev-mode", () => ({ devModeOn: () => devMode }));

// The instruction sets manager needs the pane's modal layer; this test is about the rows around it.
vi.mock("@/app/view/bundle/bundle-manager", () => ({ BundleManager: () => null }));
import { AGENTS_SETTINGS, AgentsSection } from "./agents-section";
import { driversOf, SIGN_IN_TEST_DRIVERS_SETTING, SIGN_IN_TEST_MODE_SETTING } from "./sign-in-test-mode";
import { shownHere } from "../settings-model";

const testSwitch = () => document.getElementById(`setting-${SIGN_IN_TEST_MODE_SETTING.id}`)?.querySelector('[role="switch"]') ?? null;

afterEach(() => {
    cleanup();
    setConfig.mockReset();
    settings = {};
    devMode = true;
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

    it("is not there outside developer mode while nothing is set", () => {
        devMode = false;
        render(() => <AgentsSection />);
        expect(testSwitch()).toBeNull();
        expect(screen.queryByText("Sign-in test mode")).toBeNull();
        expect(shownHere(AGENTS_SETTINGS.signInTestMode)).toBe(false);
        expect(shownHere(AGENTS_SETTINGS.signInTestDrivers)).toBe(false);
    });

    it("stays there outside developer mode while it is on or an agent is listed, so it can be turned off", () => {
        devMode = false;
        for (const set of [{ "browser:signintestmode": true }, { "browser:signintestdrivers": ["korp"] }]) {
            settings = set;
            render(() => <AgentsSection />);
            expect(testSwitch()).not.toBeNull();
            expect(shownHere(AGENTS_SETTINGS.signInTestMode)).toBe(true);
            cleanup();
        }
    });

    it("is found by searching for a sign-in", () => {
        expect(AGENTS_SETTINGS.signInTestMode.keywords).toContain("sign in");
    });
});

describe("Agents allowed to drive test sign-in panes", () => {
    const row = () => document.getElementById(`setting-${SIGN_IN_TEST_DRIVERS_SETTING.id}`)!;
    const field = () => row().querySelector("input") as HTMLInputElement;
    const addButton = () => Array.from(row().querySelectorAll("button")).find((b) => b.textContent === "Add") as HTMLButtonElement;

    it("starts empty and writes nothing until an agent is added", () => {
        render(() => <AgentsSection />);
        expect(row().querySelectorAll("li").length).toBe(0);
        expect(addButton().disabled).toBe(true);
        expect(setConfig).not.toHaveBeenCalled();
    });

    it("adds an agent id (lowercased, trimmed) to browser:signintestdrivers, with Enter or the button", () => {
        settings = { "browser:signintestdrivers": ["korp"] };
        render(() => <AgentsSection />);
        fireEvent.input(field(), { target: { value: "  QTest " } });
        fireEvent.keyDown(field(), { key: "Enter" });
        expect(setConfig).toHaveBeenCalledWith({}, { "browser:signintestdrivers": ["korp", "qtest"] });
    });

    it("does not add an agent twice", () => {
        settings = { "browser:signintestdrivers": ["qtest"] };
        render(() => <AgentsSection />);
        fireEvent.input(field(), { target: { value: "QTest" } });
        fireEvent.click(addButton());
        expect(setConfig).not.toHaveBeenCalled();
    });

    it("removes one, and clears the setting when the last one goes", () => {
        settings = { "browser:signintestdrivers": ["korp", "qtest"] };
        render(() => <AgentsSection />);
        fireEvent.click(screen.getByLabelText("Remove korp"));
        expect(setConfig).toHaveBeenCalledWith({}, { "browser:signintestdrivers": ["qtest"] });
        cleanup();
        setConfig.mockReset();
        settings = { "browser:signintestdrivers": ["qtest"] };
        render(() => <AgentsSection />);
        fireEvent.click(screen.getByLabelText("Remove qtest"));
        expect(setConfig).toHaveBeenCalledWith({}, { "browser:signintestdrivers": null });
    });

    it("ignores values that are not agent ids", () => {
        expect(driversOf(["a", 3, "", " ", null, "b"])).toEqual(["a", "b"]);
        expect(driversOf(undefined)).toEqual([]);
        expect(driversOf("qtest")).toEqual([]);
    });

    it("is found by searching for a tester or a driver", () => {
        expect(AGENTS_SETTINGS.signInTestDrivers.keywords).toEqual(expect.arrayContaining(["driver", "tester"]));
    });
});
