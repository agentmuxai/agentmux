// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * What reaches an agent pane's person-message jump from outside its view: the command palette and
 * the two keyboard commands (agent-view-commands.ts). The pane registers its jump controls, and
 * the commands read them by the focused pane's block id.
 */

import { createSignal, type Accessor } from "solid-js";
import type { DocumentNode } from "@/app/agent-model/types";
import type { JumpPhase } from "./hooks/walk-back";

export interface MessageJumpControls {
    /** Jump to the person message before the one marked. */
    previous: () => void;
    /** Jump to the next person message, or to the bottom after the newest. */
    next: () => void;
    /** Jump to the newest loaded message (before a transcript line, when given), or look further back when there is none. */
    newest: (beforeLine?: number) => void;
    /** Whether there is a person message to go to: loaded, or possibly earlier. */
    canJump: () => boolean;
    /** The marked message is the person's first, here and in history, so another previous step would not move. */
    atOldest: () => boolean;
    /** The person stands on an older message: a jump took them there, and they have not been back at the latest since. */
    away: Accessor<boolean>;
    /** They stand on the latest message, so another next step goes to the very end. */
    nextIsEnd: Accessor<boolean>;
    /** They are back at the latest message: the mark goes to the newest. */
    rest: () => void;
    /** Land on this loaded message. */
    landOn: (id: string) => void;
    /** Go on here from Agent History: land on `message`, when it is one of the messages here, and `further` messages on. */
    takeOver: (message: DocumentNode, further?: number) => boolean;
    /** The same for the conversation's first message, when it is held here from its start. */
    takeOverStart: (further?: number) => boolean;
    /** The message with the yellow border: the current jump target. */
    markedId: Accessor<string | null>;
    /** What the last Up is doing when it could not land at once: waiting for earlier messages, failed, or at the end. */
    phase: Accessor<JumpPhase>;
    /** The person moved on: a waiting Up no longer lands, and nothing is said about it. */
    leave: () => void;
}

const [registry, setRegistry] = createSignal<Record<string, MessageJumpControls>>({});

export function registerMessageJumpControls(blockId: string, controls: MessageJumpControls): () => void {
    setRegistry((prev) => ({ ...prev, [blockId]: controls }));
    return () =>
        setRegistry((prev) => {
            if (prev[blockId] !== controls) return prev;
            const { [blockId]: _gone, ...rest } = prev;
            return rest;
        });
}

export const messageJumpControlsFor = (blockId: string): MessageJumpControls | undefined => registry()[blockId];
