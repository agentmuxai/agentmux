// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * What a restart into a staged release says while it waits: who it waits for,
 * in words a person can act on, and what "Restart anyway" would cut short.
 * srv waits for agents in the middle of a turn, for Editor files with unsaved changes, for a locked keyring (Linux) and,
 * for a person's press, for a command still running in a terminal
 * (`crates/srv-core/src/backend/update/restart.rs`), and says so for each one.
 */

import { appLocale, t } from "@/app/i18n/i18n";
import type { WaitingOn } from "@/types/rpc/WaitingOn";

/**
 * What a restart that is decided says once the launcher has been asked. No dialog of ours opens at this step and
 * nothing here can cancel it; only a `.deb` or `.rpm` install still has the system's own permission prompt for the
 * install (`crates/launcher/src/upgrade_restart.rs`), which refusing turns into a restart that did not happen.
 * `passwordAsked` is that install kind, from srv's `install` (never guessed from the platform).
 */
export function restartingLine(version: string | undefined, passwordAsked: boolean): string {
    const into = version ? `Restarting into v${version}…` : "Restarting…";
    return passwordAsked ? `${into} Your system may ask for your password to install it; refusing cancels the restart.` : into;
}

/** Agents are named one by one up to this many; more are counted. */
const NAMED_AT_MOST = 3;

interface UpdateWait {
    /** Who the restart waits for, a sentence each. */
    lines: string[];
    /** What going ahead now cuts short. */
    interrupts: string;
    /** Set when files must be saved first: going ahead now loses their changes. */
    unsaved?: true;
    /** Set when a command still runs in a terminal: going ahead now stops it. */
    terminal?: true;
    /** Set when the keyring is locked: going ahead now brings AgentMux back unable to open what is in it. */
    keyring?: true;
}

/** "Vmer", "Vmer and Deke", "Vmer, Deke and Posa". */
function listed(names: string[]): string {
    return names.length < 2 ? names.join("") : `${names.slice(0, -1).join(", ")} and ${names[names.length - 1]}`;
}

/** What holds a turn up, when its request is being tried again. */
function heldUpBy(why: string): string {
    return why === "network_retry" ? "a network error" : "an API error";
}

/** A turn that waits only on its own end (a Claude-style turn, or an ACP harness's one with its seconds left). */
const isRetry = (w: WaitingOn): boolean => w.why === "network_retry" || w.why === "api_retry";

/**
 * An ACP harness's turn cannot be asked to pause, so the restart cancels it once its grace is up: the line says so, with
 * the seconds left, rather than waiting for it as for a turn that will end.
 */
function acpLine(w: WaitingOn): string {
    const left = w.cancel_in_s ?? 0;
    return left > 0
        ? `Waiting for ${w.agent}, an ACP harness that can't be asked to pause. Its turn is cancelled in ${left} s unless it ends first.`
        : `${w.agent}, an ACP harness that can't be asked to pause, is being asked to end its turn.`;
}

/** One thing going ahead cuts short: a sentence when it is the only one, a phrase when a sentence names several. */
interface Loss {
    alone: string;
    phrase: string;
}

interface Wait extends Omit<UpdateWait, "interrupts"> {
    losses: Loss[];
}

/** "a, b, and c", as the app's language joins a list. */
const inList = (items: string[]): string => new Intl.ListFormat(appLocale(), { type: "conjunction" }).format(items);

/**
 * The wait for `waitingOn` (srv's list), or for `count` agents when srv gave no
 * list. Null when there is nobody to wait for: that is not a wait, and nothing
 * may say "waiting for 0 agents".
 */
export function updateWait(waitingOn: readonly WaitingOn[] | undefined, count: number): UpdateWait | null {
    const wait = waitFor(waitingOn ?? [], count);
    if (!wait) return null;
    const { losses, ...rest } = wait;
    const interrupts = losses.length === 1 ? losses[0].alone : t("restartPopover.anyway", { losses: inList(losses.map((l) => l.phrase)) });
    return { ...rest, interrupts };
}

