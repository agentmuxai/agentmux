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
/** What the host says this window's panes still wait for. */
const mediaQuestions = vi.fn(async (): Promise<PaneMediaQuestion[]> => []);
vi.mock("@/util/app-api", () => ({
    getApi: () => ({
        listen: async (name: string, cb: (payload: unknown) => void) => {
            listeners.set(name, cb);
            return () => listeners.delete(name);
        },
        browserPanes: { respondMediaPermission, mediaCaptures, mediaQuestions, revokeMedia },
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
const wants = (requestId: number, blockId: string, requested = VIDEO, expiresInMs = 60_000): PaneMediaQuestion => ({
    requestId,
    blockId,
    origin: "https://meet.example.com/room/1",
    requested,
    expiresInMs,
});
const ask = (requestId: number, blockId: string, requested = VIDEO) =>
    listeners.get("pane-media-permission-request")!(wants(requestId, blockId, requested));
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

describe("a window that wasn't listening yet when its page asked", () => {
    /** The window loads again; the host answers its question about open questions with what `answer` gives. */
    const load = async (answer: () => Promise<PaneMediaQuestion[]>) => {
        cleanup();
        __resetPaneRequests();
        listeners.clear();
        mediaQuestions.mockImplementationOnce(answer);
        render(() => <TwoPanes />);
        await vi.waitFor(() => expect(mediaQuestions).toHaveBeenCalledTimes(2));
    };

    it("shows the question the host still holds, and the answer reaches it", async () => {
        await load(async () => [wants(3, "b")]);
        await vi.waitFor(() => expect(screen.getByTestId("pane-b").textContent).toContain(TITLE));
        fireEvent.click(screen.getByText("Allow"));
        expect(respondMediaPermission).toHaveBeenCalledExactlyOnceWith(3, true);
    });

    it("asks once when the question came both ways, also after it was answered", async () => {
        let give!: (q: PaneMediaQuestion[]) => void;
        await load(() => new Promise((r) => (give = r)));
        ask(3, "a");
        fireEvent.click(screen.getByText("Allow"));
        give([wants(3, "a")]);
        await Promise.resolve();
        await Promise.resolve();
        expect(screen.queryByText(TITLE)).toBeNull();
        expect(respondMediaPermission).toHaveBeenCalledExactlyOnceWith(3, true);
    });

    it("an older question of the same pane doesn't take the place of the one being read", async () => {
        let give!: (q: PaneMediaQuestion[]) => void;
        await load(() => new Promise((r) => (give = r)));
        ask(4, "a", AUDIO);
        give([wants(3, "a"), wants(4, "a", AUDIO)]);
        await vi.waitFor(() => expect(respondMediaPermission).toHaveBeenCalledExactlyOnceWith(3, false));
        expect(screen.queryByText("meet.example.com wants to use your microphone")).not.toBeNull();
        expect(screen.queryByText(TITLE)).toBeNull();
    });

    it("takes the question away when the host's minute is up, not a minute after it was shown", async () => {
        await load(async () => []);
        vi.useFakeTimers();
        listeners.get("pane-media-permission-request")!(wants(3, "a", VIDEO, 20_000));
        vi.advanceTimersByTime(20_000);
        expect(screen.queryByText(TITLE)).toBeNull();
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
const QUESTION = "Stop access to your camera?";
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

    it.each([
        ["camera and microphone", { hasAudio: true, microphone: true }],
        ["screen", { camera: false, screen: true }],
        ["microphone", { hasVideo: false, camera: false, hasAudio: true, microphone: true }],
    ])("names only what is in use: %s", async (devices, over) => {
        say(camera("b", over));
        fireEvent.click(screen.getByText("Stop"));
        expect(await screen.findByText(`Stop access to your ${devices}?`)).toBeTruthy();
    });

    it("a device that starts while the question is open is named in it", async () => {
        say(camera("b"));
        fireEvent.click(screen.getByText("Stop"));
        await screen.findByText(QUESTION);
        say(camera("b", { hasAudio: true, microphone: true }));
        expect(screen.queryByText("Stop access to your camera and microphone?")).not.toBeNull();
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

    describe("when the host doesn't answer", () => {
        type Left = { live: boolean; capturing: boolean };
        /** Stop, with an answer that comes only when `give` is called. */
        const stopUnanswered = async () => {
            let give!: (left: Left) => void;
            revokeMedia.mockImplementationOnce(() => new Promise<Left>((r) => (give = r)));
            fireEvent.click(screen.getByText("Stop"));
            fireEvent.click(await screen.findByText("Stop and reload"));
            return (left: Left) => give(left);
        };

        it("Stop says so and can be used again; the line stays", async () => {
            vi.useFakeTimers({ shouldAdvanceTime: true });
            say(camera("b"));
            await stopUnanswered();
            expect(line()).toContain("Stopping");
            await vi.advanceTimersByTimeAsync(11_000);
            expect(line()).toContain("AgentMux couldn't stop it");
            expect(line()).toContain("is using your camera");
            expect((screen.getByText("Stop").closest("button") as HTMLButtonElement).disabled).toBe(false);
        });

        it("a late answer that it is over takes the line away on the host's word", async () => {
            vi.useFakeTimers({ shouldAdvanceTime: true });
            say(camera("b"));
            const give = await stopUnanswered();
            await vi.advanceTimersByTimeAsync(11_000);
            captures = [];
            give({ live: true, capturing: false });
            await vi.waitFor(() => expect(line()).toBe(""));
        });

        it("the late answer to a first Stop doesn't change what the second one says", async () => {
            vi.useFakeTimers({ shouldAdvanceTime: true });
            say(camera("b"));
            const first = await stopUnanswered();
            await vi.advanceTimersByTimeAsync(11_000);
            await stopUnanswered();
            expect(line()).toContain("Stopping");
            first({ live: false, capturing: true });
            await vi.advanceTimersByTimeAsync(100);
            expect(line()).toContain("Stopping");
            expect(line()).not.toContain("Quit AgentMux");
        });
    });
});
