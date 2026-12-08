// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { cleanup, fireEvent, render, screen } from "@solidjs/testing-library";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const tabs = vi.hoisted(() => new Map<string, unknown>());
const rpc = vi.hoisted(() => ({ TmuxWindowCommand: vi.fn() }));

vi.mock("../store/mos", () => ({
    getObjectValue: (oref: string) => tabs.get(oref),
    makeORef: (otype: string, id: string) => `${otype}:${id}`,
}));
vi.mock("@/app/store/rpc-api", () => ({ RpcApi: rpc }));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));
vi.mock("@/app/motion/solid", () => ({ useMotion: () => ({ enter: () => {} }) }));
vi.mock("@/app/element/anchored-popover", () => ({
    AnchoredPopover: (props: { children: unknown }) => <div class="popover">{props.children as never}</div>,
}));

import { TmuxClosePanel, tmuxWindowOf } from "./tmux-close-panel";

const noop = () => {};
const MIRRORED = {
    name: "build",
    meta: { "tmux:session": "work", "tmux:window": "@2", "tmux:conn": "local" },
};

beforeEach(() => {
    vi.clearAllMocks();
    tabs.clear();
    tabs.set("tab:t1", MIRRORED);
    tabs.set("tab:t2", { name: "plain", meta: {} });
    rpc.TmuxWindowCommand.mockResolvedValue({ sent: true });
});
afterEach(cleanup);

describe("closing a tab mirrored from tmux", () => {
    it("knows a mirrored tab by its session and window, and an ordinary tab by neither", () => {
        expect(tmuxWindowOf("t1")).toEqual({ connection: "local", session: "work", window: "@2", name: "build" });
        expect(tmuxWindowOf("t2")).toBeNull();
        expect(tmuxWindowOf("gone")).toBeNull();
    });

    it("asks in a panel with Hide, Kill and Cancel, and says what each does", () => {
        const { container } = render(() => <TmuxClosePanel tabId="t1" onDone={() => {}} onUnmirrored={noop} />);
        expect(container.querySelector(".ui-confirm-panel__title")?.textContent).toBe('Close "build"?');
        expect(container.querySelector(".ui-confirm-panel__body")?.textContent).toContain("tmux session work");
        const buttons = [...container.querySelectorAll("button")].map((b) => b.textContent);
        expect(buttons).toEqual(["Cancel", "Hide tab", "Kill window"]);
    });

    it("hides the tab and leaves the window running", async () => {
        const done = vi.fn();
        render(() => <TmuxClosePanel tabId="t1" onDone={done} onUnmirrored={noop} />);
        fireEvent.click(screen.getByRole("button", { name: "Hide tab" }));
        await Promise.resolve();
        expect(done).toHaveBeenCalledOnce();
        expect(rpc.TmuxWindowCommand).toHaveBeenCalledWith(expect.anything(), {
            connection: "local",
            session: "work",
            window: "@2",
            action: "hide",
        });
    });

    it("kills the window only on Kill window, and Cancel does nothing", async () => {
        const done = vi.fn();
        render(() => <TmuxClosePanel tabId="t1" onDone={done} onUnmirrored={noop} />);
        fireEvent.click(screen.getByRole("button", { name: "Cancel" }));
        expect(done).toHaveBeenCalledOnce();
        expect(rpc.TmuxWindowCommand).not.toHaveBeenCalled();
        fireEvent.click(screen.getByRole("button", { name: "Kill window" }));
        await Promise.resolve();
        await Promise.resolve();
        expect(rpc.TmuxWindowCommand).toHaveBeenCalledWith(expect.anything(), expect.objectContaining({ action: "kill" }));
    });

    it("closes the tab as any tab closes when no mirror holds it, instead of doing nothing", async () => {
        rpc.TmuxWindowCommand.mockResolvedValue({ sent: false });
        const unmirrored = vi.fn();
        render(() => <TmuxClosePanel tabId="t1" onDone={() => {}} onUnmirrored={unmirrored} />);
        fireEvent.click(screen.getByRole("button", { name: "Kill window" }));
        for (let i = 0; i < 5; i++) await Promise.resolve();
        expect(unmirrored).toHaveBeenCalledWith("t1");
    });

    it("draws nothing for an ordinary tab or when no tab is being closed", () => {
        const none = render(() => <TmuxClosePanel tabId={null} onDone={() => {}} onUnmirrored={noop} />);
        expect(none.container.querySelector(".popover")).toBeNull();
        cleanup();
        const plain = render(() => <TmuxClosePanel tabId="t2" onDone={() => {}} onUnmirrored={noop} />);
        expect(plain.container.querySelector(".popover")).toBeNull();
    });
});
