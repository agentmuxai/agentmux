// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { createSignal } from "solid-js";
import { cleanup, fireEvent, render, screen } from "@solidjs/testing-library";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { AgentUnavailablePanel } from "./AgentUnavailablePanel";
import type { AgentUnavailableView, UnavailableAction, UnavailableDescriptor } from "./agent-unavailable";

vi.mock("@/app/platform/pane-overlay", () => ({ usePaneOverlay: vi.fn(), useHiddenTabMarker: () => () => undefined }));
vi.mock("@/app/util/menu-position", () => ({
    computeMenuPosition: vi.fn(async () => ({ style: { position: "fixed", left: "0px", top: "0px" } })),
}));

let visualWidth = 800;

// The kit Menu places itself on the first frame; run it so a press shows the rows.
let frames: FrameRequestCallback[] = [];
const placed = async (): Promise<void> => {
    const due = frames;
    frames = [];
    for (const cb of due) cb(0);
    await Promise.resolve();
    await Promise.resolve();
};

class TestResizeObserver {
    constructor(private cb: ResizeObserverCallback) {}
    observe(el: Element) {
        this.cb([{ target: el } as ResizeObserverEntry], this as unknown as ResizeObserver);
    }
    unobserve() {}
    disconnect() {}
}
(globalThis as unknown as { ResizeObserver: unknown }).ResizeObserver = TestResizeObserver;

beforeEach(() => {
    visualWidth = 800;
    frames = [];
    vi.stubGlobal("requestAnimationFrame", (cb: FrameRequestCallback) => frames.push(cb));
    vi.stubGlobal("cancelAnimationFrame", () => {});
    Element.prototype.getBoundingClientRect = () =>
        ({ width: visualWidth, height: 100, top: 0, left: 0, bottom: 100, right: visualWidth, x: 0, y: 0, toJSON: () => ({}) }) as DOMRect;
});

