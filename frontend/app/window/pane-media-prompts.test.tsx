// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The browser pane's camera/microphone questions are pane modals (docs/specs/SPEC_PANE_MODALS_NOT_WINDOW_MODALS_2026_11_02.md
 * row 7): the permission prompt and "Stop camera and microphone access?" cover only the pane they are about, and
 * every way out of the permission prompt answers the host (deny unless the person pressed Allow).
 */

import { cleanup, fireEvent, render, screen } from "@solidjs/testing-library";
import { createSignal } from "solid-js";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { ModalLayer } from "@/app/element/ModalLayer";
import { __resetPaneRequests } from "@/app/store/pane-requests";
import { PaneRequestModals } from "@/app/view/agent/pane-requests/PaneRequestDock";
import { revealBlock } from "@/app/util/reveal-block";
import { PaneMediaCaptureIndicator } from "./pane-media-capture-indicator";
import { PaneMediaPermissionPrompt } from "./pane-media-permission-prompt";

const startWaitingForYou = vi.hoisted(() => vi.fn());
vi.mock("@/app/notification/waiting-for-you", () => ({ startWaitingForYou, endWaitingForYou: () => {} }));
vi.mock("@/app/util/reveal-block", () => ({ revealBlock: vi.fn(async () => ({})) }));
const panes = new Map<string, ReturnType<typeof createSignal<object | undefined>>>();
const pane = (id: string) => {
    if (!panes.has(id)) panes.set(id, createSignal<object | undefined>({ oid: id }));
    return panes.get(id)!;
};
vi.mock("@/app/store/global", () => ({
    MOS: { getMuxObjectAtom: (key: string) => pane(key.replace("block:", ""))[0] },
}));

const listeners = new Map<string, (payload: unknown) => void>();
const respondMediaPermission = vi.fn(async () => {});
const revokeMedia = vi.fn(async (_blockId: string) => ({ live: true, capturing: true }));
/** What the host says this window's panes capture. */
let captures: PaneMediaCapture[] = [];
const mediaCaptures = vi.fn(async () => captures);
vi.mock("@/util/app-api", () => ({
    getApi: () => ({
        listen: async (name: string, cb: (payload: unknown) => void) => {
            listeners.set(name, cb);
            return () => listeners.delete(name);
        },
        browserPanes: { respondMediaPermission, mediaCaptures, revokeMedia },
    }),
}));

function TwoPanes() {
    return (
        <>
            <PaneMediaPermissionPrompt />
            <PaneMediaCaptureIndicator />
            {["a", "b"].map((id) => (
                <div data-testid={`pane-${id}`}>
                    <ModalLayer scope="pane" fill>
                        <PaneRequestModals blockId={id} />
                        <button data-testid={`btn-${id}`}>content {id}</button>
                    </ModalLayer>
                </div>
            ))}
        </>
    );
}

const VIDEO = 1 << 1;
const AUDIO = 1 << 0;
const ask = (requestId: number, blockId: string, requested = VIDEO) =>
    listeners.get("pane-media-permission-request")!({ requestId, blockId, origin: "https://meet.example.com/room/1", requested });
const TITLE = "meet.example.com wants to use your camera";

beforeEach(async () => {
    render(() => <TwoPanes />);
    await vi.waitFor(() => expect(listeners.size).toBe(2));
});

afterEach(() => {
    cleanup();
    __resetPaneRequests();
    panes.clear();
    listeners.clear();
    captures = [];
    vi.clearAllMocks();
    vi.useRealTimers();
});

