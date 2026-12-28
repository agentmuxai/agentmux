// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** Settings → Agents → Suggestions: the switch for `agent:promptsuggestions`. */

import { cleanup, fireEvent, render, screen } from "@solidjs/testing-library";
import { afterEach, describe, expect, it, vi } from "vitest";

const setConfig = vi.fn();
let settings: Record<string, unknown> = {};
vi.mock("@/app/store/rpc-api", () => ({
    RpcApi: { SetConfigCommand: (...args: unknown[]) => setConfig(...args) },
}));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));
vi.mock("@/app/store/global", () => ({ settingsAtom: () => settings }));

import { PromptSuggestions, PROMPT_SUGGESTIONS_SETTING } from "./prompt-suggestions-setting";

const suggestSwitch = () =>
    document.getElementById(`setting-${PROMPT_SUGGESTIONS_SETTING.id}`)?.querySelector('[role="switch"]') ?? null;

afterEach(() => {
    cleanup();
    setConfig.mockReset();
    settings = {};
});

describe("Suggest the next message in Settings", () => {
    it("is on until the person turns it off, and turning it off writes agent:promptsuggestions false", () => {
        render(() => <PromptSuggestions />);
        expect(screen.getByText((_, el) => el?.classList.contains("ui-field-label") && el.textContent === "Suggest the next message")).toBeTruthy();
        expect(suggestSwitch()?.getAttribute("aria-checked")).toBe("true");
        fireEvent.click(suggestSwitch()!);
        expect(setConfig).toHaveBeenCalledWith({}, { "agent:promptsuggestions": false });
    });

    it("shows off when the setting is false, and turning it on writes true", () => {
        settings = { "agent:promptsuggestions": false };
        render(() => <PromptSuggestions />);
        expect(suggestSwitch()?.getAttribute("aria-checked")).toBe("false");
        fireEvent.click(suggestSwitch()!);
        expect(setConfig).toHaveBeenCalledWith({}, { "agent:promptsuggestions": true });
    });
});
