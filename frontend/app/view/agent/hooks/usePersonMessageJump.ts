// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * One pane's person-message jump cursor (jump-to-message.ts). Up/Down walk the loaded shown
 * document's person messages; a newer person message, a target rolling out of the loaded slice, or
 * a re-engaged follow resets the cursor to no target. Registers the pane's controls for the
 * palette/keyboard commands and returns them for the transcript's jump button.
 */

import type { DocumentNode } from "@/app/agent-model/types";
import { createEffect, createMemo, on, onCleanup, type Accessor } from "solid-js";
import { initialJumpState, personMessages, stepJump, syncJumpState } from "../../../agent-model/jump-to-message";
import { registerMessageJumpControls, type MessageJumpControls } from "../message-jump-bridge";

export function usePersonMessageJump(
    blockId: string,
    nodes: Accessor<readonly DocumentNode[]>,
    following: Accessor<boolean>,
    jumpToTop: (nodeId: string) => void,
    jumpToBottom: (reason: string) => void
): MessageJumpControls {
    const messages = createMemo(() => personMessages(nodes()));
    let state = initialJumpState();
    createEffect(
        on(messages, (list) => {
            state = syncJumpState(state, list);
        })
    );
    createEffect(
        on(
            following,
            (atBottom, wasAtBottom) => {
                if (atBottom && wasAtBottom === false) state = { ...state, cursor: null };
            },
            { defer: true }
        )
    );
    const step = (direction: "previous" | "next"): void => {
        const next = stepJump(state, messages(), direction);
        state = next.state;
        if (next.target) jumpToTop(next.target);
        else if (next.bottom) jumpToBottom("message-next");
    };
    const controls: MessageJumpControls = {
        previous: () => step("previous"),
        next: () => step("next"),
        canJump: () => messages().length > 0,
    };
    onCleanup(registerMessageJumpControls(blockId, controls));
    return controls;
}