describe("media permission prompt", () => {
    it("waits on the person as a Browser ask that says what the page wants", async () => {
        ask(1, "a", VIDEO | AUDIO);
        await vi.waitFor(() => expect(startWaitingForYou).toHaveBeenCalledTimes(1));
        expect(startWaitingForYou.mock.calls[0][0]).toBe("a");
        expect(startWaitingForYou.mock.calls[0][3]).toEqual({ what: "asks to use your camera and microphone", kind: "browser" });
    });

    it("is drawn over the pane that asked, not the window or its sibling", () => {
        ask(7, "a");
        const dialog = screen.getByText(TITLE);
        expect(screen.getByTestId("pane-a").contains(dialog)).toBe(true);
        expect(screen.getByTestId("pane-b").querySelector(".modal-root")).toBeNull();
        expect(screen.getByTestId("btn-b").hasAttribute("inert")).toBe(false);
    });

    it("Allow answers yes, once, and takes the question away", () => {
        ask(7, "a", VIDEO | AUDIO);
        expect(screen.queryByText("meet.example.com wants to use your camera and microphone")).not.toBeNull();
        fireEvent.click(screen.getByText("Allow"));
        expect(respondMediaPermission).toHaveBeenCalledExactlyOnceWith(7, true);
        expect(screen.queryByText(/wants to use your/)).toBeNull();
    });

    it("Don't allow and Escape both deny", () => {
        ask(1, "a");
        fireEvent.click(screen.getByText("Don't allow"));
        expect(respondMediaPermission).toHaveBeenLastCalledWith(1, false);
        ask(2, "a");
        fireEvent.keyDown(document.querySelector(".modal-panel")!, { key: "Escape" });
        expect(respondMediaPermission).toHaveBeenLastCalledWith(2, false);
        expect(respondMediaPermission).toHaveBeenCalledTimes(2);
        expect(screen.queryByText(/wants to use your/)).toBeNull();
    });

    it("a second request from the same pane denies the first and shows only the second", () => {
        ask(1, "a");
        ask(2, "a", AUDIO);
        expect(respondMediaPermission).toHaveBeenCalledExactlyOnceWith(1, false);
        expect(screen.queryByText(TITLE)).toBeNull();
        expect(screen.queryByText("meet.example.com wants to use your microphone")).not.toBeNull();
    });

    it("two panes can each be asked at once", () => {
        ask(1, "a");
        ask(2, "b");
        expect(screen.getByTestId("pane-a").textContent).toContain(TITLE);
        expect(screen.getByTestId("pane-b").textContent).toContain(TITLE);
        expect(respondMediaPermission).not.toHaveBeenCalled();
    });

    it("closing the pane with the question open denies", async () => {
        ask(5, "a");
        pane("a")[1](undefined);
        await vi.waitFor(() => expect(respondMediaPermission).toHaveBeenCalledExactlyOnceWith(5, false));
    });

    it("an unanswered question goes away when the host's own minute is up", () => {
        vi.useFakeTimers();
        ask(5, "a");
        vi.advanceTimersByTime(60_000);
        expect(screen.queryByText(TITLE)).toBeNull();
        expect(respondMediaPermission).toHaveBeenCalledExactlyOnceWith(5, false);
    });
});

const camera = (blockId: string, over: Partial<PaneMediaCapture> = {}): PaneMediaCapture => ({
    blockId,
    hasVideo: true,
    hasAudio: false,
    camera: true,
    screen: false,
    microphone: false,
    systemAudio: false,
    origin: "https://meet.example.com",
    ...over,
});
const OFF = { hasVideo: false, camera: false, origin: "" };
/** The host's word on a pane, which it also gives to a window that asks. */
const say = (c: PaneMediaCapture) => {
    captures = captures.filter((x) => x.blockId !== c.blockId);
    if (c.hasVideo || c.hasAudio) captures.push(c);
    listeners.get("pane-media-capture-changed")!(c);
};
const QUESTION = "Stop camera and microphone access?";
const line = () => screen.queryByRole("status")?.textContent ?? "";

describe("the capture line", () => {
    it("names the site and what it uses", () => {
        say(camera("a", { hasAudio: true, microphone: true }));
        expect(line()).toContain("meet.example.com is using your camera and microphone");
    });

    it("does not call a shared screen a camera, nor its sound a microphone", () => {
        say(camera("a", { hasAudio: true, camera: false, screen: true, systemAudio: true }));
        expect(line()).toContain("meet.example.com is using your screen and computer's sound");
    });

    it("goes when the host says it is over", () => {
        say(camera("a"));
        say(camera("a", OFF));
        expect(line()).toBe("");
    });

    it("is there in a window that loads while a pane captures", async () => {
        cleanup();
        listeners.clear();
        captures = [camera("a")];
        render(() => <TwoPanes />);
        await vi.waitFor(() => expect(line()).toContain("is using your camera"));
    });

    it("goes when its pane is gone, once the host has nothing of it, though no word came", async () => {
        say(camera("a"));
        captures = [];
        pane("a")[1](undefined);
        await vi.waitFor(() => expect(line()).toBe(""));
    });

    it("stays when its pane is gone and the host still sees the capture", async () => {
        say(camera("a"));
        pane("a")[1](undefined);
        await vi.waitFor(() => expect(mediaCaptures).toHaveBeenCalledTimes(2));
        expect(line()).toContain("is using your camera");
    });
});

