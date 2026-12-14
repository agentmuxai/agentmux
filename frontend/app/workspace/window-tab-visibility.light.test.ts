// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * `window:lighttabshow` is on unless it is set to `false`: a missing key, or any value but an explicit `false`,
 * is the light show; `false` restores the old path (the show's layout reads in the click's own task).
 */

import { beforeEach, describe, expect, it, vi } from "vitest";

const h = vi.hoisted(() => ({ value: undefined as unknown }));
vi.mock("@/app/store/global", () => ({
    getSettingsKeyAtom: () => () => h.value,
}));

import { lightTabShow } from "./window-tab-visibility";

beforeEach(() => {
    h.value = undefined;
});

describe("lightTabShow", () => {
    it("is on when the setting is missing", () => {
        expect(lightTabShow()).toBe(true);
    });

    it("is on when it is true, and when it is null (cleared)", () => {
        h.value = true;
        expect(lightTabShow()).toBe(true);
        h.value = null;
        expect(lightTabShow()).toBe(true);
    });

    it("is off only for an explicit false: the old path", () => {
        h.value = false;
        expect(lightTabShow()).toBe(false);
    });
});
