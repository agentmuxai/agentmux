// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// While an agent is attached to read this instance, the status bar says who and for how long, and one click ends it.

import { cleanup, fireEvent, render, screen, waitFor } from "@solidjs/testing-library";
import { createSignal } from "solid-js";
import { afterEach, describe, expect, it, vi } from "vitest";

type State = { leases: { agent: string; levels: string[]; seconds_left: number }[]; readAt: number };
const h = vi.hoisted(() => ({
    state: null as null | ReturnType<typeof import("solid-js").createSignal<State>>,
    stop: vi.fn(),
}));
vi.mock("@/app/store/debug-attach", () => ({
    debugAttach: () => h.state![0](),
    minutesLeft: (l: { seconds_left: number }) => Math.ceil(l.seconds_left / 60),
    startDebugAttach: () => {},
    stopDebugAttach: () => {
        h.stop();
        h.state![1]({ leases: [], readAt: 0 });
        return Promise.resolve();
    },
}));

import { DebugAttachStatus } from "./DebugAttachStatus";

afterEach(cleanup);

describe("DebugAttachStatus", () => {
    it("shows nothing while nobody is attached", () => {
        h.state = createSignal<State>({ leases: [], readAt: 0 });
        render(() => <DebugAttachStatus />);
        expect(screen.queryByRole("button")).toBeNull();
    });

    it("names the agent and the time left, and says it reads and changes nothing", () => {
        h.state = createSignal<State>({ leases: [{ agent: "Agent One", levels: ["observe"], seconds_left: 1500 }], readAt: 0 });
        render(() => <DebugAttachStatus />);
        expect(screen.getByText("Agent One is reading this instance (25 min). Stop")).toBeTruthy();
        const tip = screen.getByRole("button").getAttribute("data-tip") ?? "";
        expect(tip).toContain("read-only");
        expect(tip).toContain("changes nothing");
    });

    it("names every agent that is attached, with the longest time left", () => {
        h.state = createSignal<State>({
            leases: [
                { agent: "Agent One", levels: ["observe"], seconds_left: 600 },
                { agent: "Agent Two", levels: ["observe"], seconds_left: 1800 },
            ],
            readAt: 0,
        });
        render(() => <DebugAttachStatus />);
        expect(screen.getByText("Agent One, Agent Two is reading this instance (30 min). Stop")).toBeTruthy();
    });

    it("ends the attach with one click, and the chip goes", async () => {
        h.state = createSignal<State>({ leases: [{ agent: "Agent One", levels: ["observe"], seconds_left: 60 }], readAt: 0 });
        render(() => <DebugAttachStatus />);
        fireEvent.click(screen.getByRole("button"));
        await waitFor(() => expect(h.stop).toHaveBeenCalled());
        await waitFor(() => expect(screen.queryByRole("button")).toBeNull());
    });
});
