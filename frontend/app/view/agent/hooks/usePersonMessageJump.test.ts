// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { createRoot, createSignal } from "solid-js";
import { describe, expect, it, vi } from "vitest";
import { messageJumpControlsFor } from "../message-jump-bridge";
import { usePersonMessageJump } from "./usePersonMessageJump";

const msg = (id: string) => ({ id, type: "user_message", message: id, timestamp: 1 }) as any;

describe("usePersonMessageJump", () => {
    it("marks the newest, and every Up moves to an earlier message that is not already marked", () => {
        const [nodes, setNodes] = createSignal<any[]>([msg("a"), msg("b"), msg("c")]);
        const [following, setFollowing] = createSignal(true);
        const jumpToTop = vi.fn();
        const jumpToBottom = vi.fn();
        let controls: ReturnType<typeof usePersonMessageJump> | undefined;
        const dispose = createRoot((d) => {
            controls = usePersonMessageJump("blk", nodes, following, (id) => jumpToTop(id), jumpToBottom);
            return d;
        });
        expect(messageJumpControlsFor("blk")).toBe(controls);
        expect(controls!.canJump()).toBe(true);
        expect(controls!.markedId()).toBe("c");
        expect(controls!.atOldest()).toBe(false);

        // Already on screen: the first click does not re-target the newest message.
        controls!.previous();
        expect(jumpToTop).toHaveBeenLastCalledWith("b");
        // A second click in the same turn steps again, including when the row is not drawn yet.
        controls!.previous();
        expect(jumpToTop).toHaveBeenLastCalledWith("a");
        expect(controls!.atOldest()).toBe(true);
        jumpToTop.mockClear();
        controls!.previous();
        expect(jumpToTop).not.toHaveBeenCalled();

        controls!.next();
        expect(jumpToTop).toHaveBeenLastCalledWith("b");

        // A newer person message during the jump takes the mark, and the scroll follows it.
        setNodes([msg("a"), msg("b"), msg("c"), msg("d")]);
        expect(controls!.markedId()).toBe("d");
        expect(jumpToTop).toHaveBeenLastCalledWith("d");
        controls!.next();
        expect(jumpToBottom).toHaveBeenCalledWith("message-next");
        expect(controls!.markedId()).toBe("d");

        // Re-engaging follow puts the mark back on the newest, so the next Up leaves it.
        controls!.previous();
        expect(jumpToTop).toHaveBeenLastCalledWith("c");
        setFollowing(false);
        setFollowing(true);
        expect(controls!.markedId()).toBe("d");
        controls!.previous();
        expect(jumpToTop).toHaveBeenLastCalledWith("c");

        // A target that rolls out of the loaded slice marks what remains, then Up leaves it.
        setNodes([msg("d")]);
        expect(controls!.markedId()).toBe("d");
        expect(controls!.atOldest()).toBe(true);
        jumpToTop.mockClear();
        controls!.previous();
        expect(jumpToTop).not.toHaveBeenCalled();

        setNodes([]);
        expect(controls!.canJump()).toBe(false);
        expect(controls!.markedId()).toBeNull();
        jumpToTop.mockClear();
        jumpToBottom.mockClear();
        controls!.previous();
        controls!.next();
        expect(jumpToTop).not.toHaveBeenCalled();
        expect(jumpToBottom).not.toHaveBeenCalled();

        dispose();
        expect(messageJumpControlsFor("blk")).toBeUndefined();
    });
});