afterEach(() => {
    cleanup();
    vi.unstubAllGlobals();
    document.body.innerHTML = "";
});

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
        waiting: 0,
        dismissKey: "out_of_quota:1800000000000",
        ...descriptorOver,
    };
    const actions: UnavailableAction[] = [
        ...(descriptor.primary ? [action(descriptor.primary, "Add another account…", { title: "Add another account…" })] : []),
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

    it("says on a button that only the person can press it", () => {
        const v = view();
        const unlock = action("unlock_keyring", "Unlock", { operatorOnly: "Only the person unlocks the keyring." });
        render(() => <AgentUnavailablePanel view={{ ...v, primary: unlock }} />);
        expect(screen.getByRole("button", { name: "Unlock" }).getAttribute("data-operator-only")).toBe(unlock.operatorOnly);
        expect(screen.getByRole("button", { name: "Details" }).hasAttribute("data-operator-only")).toBe(false);
    });

    it("reads the title and the sentence as one block, with the close at its top right and the actions under it", () => {
        for (const width of [1400, 750, 400, 250]) {
            visualWidth = width;
            const { unmount } = render(() => <AgentUnavailablePanel view={view()} />);
            const lead = document.querySelector(".agent-unavailable-head .agent-unavailable-lead") as HTMLElement;
            expect(lead.querySelector(".agent-unavailable-title")?.textContent).toBe("Out of quota");
            expect(lead.textContent).toMatch(/weekly limit is used up/);
            expect(document.querySelector(".agent-unavailable-head .agent-unavailable-close"), `${width}px`).toBeTruthy();
            expect(document.querySelector(".agent-unavailable-actions .agent-unavailable-close"), `${width}px`).toBeNull();
            const row = document.querySelector(".agent-unavailable-actions") as HTMLElement;
            expect((row.firstElementChild as HTMLElement).textContent, `${width}px`).toContain(view().primary!.label);
            unmount();
        }
    });

    it("on a narrow pane keeps the primary and puts every secondary behind More", async () => {
        visualWidth = 300;
        const v = view();
        render(() => <AgentUnavailablePanel view={v} />);
        expect(screen.queryByText("Open Connectors → Accounts")).toBeNull();
        const more = document.querySelector(".agent-unavailable-more") as HTMLElement;
        expect(more).toBeTruthy();
        expect(more.getAttribute("aria-haspopup")).toBe("menu");
        expect(more.getAttribute("aria-expanded")).toBe("false");
        fireEvent.click(more);
        await placed();
        expect(more.getAttribute("aria-expanded")).toBe("true");
        // The kit Menu's rows, in order: every non-primary secondary, and the dismiss stays the title-row close.
        expect(screen.getByRole("menu")).toBeTruthy();
        expect(screen.getByTestId("unavailable-more-open_accounts").textContent).toContain("Open Connectors → Accounts");
        expect(screen.getByTestId("unavailable-more-upgrade_plan").textContent).toContain("Upgrade plan");
        expect(screen.getByTestId("unavailable-more-copy_details").textContent).toContain("Copy details");
        expect(screen.getByTestId("unavailable-more-details").textContent).toContain("Details");
        expect(screen.queryByTestId("unavailable-more-dismiss")).toBeNull();
        fireEvent.click(screen.getByTestId("unavailable-more-details"));
        expect(v.actions.find((a) => a.id === "details")?.onClick).toHaveBeenCalledTimes(1);
        // On a narrow pane the dismiss is the close in the title row, not a More item.
        expect(document.querySelector(".agent-unavailable-head .agent-unavailable-close")).toBeTruthy();
    });

    it("lays the panel out at the chrome's zoom when it sits in a box drawn at it", () => {
        // A 400 px pane at 150% chrome zoom: the pane's own zoom is 1 and the controls box carries 1.5, so the panel
        // has about 267 px of layout: the narrow row, not the medium one that 400 px would read.
        visualWidth = 400;
        render(() => (
            <div class="agent-view" style={{ zoom: "1", "--agent-pane-zoom": "1" }}>
                <div style={{ zoom: "1.5" }}>
                    <AgentUnavailablePanel view={view()} />
                </div>
            </div>
        ));
        const panel = document.querySelector(".agent-unavailable-panel") as HTMLElement;
        expect(panel.classList.contains("agent-unavailable-panel--narrow")).toBe(true);
    });

    it("hands a More row the button's own position, so a row that opens a picker has an anchor", async () => {
        visualWidth = 300;
        const v = view();
        v.actions.push(action("use_account", "Use an existing account…"));
        v.descriptor = { ...v.descriptor, secondaries: [...v.descriptor.secondaries, "use_account"] };
        render(() => <AgentUnavailablePanel view={v} />);
        fireEvent.click(document.querySelector(".agent-unavailable-more") as HTMLElement);
        await placed();
        fireEvent.click(screen.getByTestId("unavailable-more-use_account"));
        const target = v.actions.find((a) => a.id === "use_account")!;
        expect(target.onClick).toHaveBeenCalledTimes(1);
        const e = (target.onClick as unknown as { mock: { calls: Array<[MouseEvent]> } }).mock.calls[0][0];
        expect(typeof e.clientX).toBe("number");
        expect(typeof e.clientY).toBe("number");
    });

    it("measures the layout width, so pane zoom picks the tier", () => {
        // A 520 px pane at 200% is laid out at 260 px: the narrow row, not the wide one.
        visualWidth = 520;
        render(() => (
            <div class="agent-view" style={{ zoom: "2", "--agent-pane-zoom": "2" }}>
                <AgentUnavailablePanel view={view()} />
            </div>
        ));
        const panel = document.querySelector(".agent-unavailable-panel") as HTMLElement;
        expect(panel.classList.contains("agent-unavailable-panel--narrow")).toBe(true);
        expect(document.querySelector(".agent-unavailable-more")).toBeTruthy();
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

    it("draws no action buttons while a turn runs with held messages, keeping only the waiting list and Cancel", () => {
        const held = [{ id: "h-1", text: "after this turn", heldAt: 1 }];
        const v = view({
            waiting: 1,
            held,
            onSendNow: undefined,
            actions: [],
            primary: undefined,
        });
        v.descriptor = {
            ...v.descriptor,
            kind: "held_waiting",
            tone: "neutral",
            title: "Messages waiting",
            sentence: "This message goes out when the current turn ends.",
            primary: undefined,
            secondaries: [],
            dismissible: false,
        };
        render(() => <AgentUnavailablePanel view={v} />);
        expect(document.querySelector(".agent-unavailable-actions")).toBeNull();
        expect(screen.queryByText("Details")).toBeNull();
        expect(screen.queryByText("Send now")).toBeNull();
        fireEvent.click(screen.getByText("1 message waiting"));
        expect(screen.getByText("after this turn")).toBeTruthy();
        expect(screen.queryByText("Send now")).toBeNull();
        fireEvent.click(screen.getByText("Cancel"));
        expect(v.onCancelHeld).toHaveBeenCalledWith("h-1");

        // When idle, the action row with Send now is drawn as before.
        cleanup();
        const sendNowAction = action("send_now", "Send now");
        const idle = view({
            waiting: 1,
            held,
            actions: [sendNowAction],
            primary: sendNowAction,
        });
        idle.descriptor = {
            ...idle.descriptor,
            kind: "held_waiting",
            tone: "neutral",
            title: "Messages waiting",
            sentence: "These messages were written while the agent couldn't be reached, so they are still waiting to go out. Send them now, or cancel one to take it back.",
            primary: "send_now",
            secondaries: [],
            dismissible: false,
        };
        render(() => <AgentUnavailablePanel view={idle} />);
        expect(document.querySelector(".agent-unavailable-actions")).toBeTruthy();
        expect(screen.getByText("Send now")).toBeTruthy();
    });

    it("updates the primary button reactively when the view swaps one primary action for another", () => {
        const stopClick = vi.fn();
        const retryClick = vi.fn();
        const stopAction = action("stop_retrying", "Stop retrying", { onClick: stopClick });
        const retryAction = action("retry_now", "Retry now", { onClick: retryClick });
        const [current, setCurrent] = createSignal(
            view(
                { actions: [stopAction], primary: stopAction },
                { kind: "api_offline", primary: "stop_retrying", secondaries: [] }
            )
        );
        render(() => <AgentUnavailablePanel view={current()} />);
        fireEvent.click(screen.getByText("Stop retrying"));
        expect(stopClick).toHaveBeenCalledTimes(1);

        setCurrent(
            view(
                { actions: [retryAction], primary: retryAction },
                { kind: "api_offline", primary: "retry_now", secondaries: [] }
            )
        );
        expect(screen.queryByText("Stop retrying")).toBeNull();
        fireEvent.click(screen.getByText("Retry now"));
        expect(retryClick).toHaveBeenCalledTimes(1);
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
        v.refused = "the agent could not start: no room";
        render(() => <AgentUnavailablePanel view={v} />);
        expect(screen.getByRole("alert").textContent).toContain("no room");
        expect(document.querySelector(".agent-unavailable-close")).toBeNull();
    });

    it("takes a Google Cloud project under the sentence: Enter or the button sends it, Cancel and Escape close it", () => {
        const onSubmit = vi.fn();
        const onCancel = vi.fn();
        const v = view();
        v.cloudProject = { open: true, busy: false, onSubmit, onCancel };
        render(() => <AgentUnavailablePanel view={v} />);
        const input = screen.getByTestId("unavailable-cloud-project-input") as HTMLInputElement;
        const use = screen.getByText("Use this project").closest("button")!;
        expect(use.disabled).toBe(true);

        fireEvent.input(input, { target: { value: "proj-12345" } });
        expect(use.disabled).toBe(false);
        fireEvent.click(use);
        expect(onSubmit).toHaveBeenCalledWith("proj-12345");

        fireEvent.keyDown(input, { key: "Enter" });
        expect(onSubmit).toHaveBeenCalledTimes(2);

        fireEvent.keyDown(input, { key: "Escape" });
        fireEvent.click(screen.getByText("Cancel").closest("button")!);
        expect(onCancel).toHaveBeenCalledTimes(2);
    });

    it("draws no project field until it is opened, and none for a state that cannot take one", () => {
        const closed = view();
        closed.cloudProject = { open: false, busy: false, onSubmit: vi.fn(), onCancel: vi.fn() };
        render(() => <AgentUnavailablePanel view={closed} />);
        expect(screen.queryByTestId("unavailable-cloud-project")).toBeNull();
        cleanup();
        render(() => <AgentUnavailablePanel view={view()} />);
        expect(screen.queryByTestId("unavailable-cloud-project")).toBeNull();
    });

    it("holds the field while it saves", () => {
        const v = view();
        v.cloudProject = { open: true, busy: true, onSubmit: vi.fn(), onCancel: vi.fn() };
        render(() => <AgentUnavailablePanel view={v} />);
        expect((screen.getByTestId("unavailable-cloud-project-input") as HTMLInputElement).disabled).toBe(true);
        expect((screen.getByText("Cancel").closest("button") as HTMLButtonElement).disabled).toBe(true);
    });

    it("is one card for one state, never two", () => {
        render(() => <AgentUnavailablePanel view={view()} />);
        expect(document.querySelectorAll(".agent-unavailable-panel")).toHaveLength(1);
    });
});