function waitFor(on: readonly WaitingOn[], count: number): Wait | null {
    const unsaved = on.find((w) => w.why === "unsaved_files");
    if (unsaved) {
        const others = waitFor(on.filter((w) => w !== unsaved), 0);
        // No number: srv couldn't read it.
        const files = unsaved.files === undefined ? t("restartPopover.unsavedUnknown") : t("restartPopover.unsaved", { count: unsaved.files });
        const loss = { alone: t("restartPopover.losesUnsaved"), phrase: t("restartPopover.loss.unsaved") };
        return {
            lines: [files, ...(others?.lines ?? [])],
            losses: [loss, ...(others?.losses ?? [])],
            unsaved: true,
            // A command or the keyring waits beside the files: what going ahead costs is still to be named.
            ...(others?.terminal ? { terminal: true as const } : {}),
            ...(others?.keyring ? { keyring: true as const } : {}),
        };
    }
    const keyring = on.find((w) => w.why === "keyring_locked");
    if (keyring) {
        const others = waitFor(on.filter((w) => w !== keyring), 0);
        const loss = { alone: t("restartPopover.leavesKeyring"), phrase: t("restartPopover.loss.keyring") };
        return {
            lines: [t("restartPopover.keyringWait"), ...(others?.lines ?? [])],
            losses: [loss, ...(others?.losses ?? [])],
            keyring: true,
            ...(others?.terminal ? { terminal: true as const } : {}),
        };
    }
    const command = on.find((w) => w.why === "terminal_work");
    if (command) {
        const agents = waitFor(on.filter((w) => w !== command), 0);
        const loss = { alone: t("restartPopover.stopsTerminals"), phrase: t("restartPopover.loss.terminals") };
        return {
            lines: [t("restartPopover.terminalWait"), ...(agents?.lines ?? [])],
            losses: [loss, ...(agents?.losses ?? [])],
            terminal: true,
        };
    }
    const n = on.length || count;
    if (!(n > 0)) return null;
    const retrying = on.filter(isRetry);
    const acp = on.filter((w) => w.why === "acp_turn");
    if (on.length === 0 || on.length > NAMED_AT_MOST || on.some((w) => !w.agent)) {
        const lines = [n === 1 ? "Waiting for 1 agent to finish its turn." : `Waiting for ${n} agents to finish their turn.`];
        if (acp.length > 0) {
            lines.push(
                acp.length === 1
                    ? "One is an ACP harness that can't be asked to pause; its turn is cancelled after a short wait."
                    : `${acp.length} are ACP harnesses that can't be asked to pause; their turns are cancelled after a short wait.`,
            );
        }
        if (retrying.length > 0) {
            lines.push(
                n === 1
                    ? "It is retrying after an error."
                    : `${retrying.length} of them ${retrying.length === 1 ? "is" : "are"} retrying after an error.`,
            );
        }
        const alone = n === 1 ? "Restart anyway interrupts its turn." : "Restart anyway interrupts their turns.";
        return { lines, losses: [{ alone, phrase: t("restartPopover.loss.turns", { count: n }) }] };
    }
    const working = on.filter((w) => w.why === "turn").map((w) => w.agent);
    const lines: string[] = [];
    if (working.length > 0) {
        lines.push(`Waiting for ${listed(working)} to finish ${working.length === 1 ? "its turn" : "their turn"}.`);
    }
    for (const w of retrying) lines.push(`Waiting for ${w.agent}, which is retrying after ${heldUpBy(w.why)}.`);
    for (const w of acp) lines.push(acpLine(w));
    const names = on.map((w) => w.agent);
    const phrase = t("restartPopover.loss.agents", { names: inList(names) });
    return { lines, losses: [{ alone: `Restart anyway interrupts ${listed(names)}.`, phrase }] };
}