describe("usePersonMessageJump past the oldest loaded message", () => {
    const setup = (start: any[], reach: (tries: number, set: (n: any[]) => void, current: any[]) => Promise<any>) => {
        const [nodes, setNodes] = createSignal<any[]>(start);
        const jumpToTop = vi.fn();
        let controls: ReturnType<typeof usePersonMessageJump> | undefined;
        const earlier = { may: () => true, reading: () => false, reach: vi.fn((tries: number) => reach(tries, setNodes, nodes())) };
        const dispose = createRoot((d) => {
            controls = usePersonMessageJump("blk2", nodes, () => true, (id) => jumpToTop(id), vi.fn(), earlier);
            return d;
        });
        const settle = () => new Promise((r) => setTimeout(r, 0));
        return { controls: controls!, jumpToTop, earlier, dispose, settle, setNodes };
    };

    it("keeps loading until an earlier message appears, then lands on it", async () => {
        const answer = { id: "n", type: "markdown", content: "x" };
        const t = setup([msg("c")], async (tries, set, current) => {
            set(tries === 0 ? [answer, ...current] : [msg("a"), msg("b"), ...current]);
            return "loaded";
        });
        expect(t.controls.atOldest()).toBe(false);
        t.controls.previous();
        await t.settle();
        expect(t.earlier.reach).toHaveBeenCalledTimes(2);
        expect(t.jumpToTop).toHaveBeenLastCalledWith("b");
        expect(t.controls.markedId()).toBe("b");
        t.dispose();
    });

    it("says there is no earlier message only after learning it, and again allows Up when the oldest changes", async () => {
        const t = setup([msg("b"), msg("c")], async () => "none");
        t.controls.previous();
        expect(t.jumpToTop).toHaveBeenLastCalledWith("b");
        expect(t.controls.atOldest()).toBe(false);
        t.controls.previous();
        await t.settle();
        expect(t.controls.atOldest()).toBe(true);
        t.controls.previous();
        await t.settle();
        expect(t.earlier.reach).toHaveBeenCalledTimes(1);
        t.setNodes([msg("c")]);
        expect(t.controls.atOldest()).toBe(false);
        t.dispose();
    });

    it("offers Up with no message loaded, and lands on the newest of another conversation", async () => {
        const t = setup([], async (_tries, set) => {
            set([msg("x"), msg("y")]);
            return "replaced";
        });
        expect(t.controls.canJump()).toBe(true);
        t.controls.previous();
        await t.settle();
        expect(t.jumpToTop).toHaveBeenLastCalledWith("y");
        t.dispose();
    });

    it("runs one search at a time and stops where the pane left or the read failed", async () => {
        const t = setup([msg("c")], async () => "failed");
        t.controls.previous();
        t.controls.previous();
        await t.settle();
        expect(t.earlier.reach).toHaveBeenCalledTimes(1);
        expect(t.controls.atOldest()).toBe(false);
        expect(t.jumpToTop).not.toHaveBeenCalled();
        t.dispose();
    });
});

