// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { cleanup, fireEvent, render, screen } from "@solidjs/testing-library";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { AgentUnavailablePanel } from "./AgentUnavailablePanel";
import type { AgentUnavailableView, UnavailableAction, UnavailableDescriptor } from "./agent-unavailable";

const showContextMenu = vi.fn();
vi.mock("@/app/store/contextmenu", () => ({
    ContextMenuModel: { showContextMenu: (...a: unknown[]) => showContextMenu(...a) },
}));

let visualWidth = 800;

class TestResizeObserver {
    constructor(private cb: ResizeObserverCallback) {}
    observe(el: Element) {
        this.cb([{ target: el } as ResizeObserverEntry], this as unknown as ResizeObserver);
    }
    disconnect() {}
}
(globalThis as unknown as { ResizeObserver: unknown }).ResizeObserver = TestResizeObserver;

beforeEach(() => {
    visualWidth = 800;
    showContextMenu.mockClear();
    Element.prototype.getBoundingClientRect = () =>
        ({ width: visualWidth, height: 100, top: 0, left: 0, bottom: 100, right: visualWidth, x: 0, y: 0, toJSON: () => ({}) }) as DOMRect;
});

afterEach(cleanup);

function action(id: UnavailableAction["id"], label: string, extra: Partial<UnavailableAction> = {}): UnavailableAction {
    return { id, label, onClick: vi.fn(), ...extra };
}

function view(over: Partial<AgentUnavailableView> = {}, descriptorOver: Partial<UnavailableDescriptor> = {}): AgentUnavailableView {
    const descriptor: UnavailableDescriptor = {
        kind: "out_of_quota",
        tone: "error",
        sigil: "⏳",
        title: "Out of quota",
        sentence: "The weekly limit is used up until 7 PM (in 2 d), so this agent can't take a turn. Messages sent to it are kept and go out then.",
        resetAtMs: 1_800_000_000_000,
        resetExact: "Monday, 15 December 2025 at 6:00 PM PST",
        codeLine: "usage_limit · seven_day · reset 2025-12-15T02:00:00.000Z",
        detail: "The stored sign-in is used up.",
        primary: "add_account",
        secondaries: ["open_accounts", "upgrade_plan", "copy_details", "details", "dismiss"],
        dismissible: true,
        dismissKey: "out_of_quota:1800000000000",
        ...descriptorOver,
    };
    const actions: UnavailableAction[] = [
        action(descriptor.primary, "Add another account…", { title: "Add another account…" }),
        ...descriptor.secondaries.map((id) => {
            const label =
                id === "dismiss" ? "Dismiss" : id === "details" ? "Details" : id === "copy_details" ? "Copy details" : id === "open_accounts" ? "Open Connectors → Accounts" : "Upgrade plan";
            return action(id, label, id === "dismiss" ? { close: true } : {});
        }),
    ];
    return {
        descriptor,
        actions,
        primary: actions[0],
        held: [],
        waiting: 0,
        expanded: false,
        copyState: "idle",
        startBusy: false,
        onSendNow: vi.fn(),
        onCancelHeld: vi.fn(),
        onDismiss: vi.fn(),
        ...over,
    };
}

describe("AgentUnavailablePanel", () => {
    it("draws the title, the sentence and every action on a wide pane", () => {
        render(() => <AgentUnavailablePanel view={view()} />);
        const panel = document.querySelector(".agent-unavailable-panel") as HTMLElement;
        expect(panel.getAttribute("role")).toBe("status");
        expect(panel.getAttribute("aria-live")).toBe("polite");
        expect(screen.getByText("Out of quota")).toBeTruthy();
        expect(screen.getByText(/weekly limit is used up/)).toBeTruthy();
        expect(screen.getByText("Add another account…")).toBeTruthy();
        expect(screen.getByText("Open Connectors → Accounts")).toBeTruthy();
        expect(screen.getByText("Details")).toBeTruthy();
        expect(document.querySelector(".agent-unavailable-more")).toBeNull();
        expect(document.querySelector(".agent-unavailable-close")).toBeTruthy();
    });

    it("on a narrow pane keeps the primary and puts every secondary behind More", () => {
        visualWidth = 300;
        render(() => <AgentUnavailablePanel view={view()} />);
        expect(screen.queryByText("Open Connectors → Accounts")).toBeNull();
        const more = document.querySelector(".agent-unavailable-more") as HTMLElement;
        expect(more).toBeTruthy();
        fireEvent.click(more);
        expect(showContextMenu).toHaveBeenCalledTimes(1);
        const items = showContextMenu.mock.calls[0][0] as Array<{ label: string }>;
        expect(items.map((i) => i.label)).toEqual([
            "Open Connectors → Accounts",
            "Upgrade plan",
            "Copy details",
            "Details",
        ]);
        // On a narrow pane the dismiss is the close in the title row, not a More item.
        expect(document.querySelector(".agent-unavailable-head .agent-unavailable-close")).toBeTruthy();
    });

    it("shows the waiting chip, expands the held list, and sends or cancels", () => {
        const held = [
            { id: "h-1", text: "u there?", heldAt: 1 },
            { id: "h-2", text: "and this", heldAt: 2 },
        ];
        const v = view({ waiting: 2, held });
        render(() => <AgentUnavailablePanel view={v} />);
        const chip = screen.getByText("2 messages waiting");
        expect(chip.closest("button")?.getAttribute("aria-expanded")).toBe("false");
        expect(screen.queryByText("u there?")).toBeNull();
        fireEvent.click(chip);
        expect(screen.getByText("u there?")).toBeTruthy();
        fireEvent.click(screen.getByText("Send now"));
        expect(v.onSendNow).toHaveBeenCalledTimes(1);
        fireEvent.click(screen.getAllByText("Cancel")[0]);
        expect(v.onCancelHeld).toHaveBeenCalledWith("h-1");
    });

    it("opens Details with the reset, the raw code and what Copy did", () => {
        const v = view({ expanded: true, copyState: "copied" });
        render(() => <AgentUnavailablePanel view={v} />);
        expect(screen.getByText("Monday, 15 December 2025 at 6:00 PM PST")).toBeTruthy();
        expect(screen.getByText("usage_limit · seven_day · reset 2025-12-15T02:00:00.000Z")).toBeTruthy();
        expect(screen.getByText("Copied")).toBeTruthy();
    });

    it("says when a Start was refused", () => {
        const v = view();
        v.descriptor = {
            ...v.descriptor,
            kind: "stopped",
            tone: "neutral",
            title: "Stopped",
            sentence: "This agent is stopped. Its conversation is kept.",
            dismissible: false,
        };
        v.actions = [action("start", "Start")];
        v.primary = v.actions[0];
        v.startRefused = "the agent could not start: no room";
        render(() => <AgentUnavailablePanel view={v} />);
        expect(screen.getByRole("alert").textContent).toContain("no room");
        expect(document.querySelector(".agent-unavailable-close")).toBeNull();
    });

    it("is one card for one state, never two", () => {
        render(() => <AgentUnavailablePanel view={view()} />);
        expect(document.querySelectorAll(".agent-unavailable-panel")).toHaveLength(1);
    });
});
