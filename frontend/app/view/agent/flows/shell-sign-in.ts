// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * A container agent whose harness signs in inside its container (Claude: `claude auth login`) never takes this
 * computer's login. The pane's "Sign in" and `/login` run the container's from the pane (`container-sign-in.ts`); "Sign
 * in with terminal" opens the agent's Shell drawer, whose shell runs in the container, and types the command there.
 *
 * Nothing here sends a message. One the server refused is kept there and runs once the container is signed in
 * (`subprocess/unsent.rs`); one the pane refused comes back to the box (`failure/useKeptSendReturn.ts`), so the
 * notice speaks of that without promising either.
 *
 * The command is typed only at an empty shell prompt. A sign-in already waiting for its code, or any other program,
 * shows no prompt, so nothing is typed into it. The check looks at the shape of the last line on screen and keeps
 * nothing: AgentMux never reads or types the sign-in itself.
 */

import { dispatch as dispatchPane, snapshot as paneSnapshot } from "@/app/store/agent-pane-state-store";
import { getBlockMetaKeyAtom } from "@/app/store/global";
import { t } from "@/app/i18n/i18n";
import { isContainerAgentMode } from "@/util/runtime-kind";
import type { ProviderDefinition } from "../providers";
import { providerHasAccounts } from "../providers/add-another-account";

/** What the drawer's screen shows: an empty shell prompt, nothing yet, or anything else. */
export type ShellScreen = "prompt" | "blank" | "busy";

/** The pane's mounted Shell drawer. */
export interface ShellDrawerTarget {
    screen(): ShellScreen;
    /** Types `text` into the drawer's shell; false when it can't take it (no shell, or the agent is using it). */
    type(text: string): boolean;
}

const drawers = new Map<string, ShellDrawerTarget>();

export function registerShellDrawer(blockId: string, target: ShellDrawerTarget): () => void {
    drawers.set(blockId, target);
    return () => {
        if (drawers.get(blockId) === target) drawers.delete(blockId);
    };
}

/** The part of an xterm terminal the screen check reads. */
export interface ScreenSource {
    buffer: {
        active: {
            baseY: number;
            cursorY: number;
            getLine(y: number): { translateToString(trimRight?: boolean): string } | undefined;
        };
    };
}

// `user@host:/folder$` with nothing after it: the container image's bash prompt.
const EMPTY_PROMPT = /^[^\s@]+@[^\s:]+:[^$#]*[$#]$/;

export function shellScreen(terminal: ScreenSource | undefined): ShellScreen {
    if (!terminal) return "blank";
    const buf = terminal.buffer.active;
    for (let y = buf.baseY + buf.cursorY; y >= 0; y--) {
        // A prompt bash printed keeps its trailing space in the row.
        const line = (buf.getLine(y)?.translateToString(true) ?? "").trimEnd();
        // The pane writes its own `[system]` lines into this terminal, below a prompt that is still waiting.
        if (line === "" || line.startsWith("[system] ")) continue;
        return EMPTY_PROMPT.test(line) ? "prompt" : "busy";
    }
    return "blank";
}

/** The command that signs this pane's agent in from its Shell drawer; undefined for every other pane. Also undefined
 *  for a container agent with no account yet (`noAccount`: its launch stopped at "sign in"): it has no container to
 *  sign in, and the pane's own sign-in is what links it an account. */
export function shellSignInCommand(blockId: string, provider: ProviderDefinition | undefined, noAccount: boolean): string | undefined {
    if (!provider?.containerShellSignIn || noAccount) return undefined;
    const mode = getBlockMetaKeyAtom(blockId, "agentMode")();
    return isContainerAgentMode(mode) ? provider.containerShellSignIn : undefined;
}

/** A container agent whose harness signs in only on this computer: a login here never reaches its container. */
export function hostSignInCannotReach(blockId: string, provider: ProviderDefinition | undefined, noAccount: boolean): boolean {
    if (!provider || noAccount || provider.signInInContainer || !providerHasAccounts(provider.id)) return false;
    return isContainerAgentMode(getBlockMetaKeyAtom(blockId, "agentMode")());
}

const POLL_MS = 200;
/** A new drawer's shell takes a while to print its first prompt. */
const BLANK_POLLS = 75;
/** A screen showing something else this long has a program on it. */
const BUSY_POLLS = 15;

const sleep = (ms: number) => new Promise<void>((resolve) => setTimeout(resolve, ms));

// One sign-in per pane at a time: two presses would type the command twice.
const typing = new Set<string>();

/** Types `command` once the drawer sits at an empty prompt; false when it never does. */
async function typeAtPrompt(blockId: string, command: string): Promise<boolean> {
    let ready = 0;
    let busy = 0;
    for (let polls = 0; polls < BLANK_POLLS && busy < BUSY_POLLS; polls++) {
        const drawer = drawers.get(blockId);
        const screen = drawer?.screen() ?? "blank";
        busy = screen === "busy" ? busy + 1 : 0;
        ready = screen === "prompt" ? ready + 1 : 0;
        // Twice in a row, so a screen still being drawn isn't taken for a prompt.
        if (drawer && ready >= 2 && drawer.type(`${command}\r`)) {
            // Held until the shell shows it, so a second press finds the screen taken.
            for (let i = 0; i < 20 && drawer.screen() === "prompt"; i++) await sleep(POLL_MS);
            return true;
        }
        await sleep(POLL_MS);
    }
    return false;
}

/** Open the pane's Shell drawer and start the sign-in there, saying what happened in the pane's notice. */
export async function signInInShell(blockId: string, command: string, notify: (notice: string) => void): Promise<void> {
    if (paneSnapshot(blockId)) dispatchPane(blockId, { type: "DetailsExpand" }, "user");
    if (typing.has(blockId)) return;
    typing.add(blockId);
    try {
        notify(t("shellSignIn.opening"));
        const typed = await typeAtPrompt(blockId, command);
        notify(typed ? t("shellSignIn.started") : t("shellSignIn.notTyped", { command }));
    } finally {
        typing.delete(blockId);
    }
}
