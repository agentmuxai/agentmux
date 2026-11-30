// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
// @vitest-environment jsdom

/**
 * The pane's watermark value follows the setting, the pane's colour, its dormancy and the theme, with no reload
 * (docs/specs/SPEC_AGENT_PANE_WATERMARK_2026_11_30.md §4, §6). The agent view, floating and torn-off panes, container agents and
 * panes with no colour all draw the same `.agent-view`, so this one hook is what they share.
 */

import { createRoot, createSignal } from "solid-js";
import { beforeEach, describe, expect, it, vi } from "vitest";

const h = vi.hoisted(() => {
    const state = { light: false, color: "#00aa88" as string | undefined, setting: undefined as unknown, read: (() => undefined) as () => unknown };
    state.read = () => state.setting;
    return state;
});

vi.mock("@/app/block/pane-identity", () => ({ blockRoleColor: () => h.color, isLightThemeActive: () => h.light }));
vi.mock("@/app/store/block-atom-cache", () => ({ getSettingsKeyAtom: () => () => h.read() }));
vi.mock("@/app/store/window-appearance", () => ({ appliedWindowTheme: () => "default" }));

import { useAgentWatermark } from "./use-watermark";
import { watermarkUrl } from "./watermark-tile";
import { FALLBACK_INK, REFERENCE_SURFACE, watermarkAlpha } from "./watermark-tone";

const draw = (over: { name?: string | undefined; dormant?: boolean } = {}) =>
    createRoot((dispose) => {
        const [name] = createSignal("name" in over ? over.name : "Korp");
        const [dormant] = createSignal(over.dormant ?? false);
        const value = useAgentWatermark({ block: () => ({ meta: {} }) as Block, agentName: name, renderDormant: dormant });
        const out = value();
        dispose();
        return out;
    });

beforeEach(() => {
    h.light = false;
    h.color = "#00aa88";
    h.setting = undefined;
    h.read = () => h.setting;
});

describe("useAgentWatermark", () => {
    it("draws the tile in the agent's colour at the subtle level when the setting is unset", () => {
        const surface = REFERENCE_SURFACE.dark;
        expect(draw()).toBe(watermarkUrl("Korp", "#00aa88", watermarkAlpha("subtle", "#00aa88", surface)));
    });

    it("is none when the setting is off, and the strong level is a stronger tile than subtle", () => {
        h.setting = "off";
        expect(draw()).toBeUndefined();
        h.setting = "subtle";
        const subtle = draw();
        h.setting = "strong";
        const strong = draw();
        expect(strong).toBeDefined();
        expect(strong).not.toBe(subtle);
    });

    it("treats a value that is not a level as the default", () => {
        h.setting = "loud";
        expect(draw()).toBe(draw());
        h.setting = undefined;
        const fallback = draw();
        h.setting = "loud";
        expect(draw()).toBe(fallback);
    });

    it("drops the image while the pane is dormant, and has none for an agent with no name", () => {
        expect(draw({ dormant: true })).toBeUndefined();
        expect(draw({ name: "" })).toBeUndefined();
        expect(draw({ name: undefined })).toBeUndefined();
    });

    it("draws in the muted ink when the pane has no colour of its own, by theme kind", () => {
        h.color = undefined;
        expect(draw()).toBe(watermarkUrl("Korp", FALLBACK_INK.dark, watermarkAlpha("subtle", FALLBACK_INK.dark, REFERENCE_SURFACE.dark)));
        h.light = true;
        expect(draw()).toBe(watermarkUrl("Korp", FALLBACK_INK.light, watermarkAlpha("subtle", FALLBACK_INK.light, REFERENCE_SURFACE.light)));
    });

    it("shows the host-free name, so the same agent on two hosts shares one tile", () => {
        expect(draw({ name: "Korp@narko" })).toBe(draw({ name: "Korp" }));
    });

    it("follows the setting, the theme's kind and the dormancy live, with no new hook call", () => {
        const [setting, setSetting] = createSignal<unknown>("subtle");
        const [dormant, setDormant] = createSignal(false);
        h.read = setting;
        const results: Array<string | undefined> = [];
        createRoot((dispose) => {
            const value = useAgentWatermark({ block: () => ({ meta: {} }) as Block, agentName: () => "Korp", renderDormant: dormant });
            results.push(value());
            setSetting("strong");
            results.push(value());
            setSetting("off");
            results.push(value());
            setSetting("subtle");
            setDormant(true);
            results.push(value());
            setDormant(false);
            results.push(value());
            dispose();
        });
        const [subtle, strong, off, dormantNow, back] = results;
        expect(subtle).toBeDefined();
        expect(strong).toBeDefined();
        expect(strong).not.toBe(subtle);
        expect(off).toBeUndefined();
        expect(dormantNow).toBeUndefined();
        expect(back).toBe(subtle);
    });
});
