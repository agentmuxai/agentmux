// @vitest-environment jsdom
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * A source-tree (`task dev`) instance plays nothing until its sounds are turned on in its own settings; the installed
 * build is unchanged; and a setting the person made wins in both. The player is not primed, so the tests watch `play()`.
 */

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const h = vi.hoisted(() => ({ settings: {} as Record<string, unknown>, dev: false }));

vi.mock("../open-when-idle", () => ({ whenIdleAfterFirstPaint: () => () => undefined }));
vi.mock("@/app/store/global", () => ({ getSettingsKeyAtom: (key: string) => () => h.settings[key] }));
// The host bridge says whether this is a source-tree build.
(window as unknown as { api: object }).api = { getIsDev: () => h.dev };
vi.mock("@/app/store/focusManager", () => ({ focusManager: { blockFocusAtom: () => null } }));
vi.mock("@/app/window/window-focus", () => ({ makeWindowFocusSignal: () => () => true }));
let captured: ((blockId: string, event: { type: string; [k: string]: unknown }) => void) | null = null;
vi.mock("@/app/store/agent-pane-state-store", () => ({
    addEventListener: (l: typeof captured) => {
        captured = l;
        return () => {
            captured = null;
        };
    },
}));

import { __getSoundPlayer, __resetSoundService, installSoundService } from "../sound-service";
import { __resetSoundListeners } from "../sound-events";

describe("sounds in a dev instance", () => {
    let playSpy: ReturnType<typeof vi.spyOn>;
    let cleanup: () => void;

    beforeEach(() => {
        h.settings = {};
        h.dev = false;
        __resetSoundService();
        __resetSoundListeners();
        captured = null;
        playSpy = vi.spyOn(__getSoundPlayer(), "play").mockImplementation(() => null);
        cleanup = installSoundService();
    });

    afterEach(() => {
        cleanup();
        playSpy.mockRestore();
    });

    const turnCompleted = () => captured?.("blk-1", { type: "turn-ended", outcome: "completed", statsMerged: false, stoppingCleared: false });

    it("plays nothing in a dev build with no setting", () => {
        h.dev = true;
        turnCompleted();
        expect(playSpy).not.toHaveBeenCalled();
    });

    it("plays when the person turned sounds on in that instance", () => {
        h.dev = true;
        h.settings["notify:sounds:enabled"] = true;
        turnCompleted();
        expect(playSpy).toHaveBeenCalledTimes(1);
    });

    it("plays in the installed build with no setting, as before", () => {
        turnCompleted();
        expect(playSpy).toHaveBeenCalledTimes(1);
    });

    it("stays silent in the installed build when the person turned sounds off", () => {
        h.settings["notify:sounds:enabled"] = false;
        turnCompleted();
        expect(playSpy).not.toHaveBeenCalled();
    });
});
