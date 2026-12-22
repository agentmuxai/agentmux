// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * One pane's person-message jump cursor (jump-to-message.ts). The newest message starts marked.
 * Up steps to the message before the mark and never re-selects it; Down walks forward, and from
 * the newest goes to the bottom while the mark stays. A newer person message during a jump, a
 * target that rolls out of the loaded slice, or a re-engaged follow puts the mark on the newest.
 * Past the oldest loaded message, Up asks `earlier` for more (an older page, or Agent History) until
 * it finds a message or learns there is none; only then does the button say so.
 * Registers the pane's controls for the palette and keyboard and returns them for the jump button.
 */

import type { DocumentNode } from "@/app/agent-model/types";
import { createEffect, createMemo, createSignal, on, onCleanup, type Accessor } from "solid-js";
import { initialJumpState, personMessages, stepJump, syncJumpState, transcriptLineOf, type JumpState } from "../../../agent-model/jump-to-message";
import { registerMessageJumpControls, type MessageJumpControls } from "../message-jump-bridge";

/**
 * What one attempt to reach further back did: the document grew ("loaded") or now shows another
 * conversation ("replaced"), it was opened somewhere else ("left"), there is nothing earlier ("none"),
 * or it could not be read just now ("failed").
 */
export type Reach = "loaded" | "replaced" | "left" | "none" | "failed";

/** The messages before the loaded ones. */
export interface EarlierMessages {
    /** There may be a message from the person before the loaded ones. */
    may: Accessor<boolean>;
    /** One step further back. `tries` counts the steps of this press that found no message. */
    reach: (tries: number) => Promise<Reach>;
}

/** A press stops looking after this many steps that found nothing; the next press goes on. */
const MAX_REACHES = 200;

/**
 * The search backwards one press starts: asks `earlier` step by step until a message appears before the
 * oldest one, and lands on it. Says when there is nothing left to ask. One search runs at a time, and
 * one that outlives the pane does nothing.
 */
function createWalkBack(
    earlier: EarlierMessages | undefined,
    messages: Accessor<readonly { id: string }[]>,
    land: (id: string) => void,
    onNone: () => void
): () => Promise<void> {
    let walking = false;
    let disposed = false;
    onCleanup(() => {
        disposed = true;
    });
    return async () => {
        if (walking || !earlier) return;
        walking = true;
        try {
            for (let tries = 0; tries < MAX_REACHES && !disposed; tries++) {
                const oldest = messages()[0]?.id ?? null;
                const result = await earlier.reach(tries);
                if (disposed || result === "left" || result === "failed") return;
                if (result === "none") return onNone();
                const list = messages();
                const index = result === "replaced" || oldest === null ? list.length : list.findIndex((m) => m.id === oldest);
                if (index > 0) return land(list[index - 1].id);
            }
        } finally {
            walking = false;
        }
    };
}

export function usePersonMessageJump(
    blockId: string,
    nodes: Accessor<readonly DocumentNode[]>,
    following: Accessor<boolean>,
    jumpToTop: (nodeId: string) => void,
    jumpToBottom: (reason: string) => void,
    earlier?: EarlierMessages
): MessageJumpControls {
    const messages = createMemo(() => personMessages(nodes()));
    const [markedId, setMarkedId] = createSignal<string | null>(null);
    let state = initialJumpState();
    let moving = false;
    const [exhausted, setExhausted] = createSignal(false);
    const mayReach = (): boolean => !!earlier && !exhausted() && earlier.may();
    // A new oldest message (turns rolled off, another conversation) may have something before it again.
    createEffect(
        on(
            createMemo(() => messages()[0]?.id ?? null),
            () => setExhausted(false),
            { defer: true }
        )
    );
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
    const land = (id: string): void => {
        const list = messages();
        hold({ cursor: id, newest: list[list.length - 1]?.id ?? null });
        moving = true;
        jumpToTop(id);
    };
    const walkBack = createWalkBack(earlier, messages, land, () => setExhausted(true));
    const step = (direction: "previous" | "next"): void => {
        const list = messages();
        if (direction === "previous") {
            const marked = syncJumpState(state, list).cursor;
            if (list.length === 0 || marked === list[0].id) {
                if (mayReach()) void walkBack();
                return;
            }
        }
        const next = stepJump(state, list, direction);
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
        newest: (beforeLine) => {
            const list = messages();
            const before = beforeLine === undefined ? list : list.filter((m) => (transcriptLineOf(m.id) ?? -1) < beforeLine);
            if (before.length > 0) land(before[before.length - 1].id);
            else if (mayReach()) void walkBack();
        },
        canJump: () => messages().length > 0 || mayReach(),
        atOldest: () => {
            const list = messages();
            const id = markedId();
            return !mayReach() && list.length > 0 && id !== null && list[0].id === id;
        },
        markedId,
    };
    onCleanup(registerMessageJumpControls(blockId, controls));
    return controls;
}
