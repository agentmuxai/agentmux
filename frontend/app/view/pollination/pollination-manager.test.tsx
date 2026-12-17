// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { cleanup, render, screen } from "@solidjs/testing-library";
import { afterEach, describe, expect, it, vi } from "vitest";
import { PollinationManager } from "./pollination-manager";

afterEach(() => cleanup());

describe("Mind → Pollination", () => {
    it("says Pollination is off, names its setting and what it will do", () => {
        render(() => <PollinationManager />);
        const line = screen.getByText(/Pollination is off/);
        expect(line).toHaveTextContent("pollination:enabled");
        expect(line).toHaveTextContent("move knowledge an agent picked up outside its specialty to the specialist who owns it");
    });
});
