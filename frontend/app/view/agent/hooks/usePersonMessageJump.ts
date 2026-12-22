// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * One pane's person-message jump cursor (jump-to-message.ts). The newest message starts marked.
 * Up steps to the message before the mark and never re-selects it; Down walks forward, and from
 * the newest goes to the bottom while the mark stays. A newer person message during a jump, a
 * target that rolls out of the loaded slice, or a re-engaged follow puts the mark on the newest.
 * Registers the pane's controls for the palette and keyboard and returns them for the jump button.
 */

import type { DocumentNode } from "@/app/agent-model/types";
import { createEffect, createMemo, createSignal, on, onCleanup, type Accessor } from "solid-js";
import { initialJumpState, personMessages, stepJump, syncJumpState, type JumpState } from "../../../agent-model/jump-to-message";
import { registerMessageJumpControls, type MessageJumpControls } from "../message-jump-bridge";

export function usePersonMessageJump(
    blockId: string,
    nodes: Accessor<readonly DocumentNode[]>,
    following: Accessor<boolean>,
    jumpToTop: (nodeId: string) => void,
    jumpToBottom: (reason: string) => void
): MessageJumpControls {
    const messages = createMemo(() => personMessages(nodes()));
    const [markedId, setMarkedId] = createSignal<string | null>(null);
    let state = initialJumpState();
    let moving = false;
    const hold = (next: JumpState): void => {
        state = next.cursor === null ? syncJumpState(next, messages()) : next;
        setMarkedId(state.cursor);
    };
    createEffect(
        on(messages, (list) => {
            const before = state.cursor;
            state = syncJumpState(state, list);
            setMarkedId(state.cursor);
            // A newer person message during a jump becomes the mark, and the scroll follows it.
            if (moving && state.cursor && state.cursor !== before) jumpToTop(state.cursor);
        })
    );
    createEffect(
        on(
            following,
            (atBottom, wasAtBottom) => {
                if (atBottom && wasAtBottom === false) {
                    moving = false;
                    hold({ ...state, cursor: null });
                }
            },
            { defer: true }
        )
    );
    const step = (direction: "previous" | "next"): void => {
        const next = stepJump(state, messages(), direction);
        hold(next.state);
        if (next.target) {
            moving = true;
            jumpToTop(next.target);
        } else if (next.bottom) {
            moving = false;
            jumpToBottom("message-next");
        }
    };
    const controls: MessageJumpControls = {
        previous: () => step("previous"),
        next: () => step("next"),
        canJump: () => messages().length > 0,
        atOldest: () => {
            const list = messages();
            const id = markedId();
            return list.length > 0 && id !== null && list[0].id === id;
        },
        markedId,
    };
    onCleanup(registerMessageJumpControls(blockId, controls));
    return controls;
}