describe("Stop camera and microphone access", () => {
    it("asks inside the pane that is capturing, and a second click doesn't stack another", async () => {
        say(camera("b"));
        fireEvent.click(screen.getByText("Stop"));
        fireEvent.click(screen.getByText("Stop"));
        await vi.waitFor(() => expect(screen.getByTestId("pane-b").textContent).toContain(QUESTION));
        expect(screen.getByTestId("pane-a").querySelector(".modal-root")).toBeNull();
        expect(document.querySelectorAll(".modal-panel")).toHaveLength(1);
        expect(revokeMedia).not.toHaveBeenCalled();
    });

    it("Stop and reload revokes that pane's grant; Cancel does nothing and can be asked again", async () => {
        say(camera("b"));
        fireEvent.click(screen.getByText("Stop"));
        fireEvent.click(await screen.findByText("Cancel"));
        expect(revokeMedia).not.toHaveBeenCalled();
        fireEvent.click(screen.getByText("Stop"));
        fireEvent.click(await screen.findByText("Stop and reload"));
        expect(revokeMedia).toHaveBeenCalledExactlyOnceWith("b");
        expect(screen.queryByText(QUESTION)).toBeNull();
        expect(line()).toContain("Stopping");
        say(camera("b", OFF));
        expect(line()).toBe("");
    });

    it("with the pane gone it asks nothing and stops at once; the line goes on the host's word", async () => {
        say(camera("b"));
        pane("b")[1](undefined);
        revokeMedia.mockImplementationOnce(async () => {
            captures = [];
            return { live: false, capturing: false };
        });
        fireEvent.click(screen.getByText("Stop"));
        await vi.waitFor(() => expect(line()).toBe(""));
        expect(revokeMedia).toHaveBeenCalledExactlyOnceWith("b");
        expect(screen.queryByText(QUESTION)).toBeNull();
    });

    it("with the pane gone and something of it left, the line stays and says so", async () => {
        say(camera("b"));
        pane("b")[1](undefined);
        revokeMedia.mockResolvedValueOnce({ live: false, capturing: true });
        fireEvent.click(screen.getByText("Stop"));
        await vi.waitFor(() => expect(line()).toContain("Quit AgentMux to end it"));
        expect(line()).toContain("is using your camera");
    });

    it.each(["mismatch", "stuck", "unplaced", "error"])("a pane that is there but can't be shown (%s) isn't reloaded without a yes", async (reason) => {
        vi.mocked(revealBlock).mockResolvedValueOnce({ ok: false, reason } as never);
        say(camera("b"));
        fireEvent.click(screen.getByText("Stop"));
        await vi.waitFor(() => expect(line()).toContain("Closing the pane also stops it"));
        expect(revokeMedia).not.toHaveBeenCalled();
        // The question may be on screen after all, and still works.
        fireEvent.click(screen.getByText("Stop and reload"));
        await vi.waitFor(() => expect(revokeMedia).toHaveBeenCalledExactlyOnceWith("b"));
        expect(line()).not.toContain("Closing the pane also stops it");
    });

    it("Stop again, with the question open in another tab, shows its pane again and asks once", async () => {
        say(camera("b"));
        fireEvent.click(screen.getByText("Stop"));
        await screen.findByText(QUESTION);
        const before = vi.mocked(revealBlock).mock.calls.length;
        fireEvent.click(screen.getByText("Stop"));
        expect(vi.mocked(revealBlock).mock.calls.length).toBe(before + 1);
        expect(screen.getAllByText(QUESTION)).toHaveLength(1);
        fireEvent.click(screen.getByText("Cancel"));
        expect(revokeMedia).not.toHaveBeenCalled();
    });

    it.each(["not-found", "gone"])("a pane that isn't there (%s) is stopped without the question", async (reason) => {
        vi.mocked(revealBlock).mockResolvedValueOnce({ ok: false, reason } as never);
        say(camera("b"));
        fireEvent.click(screen.getByText("Stop"));
        await vi.waitFor(() => expect(revokeMedia).toHaveBeenCalledExactlyOnceWith("b"));
        expect(screen.queryByText(QUESTION)).toBeNull();
    });

    it("a stop that fails says so, keeps the line, and can be tried again", async () => {
        revokeMedia.mockRejectedValueOnce(new Error("no host"));
        say(camera("b"));
        fireEvent.click(screen.getByText("Stop"));
        fireEvent.click(await screen.findByText("Stop and reload"));
        await vi.waitFor(() => expect(line()).toContain("AgentMux couldn't stop it"));
        expect(line()).toContain("is using your camera");
        expect(screen.getByText("Stop")).toBeTruthy();
    });

    it("a page that goes on capturing after its reload is not called stopped", async () => {
        say(camera("b"));
        fireEvent.click(screen.getByText("Stop"));
        const yes = await screen.findByText("Stop and reload");
        vi.useFakeTimers();
        fireEvent.click(yes);
        await vi.advanceTimersByTimeAsync(6_000);
        expect(line()).toContain("Close the pane to end it");
    });
});
