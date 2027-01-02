// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The start screen speaks for the person: no agent may reach it, and what the person typed or pressed is never
 * dropped without a word.
 */

import { cleanup, fireEvent, render, screen, waitFor } from "@solidjs/testing-library";
import { afterEach, describe, expect, it, vi } from "vitest";

const hub = vi.hoisted(() => ({
    ask: vi.fn<(who: unknown, words: string) => Promise<boolean>>(),
    notify: vi.fn(),
    noForeman: false,
    panes: [] as string[],
    screenOn: true,
    row: undefined as { provider: string; detail: string } | undefined,
}));

vi.mock("@/app/store/block-layout-actions", () => ({ createBlock: async () => "b" }));
vi.mock("@/app/store/first-start-state", () => ({ firstStartOffered: () => false, firstStartUnspoken: () => "" }));
vi.mock("@/app/store/flash-notifications", () => ({ pushNotification: hub.notify }));
vi.mock("@/app/store/global", () => ({
    atoms: { activeTabId: () => "tab" },
    getApi: () => ({}),
    MOS: { getObjectValue: () => ({ blockids: hub.panes }), makeORef: () => "" },
}));
vi.mock("@/app/store/empty-tab-setting", () => ({ EMPTY_TAB_SETTING: "window:emptytabstart", emptyTabStartOn: () => hub.screenOn }));
vi.mock("@/app/store/rpc-api", () => ({ RpcApi: {} }));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));
vi.mock("./empty-tab", () => ({
    askForeman: hub.ask,
    chooseAi: async () => {},
    foreman: () => (hub.noForeman ? null : { agent_id: "f", name: "Foreman" }),
    goToForeman: async () => undefined,
    loadForeman: async () => {},
    openWidget: async () => {},
    runtimeOf: () => hub.row,
    signInForeman: async () => {},
}));
vi.mock("./PickUp", () => ({ PickUp: () => <button data-testid="row">Nora</button> }));

import { catchTyping, setDraft } from "@/app/store/tab-draft";

import { EmptyTabStart } from "./EmptyTabStart";

const mount = () => render(() => <EmptyTabStart tabId="tab" identity={<div />} />);
const box = () => screen.getByTestId("empty-tab-box") as HTMLInputElement;
const send = () => fireEvent.submit(box().closest("form")!);

afterEach(() => {
    cleanup();
    vi.clearAllMocks();
    setDraft("tab", "");
    hub.noForeman = false;
    hub.panes = [];
    hub.screenOn = true;
    hub.row = undefined;
});

describe("the start screen", () => {
    it("is the person's alone: the box, the offers, the rows and the links are inside the mark", () => {
        mount();
        const parts = [box(), screen.getByTestId("row"), ...screen.getAllByRole("button")];
        expect(parts.length).toBeGreaterThan(5);
        for (const part of parts) expect(part.closest("[data-operator-only]")).not.toBeNull();
        // Their own control, not a prompt: with it mounted, agents' commands in the panes still run.
        expect(box().closest("[data-operator-only]")!.hasAttribute("data-operator-item")).toBe(true);
    });

    it("gives the keys back at once when there is no box to type into", () => {
        hub.noForeman = true;
        const typing = catchTyping(() => false);
        mount();
        const key = new KeyboardEvent("keydown", { key: " ", cancelable: true });
        window.dispatchEvent(key);
        expect(key.defaultPrevented).toBe(false);
        typing.end();
    });

    it("keeps words typed while the sent ones were on their way", async () => {
        let taken = (_ok: boolean) => {};
        hub.ask.mockReturnValue(new Promise((resolve) => (taken = resolve)));
        mount();
        fireEvent.input(box(), { target: { value: "first" } });
        send();
        fireEvent.input(box(), { target: { value: "first, and more" } });
        taken(true);
        await Promise.resolve();
        await waitFor(() => expect(box().value).toBe("first, and more"));
    });

    it("says so when the words were not taken and the box is gone by then", async () => {
        let taken = (_ok: boolean) => {};
        hub.ask.mockReturnValue(new Promise((resolve) => (taken = resolve)));
        const { unmount } = mount();
        fireEvent.input(box(), { target: { value: "make a list" } });
        send();
        unmount();
        taken(false);
        await waitFor(() => expect(hub.notify).toHaveBeenCalledWith(expect.objectContaining({ message: "make a list" })));
    });

    it("says the typed words are kept when an offer pressed beside them opens the foreman here", () => {
        hub.ask.mockReturnValue(new Promise(() => {}));
        const { unmount } = mount();
        fireEvent.input(box(), { target: { value: "half a plan" } });
        fireEvent.click(screen.getByRole("button", { name: "What did I miss?" }));
        hub.panes = ["foreman-pane"];
        unmount();
        expect(hub.notify).toHaveBeenCalledWith(expect.objectContaining({ message: "half a plan" }));
    });

    it("says so too when the screen is switched off, and not for words that are on their way", () => {
        hub.ask.mockReturnValue(new Promise(() => {}));
        const first = mount();
        fireEvent.input(box(), { target: { value: "half a plan" } });
        hub.screenOn = false;
        first.unmount();
        expect(hub.notify).toHaveBeenCalledWith(expect.objectContaining({ message: "half a plan" }));

        hub.notify.mockClear();
        hub.screenOn = true;
        const second = mount();
        send();
        hub.panes = ["foreman-pane"];
        second.unmount();
        expect(hub.notify).not.toHaveBeenCalled();
    });

    it("takes the caret, but not from a tab's name being typed when the last pane closes by itself", async () => {
        const name = document.body.appendChild(document.createElement("input"));
        const settled = () => new Promise((r) => setTimeout(r, 0));
        name.focus();
        const first = mount();
        await settled();
        expect(document.activeElement).toBe(name);
        first.unmount();

        // A tab the person just asked for takes it from there too.
        const typing = catchTyping(() => false);
        mount();
        await settled();
        expect(document.activeElement).toBe(box());
        typing.end();
        name.remove();
    });

    it("tells a screen reader, with the box and as it changes, why Enter does nothing", () => {
        hub.row = { provider: "claude", detail: "usage_limit" };
        mount();
        const why = document.getElementById(box().getAttribute("aria-describedby") ?? "");
        expect(why?.textContent).toContain("Your Claude limit is used up.");
        expect(why?.getAttribute("role")).toBe("status");
    });
});
