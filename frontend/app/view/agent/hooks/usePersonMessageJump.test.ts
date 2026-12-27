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
            controls = usePersonMessageJump("blk", nodes, following, jumpToTop, jumpToBottom);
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
            controls = usePersonMessageJump("blk2", nodes, () => true, jumpToTop, vi.fn(), earlier);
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
