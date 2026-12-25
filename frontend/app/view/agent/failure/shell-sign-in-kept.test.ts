// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// A sign-in from a container agent's Shell drawer, with a message the pane refused and kept: it is not sent by
// itself. It comes back to the box once the sign-in row goes, and the notice says what to do then.

import type { PaneFailure, TurnPhase } from "@/app/store/agent-pane-state/types";
import { createRoot } from "solid-js";
import { createStore } from "solid-js/store";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { registerShellDrawer, signInInShell, type ShellScreen } from "../flows/shell-sign-in";
import { getComposerDraft, setComposerDraft } from "../reload-persistence";
import { forgetRefusedSend, refusedSendOf, rememberRefusedSend } from "./refused-send";
import { useKeptSendReturn } from "./useKeptSendReturn";

const BLOCK = "shell-kept";
const COMMAND = "claude auth login";
const signInRow = { data: { code: "auth", title: "t", detail: "", retryable: true }, at: 1 } as PaneFailure;

describe("signing in from the Shell drawer with a message kept", () => {
    let typed: string[];
    let notices: string[];
    let unregister: () => void;

    beforeEach(() => {
        vi.useFakeTimers();
        typed = [];
        notices = [];
        let screen: ShellScreen = "prompt";
        unregister = registerShellDrawer(BLOCK, {
            screen: () => screen,
            type: (text) => {
                typed.push(text);
                screen = "busy";
                return true;
            },
        });
    });
    afterEach(() => {
        unregister();
        vi.useRealTimers();
        forgetRefusedSend(BLOCK);
        setComposerDraft(BLOCK, "");
    });

    const signIn = async () => {
        const press = signInInShell(BLOCK, COMMAND, (n) => notices.push(n));
        await vi.advanceTimersByTimeAsync(5_000);
        await press;
    };

    it("gives the message back once when the row goes, sends nothing, and says to press Enter", async () => {
        rememberRefusedSend(BLOCK, { text: "are you there", attachments: [] });
        const [state, setState] = createStore<{ failure: PaneFailure | null; turnPhase: TurnPhase }>({
            failure: signInRow,
            turnPhase: { kind: "Idle" },
        });
        const dispose = createRoot((dispose) => {
            useKeptSendReturn({ blockId: BLOCK, loginWaiting: () => false, paneModel: { state } as never });
            return dispose;
        });

        await signIn();
        expect(notices.at(-1)).toContain("If your message comes back to the box afterwards, press Enter to send it.");
        expect(getComposerDraft(BLOCK) ?? "").toBe("");

        setState("failure", null);
        await vi.advanceTimersByTimeAsync(3_000);
        expect(getComposerDraft(BLOCK)).toBe("are you there");
        expect(refusedSendOf(BLOCK)).toBeUndefined();
        // The drawer got the sign-in command and nothing else.
        expect(typed).toEqual([`${COMMAND}\r`]);
        dispose();
    });
});
