// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** Settings → Appearance → Agent watermark: the `agent:watermark` setting, Off / Subtle / Strong, Subtle unless set. */

import { cleanup, fireEvent, render, screen, within } from "@solidjs/testing-library";
import { afterEach, describe, expect, it, vi } from "vitest";

const setConfig = vi.fn();
let settings: Record<string, unknown> = {};
vi.mock("@/app/store/rpc-api", () => ({
    RpcApi: { SetConfigCommand: (...args: unknown[]) => setConfig(...args) },
}));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));
vi.mock("@/app/store/global", () => ({ settingsAtom: () => settings }));

import { AgentWatermarkSetting, AGENT_WATERMARK_SETTING } from "./agent-watermark-setting";
import { APPEARANCE_SETTINGS } from "./appearance-section";

const group = () => screen.getByRole("radiogroup", { name: "Agent watermark" });
const selected = () => within(group()).getAllByRole("radio").find((r) => r.getAttribute("aria-checked") === "true")?.textContent;

afterEach(() => {
    cleanup();
    setConfig.mockReset();
    settings = {};
});

describe("the agent watermark in Settings", () => {
    it("reads Subtle when nothing is set, and says what a value that is not a level means", () => {
        render(() => <AgentWatermarkSetting />);
        expect(selected()).toBe("Subtle");
        cleanup();
        settings = { "agent:watermark": "loud" };
        render(() => <AgentWatermarkSetting />);
        expect(selected()).toBe("Subtle");
    });

    it("reads the saved level", () => {
        for (const [value, label] of [["off", "Off"], ["subtle", "Subtle"], ["strong", "Strong"]] as const) {
            settings = { "agent:watermark": value };
            render(() => <AgentWatermarkSetting />);
            expect(selected()).toBe(label);
            cleanup();
        }
    });

    it("writes the level that was picked", () => {
        render(() => <AgentWatermarkSetting />);
        fireEvent.click(within(group()).getByText("Strong"));
        expect(setConfig).toHaveBeenCalledWith({}, { "agent:watermark": "strong" });
        fireEvent.click(within(group()).getByText("Off"));
        expect(setConfig).toHaveBeenLastCalledWith({}, { "agent:watermark": "off" });
    });

    it("is in Appearance and found by its words", () => {
        expect(APPEARANCE_SETTINGS.agentWatermark).toBe(AGENT_WATERMARK_SETTING);
        expect(AGENT_WATERMARK_SETTING.section).toBe("appearance");
        expect(AGENT_WATERMARK_SETTING.keywords).toEqual(expect.arrayContaining(["watermark", "agent:watermark"]));
        expect(AGENT_WATERMARK_SETTING.description).toMatch(/screenshots and recordings/);
    });
});
