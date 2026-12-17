// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { cleanup, render, screen } from "@solidjs/testing-library";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const setting = vi.hoisted(() => ({ enabled: false }));
vi.mock("@/app/store/global", async (orig) => ({
    ...(await orig<object>()),
    getSettingsKeyAtom: (key: string) => () => (key === "pollination:enabled" ? setting.enabled : undefined),
}));

import { PollinationManager } from "./pollination-manager";

beforeEach(() => {
    setting.enabled = false;
});
afterEach(() => cleanup());

describe("Mind → Pollination", () => {
    it("says Pollination is off, names its setting and what it will do", () => {
        render(() => <PollinationManager />);
        const line = screen.getByText(/Pollination is off/);
        expect(line).toHaveTextContent("pollination:enabled");
        expect(line).toHaveTextContent("move knowledge an agent picked up outside its specialty to the specialist who owns it");
    });

    it("says Pollination is on when the pollination:enabled setting is on", () => {
        setting.enabled = true;
        render(() => <PollinationManager />);
        expect(screen.getByText(/Pollination is on/)).toHaveTextContent(
            "Dreams moves knowledge an agent picked up outside its specialty to the specialist who owns it"
        );
        expect(screen.queryByText(/Pollination is off/)).toBeNull();
    });
});
