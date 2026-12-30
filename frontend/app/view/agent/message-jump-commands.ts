// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The two person-message jump commands in the command palette, acting on the focused agent pane's
 * registered jump controls (message-jump-bridge.ts). Registered once by registerAgentViewCommands.
 */

import { t } from "@/app/i18n/i18n";
import { getFocusedBlockId } from "@/app/store/block-component-registry";
import { commandRegistry } from "@/app/store/command-registry";
import { keyCommands, type KeyHandler } from "@/app/store/keymodel-dispatch";
import { keysBlockOf } from "@/app/store/tab-kept-in-front";
import { messageJumpControlsFor, type MessageJumpControls } from "./message-jump-bridge";

/** The jump the keys and the palette act on: the focused pane's active tab, or the conversation while its History opens. */
function controls(): MessageJumpControls | undefined {
    const blockId = getFocusedBlockId();
    return blockId ? messageJumpControlsFor(keysBlockOf(blockId)) : undefined;
}

const canJump = (): boolean => controls()?.canJump() ?? false;

/** A key handler that consumes the press whether or not there is a target, so Alt+Up/Down never falls through to page scroll. */
function bindKey(id: string, run: () => void): () => void {
    const handler: KeyHandler = () => {
        run();
        return true;
    };
    keyCommands.set(id, handler);
    return () => {
        if (keyCommands.get(id) === handler) keyCommands.delete(id);
    };
}

export function registerMessageJumpCommands(): () => void {
    const offs = [
        commandRegistry.register({
            id: "agent:message:previous",
            get label() {
                return t("agentViewCommands.previousMessage");
            },
            category: "Agent",
            icon: "arrow-up",
            keywords: "jump last message previous earlier question scroll transcript",
            when: canJump,
            execute: () => controls()?.previous(),
        }),
        commandRegistry.register({
            id: "agent:message:next",
            get label() {
                return t("agentViewCommands.nextMessage");
            },
            category: "Agent",
            icon: "arrow-down",
            keywords: "jump next message forward later scroll transcript bottom",
            when: canJump,
            execute: () => controls()?.next(),
        }),
        bindKey("agent:message:previous", () => controls()?.previous()),
        bindKey("agent:message:next", () => controls()?.next()),
    ];
    return () => offs.forEach((off) => off());
}