describe("standing on an older message", () => {
    const setup = (ids: string[], follows = true, later?: Parameters<typeof usePersonMessageJump>[7]) => {
        const [nodes, setNodes] = createSignal<any[]>(ids.map(msg));
        const [following, setFollowing] = createSignal(follows);
        const jumpToTop = vi.fn();
        const jumpToBottom = vi.fn();
        const [controls, dispose] = createRoot((d) => [usePersonMessageJump("blk3", nodes, following, jumpToTop, jumpToBottom, undefined, undefined, later), d] as const);
        return { controls, dispose, setNodes, setFollowing, jumpToTop, jumpToBottom };
    };

    it("says of a jump to the newest message that it is the latest, unless more comes after what is loaded", () => {
        const t = setup(["a", "b", "c"]);
        t.controls.previous();
        expect([t.jumpToTop.mock.lastCall, t.controls.nextIsEnd()]).toEqual([["b", false], false]);
        t.controls.next();
        expect([t.jumpToTop.mock.lastCall, t.controls.nextIsEnd()]).toEqual([["c", true], true]);
        t.dispose();

        const [more, setMore] = createSignal(true);
        const h = setup(["a", "b"], true, { take: () => false, stop: () => {}, pages: () => false, more });
        h.controls.previous();
        h.controls.next();
        expect([h.jumpToTop.mock.lastCall, h.controls.nextIsEnd()]).toEqual([["b", false], false]);
        setMore(false);
        expect(h.controls.nextIsEnd()).toBe(true);
        h.dispose();
    });

    it("is over once the list follows again on the newest message, and stays over as the answer to it grows", () => {
        const t = setup(["a", "b", "c"]);
        t.setFollowing(false);
        t.controls.previous();
        t.controls.next();
        expect(t.controls.away()).toBe(true);
        t.setFollowing(true); // the end was in view
        expect(t.controls.away()).toBe(false);
        t.setNodes((list) => [...list, { type: "markdown", id: "answer", content: "…" }]);
        expect([t.controls.away(), t.controls.markedId()]).toEqual([false, "c"]);
        t.dispose();
    });

    it("begins with an Up that lands, not with one that finds nothing, and lasts until Next goes past the newest", () => {
        const t = setup(["a", "b", "c"]);
        expect(t.controls.away()).toBe(false);
        t.controls.previous();
        t.controls.previous();
        t.controls.previous();
        expect([t.controls.away(), t.controls.markedId()]).toEqual([true, "a"]);
        t.controls.next();
        t.controls.next();
        expect([t.controls.away(), t.controls.markedId()]).toEqual([true, "c"]);
        t.controls.next();
        expect(t.controls.away()).toBe(false);
        expect(t.jumpToBottom).toHaveBeenCalledTimes(1);
        t.dispose();

        const one = setup(["a"]);
        one.controls.previous();
        expect(one.controls.away()).toBe(false);
        one.dispose();
    });

    it("ends when the person is back at the latest: by writing, or by scrolling to the end", () => {
        const t = setup(["a", "b", "c"]);
        t.controls.previous();
        t.controls.rest();
        expect([t.controls.away(), t.controls.markedId()]).toEqual([false, "c"]);

        t.setFollowing(false);
        t.controls.previous();
        expect(t.controls.away()).toBe(true);
        t.setFollowing(true);
        expect([t.controls.away(), t.controls.markedId()]).toEqual([false, "c"]);
        t.dispose();
    });

    it("goes on here from Agent History on the same message, and refuses one that is not here", () => {
        const t = setup(["user_aa_L4_0", "user_aa_L9_0"]);
        expect(t.controls.takeOver(msg("user_L7_0"))).toBe(false);
        expect(t.controls.away()).toBe(false);
        expect(t.controls.takeOver(msg("user_L4_0"))).toBe(true);
        expect([t.controls.away(), t.controls.markedId()]).toEqual([true, "user_aa_L4_0"]);
        expect(t.jumpToTop).toHaveBeenLastCalledWith("user_aa_L4_0", false);
        // Not known to be the conversation from its start.
        expect(t.controls.takeOverStart()).toBe(false);
        t.dispose();
    });

    it("goes on from the message it takes over with the presses made meanwhile", () => {
        const t = setup(["user_aa_L4_0", "user_aa_L9_0", "user_aa_L12_0"]);
        expect(t.controls.takeOver(msg("user_L4_0"), 1)).toBe(true);
        expect(t.controls.markedId()).toBe("user_aa_L9_0");
        expect(t.controls.takeOver(msg("user_L4_0"), 9)).toBe(true);
        expect([t.controls.away(), t.jumpToBottom.mock.calls.length]).toEqual([false, 1]);
        t.dispose();
    });

    it("calls the wait for a later message off when the person goes back, writes, or leaves", () => {
        const stop = vi.fn();
        const t = setup(["a", "b", "c"], true, { take: () => false, stop, pages: () => false });
        t.controls.next();
        expect(stop).not.toHaveBeenCalled();
        t.controls.previous();
        t.controls.rest();
        t.controls.leave();
        expect(stop.mock.calls.length).toBeGreaterThanOrEqual(3);
        t.dispose();
    });

    it("lets who knows more messages take the step, and steps itself when they do not", () => {
        const take = vi.fn(() => true);
        const t = setup(["a", "b"], true, { take, stop: () => {}, pages: () => false });
        t.controls.previous();
        t.controls.next();
        expect(take).toHaveBeenLastCalledWith(expect.objectContaining({ id: "a" }), expect.objectContaining({ id: "b" }));
        expect(t.controls.markedId()).toBe("a");
        take.mockReturnValue(false);
        t.controls.next();
        expect(t.controls.markedId()).toBe("b");
        t.dispose();
    });
});
