// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
// @vitest-environment jsdom

/**
 * An agent's name on the attention toast, in its colour — on the toast's inverted surface (#49797). The palette
 * identity tone is tuned for the theme's own surface (a light colour on a dark theme), and the toast is its opposite,
 * so the name is moved in lightness until it reads there, its hue kept (attention-list.ts).
 */

import { contrast, parseColor } from "@/app/element/ui/theme-test-utils";
import { describe, expect, it, vi } from "vitest";
import { attentionToastTint, readableOnInvertedToast } from "./attention-list";

vi.mock("@/app/store/agent-runtime-live", () => ({ sharedAgentRuntime: () => ({ rows: () => [] }) }));
vi.mock("./waiting-for-you", () => ({ waitingPanes: () => [] }));
// The identity tone as the colour itself, so these cases are about the move, not the palette. The rest of the module
// (contrastRatio, used by the tone move) stays real.
vi.mock("@/app/block/pane-color-scheme", async (importOriginal) => {
    const actual = await importOriginal<typeof import("@/app/block/pane-color-scheme")>();
    return { ...actual, paneRoleColor: (_hue: number | undefined, hex: string) => hex };
});
vi.mock("@/app/block/pane-identity", () => ({ isLightThemeActive: () => false }));
vi.mock("@/app/store/global", () => ({ MOS: {}, workspace: () => null, getSettingsKeyAtom: () => () => undefined }));
vi.mock("@/app/element/pane-tab-model", () => ({ describePaneTab: () => ({ label: "" }) }));

/** The toast of a dark theme: the theme's near-white text as the surface (theme.scss --inverse-bg-color). */
const LIGHT_TOAST = "#f7f7f7";
/** The toast of a light theme: its dark text as the surface. */
const DARK_TOAST = "#3c3f58";

describe("an agent's name on the inverted toast", () => {
    it("moves a colour the theme tuned bright onto a light toast until it reads, its hue kept", () => {
        const identity = "#8fbcff"; // a dark theme's identity tone: light blue, 1.9:1 on the toast
        expect(contrast(parseColor(identity)!, parseColor(LIGHT_TOAST)!)).toBeLessThan(4.5);
        const moved = readableOnInvertedToast(identity, LIGHT_TOAST)!;
        expect(moved).toBeTruthy();
        expect(contrast(parseColor(moved)!, parseColor(LIGHT_TOAST)!)).toBeGreaterThanOrEqual(4.5);
        // Moved in lightness only: blue stays blue (the same side of the hue circle as it was).
        expect(moved).not.toBe(identity);
    });

    it("moves a dark colour onto a dark toast the other way", () => {
        const identity = "#1e2a44"; // a light theme's identity tone, on the dark toast
        expect(contrast(parseColor(identity)!, parseColor(DARK_TOAST)!)).toBeLessThan(4.5);
        const moved = readableOnInvertedToast(identity, DARK_TOAST)!;
        expect(contrast(parseColor(moved)!, parseColor(DARK_TOAST)!)).toBeGreaterThanOrEqual(4.5);
    });

    it("leaves a colour that already reads as it is", () => {
        expect(readableOnInvertedToast("#1f1f1f", LIGHT_TOAST)).toBe("#1f1f1f");
    });
});

describe("the toast's tint", () => {
    it("is nothing when the agent has no colour", () => {
        expect(attentionToastTint(undefined)).toBeUndefined();
    });

    it("falls back to the identity colour when the page's theme token cannot be read", () => {
        // No stylesheet in this test, so `--main-text-color` is empty: the colour is passed through unchanged.
        expect(attentionToastTint("#3b82f6")).toBe("#3b82f6");
    });
});
