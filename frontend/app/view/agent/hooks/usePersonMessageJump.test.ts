// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { createRoot, createSignal } from "solid-js";
import { describe, expect, it, vi } from "vitest";
import { messageJumpControlsFor } from "../message-jump-bridge";
import { usePersonMessageJump } from "./usePersonMessageJump";

const msg = (id: string) => ({ id, type: "user_message", message: id, timestamp: 1 }) as any;

describe("usePersonMessageJump", () => {
    it("registers the pane's controls, walks messages top/bottom, and resets on new messages and follow", () => {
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

        controls!.previous();
        expect(jumpToTop).toHaveBeenLastCalledWith("c");
        controls!.previous();
        expect(jumpToTop).toHaveBeenLastCalledWith("b");

        // A new person message resets the cursor: Down from no target goes to the bottom.
        setNodes([msg("a"), msg("b"), msg("c"), msg("d")]);
        controls!.next();
        expect(jumpToBottom).toHaveBeenCalledWith("message-next");

        // Detach via an Up jump, then re-engaging follow resets the cursor so Up starts at the newest again.
        controls!.previous();
        expect(jumpToTop).toHaveBeenLastCalledWith("d");
        setFollowing(false);
        setFollowing(true);
        controls!.previous();
        expect(jumpToTop).toHaveBeenLastCalledWith("d");

        // A target that rolls out of the loaded slice resets too.
        controls!.previous();
        expect(jumpToTop).toHaveBeenLastCalledWith("c");
        setNodes([msg("d")]);
        controls!.previous();
        expect(jumpToTop).toHaveBeenLastCalledWith("d");

        setNodes([]);
        expect(controls!.canJump()).toBe(false);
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
