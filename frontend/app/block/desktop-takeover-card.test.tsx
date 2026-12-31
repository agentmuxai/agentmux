// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The card that gives an agent the person's mouse and keyboard: a click already on its way when it
 * appears must give nothing (docs/specs/SPEC_DESKTOP_TAKEOVER_2026_12_31.md §3.1).
 */

import { cleanup, fireEvent, render, screen } from "@solidjs/testing-library";
import { afterEach, describe, expect, it, vi } from "vitest";

import { DesktopTakeoverCard } from "./desktop-takeover-card";

const REQUEST = {
    id: "t1",
    agent: "Nova",
    app: "notepad",
    title: "",
    asked_ms: 1,
    block_id: "b1",
    grant_minutes: 10,
    takeover: { apps: ["notepad", "calc"], reason: "file the invoices", minutes: 10 },
};

describe("the full control card", () => {
    afterEach(() => {
        cleanup();
        vi.useRealTimers();
    });

    it("gives nothing in its first second, and names the apps and the agent's reason", async () => {
        vi.useFakeTimers();
        const decide = vi.fn(async () => {});
        render(() => <DesktopTakeoverCard request={REQUEST} decide={decide} close={() => {}} />);
        expect(screen.getByText(/notepad, calc/)).toBeTruthy();
        expect(screen.getByText(/file the invoices/)).toBeTruthy();
        const give = screen.getByRole("button", { name: /Give control for 10 min/ });
        fireEvent.click(give);
        expect(decide).not.toHaveBeenCalled();
        vi.advanceTimersByTime(1000);
        fireEvent.click(give);
        expect(decide).toHaveBeenCalledWith("timed");
    });

    it("is refused with one click at any time", () => {
        const decide = vi.fn(async () => {});
        render(() => <DesktopTakeoverCard request={REQUEST} decide={decide} close={() => {}} />);
        fireEvent.click(screen.getByRole("button", { name: /Don't allow/ }));
        expect(decide).toHaveBeenCalledWith("deny");
    });
});
