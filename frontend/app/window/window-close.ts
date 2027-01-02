// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Closing a window keeps it in the open workspace as a closed window
// (SPEC_WORKSPACES_2026_10_23.md §5); in-app closes warn first when an agent
// is mid-turn. Pane code must not import this: the palette loads it on use.

import { t } from "@/app/i18n/i18n";
import { modalsModel, openModal } from "@/app/store/modalmodel";
import { ObjectService, WindowService, type WindowAgent } from "@/app/store/services";
import { workspaceName } from "@/app/store/user-workspace";
import { settingsAtom } from "@/store/config-signals";
import { atoms, getApi, openWindowEntriesAtom, pushNotification } from "@/store/global";
import { makeORef } from "@/app/store/mos";
import { UNSAVED_FILES_META } from "@/app/view/editor/editor-unsaved-publish";
import { RpcApi } from "@/store/rpc-api";
import { TabRpcClient } from "@/store/rpc-util";
import { keepsRunningSetting } from "@/app/view/agent/shutdown/keeps-running-text";
import { settleHeldForClose } from "@/app/view/agent/hooks/held-on-leaving";
import { WindowCloseConfirm } from "./window-close-confirm";
import { confirmClosingUnsaved, unsavedBlocks } from "@/app/view/editor/editor-unsaved";
import { revealForQuestion } from "@/app/view/editor/editor-unsaved-reveal";
import { forgetUnsavedTextForClose } from "@/app/view/editor/editor-unsaved-text";
import { confirmFloatingUnsaved, forgetFloatingUnsaved } from "./floating-unsaved";

/** The setting: warn before closing a window while an agent in it is
 *  mid-turn. Unset is on. */
const CONFIRM_CLOSE_WORKING = "window:confirmcloseworking";

/** Whether closing this window warns first, given its agents. Never when
 *  none of them has a turn running. */
export function warnsBeforeClosing(
    agents: WindowAgent[],
    settings: Record<string, unknown> | null | undefined
): boolean {
    return agents.some((a) => a.working) && settings?.[CONFIRM_CLOSE_WORKING] !== false;
}

/** Whether closing a window leaves its agents running: they keep running without it
 *  (`agents:always_available`, on unless the setting says off), except when it is the last window and AgentMux
 *  ends with it (`staysRunning` false). Then there is nothing to warn about. */
export function closeKeepsAgentsRunning(
    settings: Record<string, unknown> | null | undefined,
    openWindows: number,
    staysRunning = false
): boolean {
    return (openWindows > 1 || staysRunning) && keepsRunningSetting(settings?.["agents:always_available"]);
}

/** What the warning's "Don't ask again" writes. */
export const DONT_ASK_AGAIN = { [CONFIRM_CLOSE_WORKING]: false } as const;

/** "Alpha, Beta and 3 more". */
export function namesLine(names: string[], max = 4): string {
    if (names.length <= max) {
        if (names.length <= 1) return names[0] ?? "";
        return t("windowClose.names", { names: names.slice(0, -1).join(", "), last: names[names.length - 1] });
    }
    return t("blockStats.andMore", { names: names.slice(0, max).join(", "), count: names.length - max });
}

/** "Korp and Loap are working" */
export function workingLine(agents: WindowAgent[]): string {
    const working = agents.filter((a) => a.working).map((a) => a.name);
    return t("windowClose.working", { names: namesLine(working), count: working.length });
}

/** The close warning: who is working, how many agents stop, and where the
 *  window goes. `lastWindow`: no other window is open. Closing it quits, and it
 *  opens again at the next launch, unless AgentMux `staysRunning`: then the next
 *  window opened brings it back. */
export function closeWarningText(
    agents: WindowAgent[],
    workspace: string,
    lastWindow: boolean,
    staysRunning = false
): { title: string; description: string } {
    let description = lastWindow ? "windowClose.stopsQuit" : "windowClose.stops";
    if (lastWindow && staysRunning) description = "windowClose.stopsStays";
    return {
        title: t("windowClose.title", { working: workingLine(agents) }),
        description: t(description, { count: agents.length, workspace }),
    };
}

/** Removing an open window while an agent in it is working. `keepsRunning`: its agents outlive it. `pane`: it is
 *  a floating pane, and is called one. `name`: what the question calls it when it is not the window asked in,
 *  which "this window" would be taken for. */
export function removeWarningText(
    agents: WindowAgent[],
    workspace: string,
    keepsRunning = false,
    pane = false,
    name?: string
): { title: string; description: string } {
    let title = pane ? "windowClose.removePaneTitle" : "windowClose.removeTitle";
    if (name) title = "windowClose.removeNamedTitle";
    let description = keepsRunning ? "windowClose.removeKeeps" : "windowClose.removeStops";
    // A closed window's words for agents that live on fit a pane: they name no window.
    if (pane) description = keepsRunning ? "windowClose.removeClosedKeeps" : "windowClose.removePaneStops";
    return {
        title: t(title, { working: workingLine(agents), workspace, name: name ?? "" }),
        description: t(description, { count: agents.length }),
    };
}

async function agentsIn(windowId: string): Promise<WindowAgent[]> {
    try {
        return (await WindowService.WindowAgents(windowId)) ?? [];
    } catch (e) {
        console.warn("[window-close] couldn't list the window's agents", e);
        return [];
    }
}

function notifyError(title: string, err: unknown): void {
    pushNotification({
        icon: "triangle-exclamation",
        title,
        message: err instanceof Error ? err.message : String(err),
        timestamp: new Date().toISOString(),
        type: "error",
        expiration: Date.now() + 15000,
    });
}

/** Whether AgentMux goes on with no window, by the host's own word (the launcher's decision, not the setting): its
 *  floating panes then stay, with their text. */
function runsWithNoWindow(): boolean {
    return (getApi().getAboutModalDetails() as { keepsRunning?: boolean } | undefined)?.keepsRunning === true;
}

/** Set while the agents are being asked for, before a confirmation opens. */
let asking = false;

/** The window's agents, unless a close is already being asked about. */
async function agentsUnlessAsking(windowId: string): Promise<WindowAgent[] | null> {
    const open = modalsModel.isModalOpen(WindowCloseConfirm);
    if (asking || open) return null;
    asking = true;
    try {
        return await agentsIn(windowId);
    } finally {
        asking = false;
    }
}

const currentWorkspaceName = (): string => workspaceName(atoms.client());

/** Close this page's own window, nothing left to ask: messages its panes still hold are sent or boxed first, and what
 *  the person discarded is not stored again as it goes. */
async function leave(close: () => Promise<unknown>): Promise<void> {
    const settings = settingsAtom() as Record<string, unknown> | null;
    const unbox = await settleHeldForClose(
        closeKeepsAgentsRunning(settings, openWindowEntriesAtom().length, runsWithNoWindow())
    );
    const stays = forgetUnsavedTextForClose();
    try {
        await close();
    } catch (e) {
        stays();
        await unbox();
        throw e;
    }
}

/** A close of a floating pane's window that came from the OS: asked about what it holds unsaved, then closed by its
 *  `label`. Nothing quits and the agents in it are not this close's question. */
export async function requestCloseFloatingWindow(label: string): Promise<void> {
    if (!(await confirmClosingUnsaved(unsavedBlocks(), revealForQuestion))) return;
    const stays = forgetUnsavedTextForClose();
    try {
        await getApi().closeWindowByLabel(label);
    } catch (e) {
        stays();
        throw e;
    }
}

/** Close this window, as the close button, ☰ → Exit and the palette do.
 *  Warns first when an agent in it is mid-turn. */
export async function requestCloseWindow(): Promise<void> {
    // Unsaved Editor text is asked about first, in the Editor that holds it.
    if (!(await confirmClosingUnsaved(unsavedBlocks(), revealForQuestion))) return;
    // The floating panes go when the last window's close quits AgentMux: each with unsaved text is asked too.
    const wouldQuit = () => openWindowEntriesAtom().length <= 1 && !runsWithNoWindow();
    const quits = wouldQuit();
    if (quits && !(await confirmFloatingUnsaved(unsavedIn))) return;
    const windowId = atoms.muxWindow()?.oid;
    const agents = windowId ? await agentsUnlessAsking(windowId) : [];
    if (!agents) return;
    const close = async (): Promise<void> => {
        // Asked above and still the last window: the floating panes forget what was discarded before they are taken down.
        const storeAgain = quits && wouldQuit() ? await forgetFloatingUnsaved(unsavedIn) : undefined;
        try {
            await getApi().closeWindow();
        } catch (e) {
            await storeAgain?.();
            throw e;
        }
    };
    const settings = settingsAtom() as Record<string, unknown>;
    const staysRunning = runsWithNoWindow();
    if (closeKeepsAgentsRunning(settings, openWindowEntriesAtom().length, staysRunning) || !warnsBeforeClosing(agents, settings)) {
        await leave(close);
        return;
    }
    openModal(WindowCloseConfirm, {
        ...closeWarningText(agents, currentWorkspaceName(), openWindowEntriesAtom().length <= 1, staysRunning),
        onConfirm: (dontAskAgain: boolean) => {
            if (dontAskAgain) {
                RpcApi.SetConfigCommand(TabRpcClient, DONT_ASK_AGAIN as any).catch(console.error);
            }
            leave(close).catch(console.error);
        },
    });
}

/** How long another window's record may take to read before the person is asked without it. */
const UNSAVED_READ_MS = 1000;

/** How many files window `windowId` last said it holds unsaved, or null when that can't be told. */
export async function unsavedIn(windowId: string): Promise<number | null> {
    let timer: ReturnType<typeof setTimeout> | undefined;
    const tooLong = new Promise<null>((resolve) => (timer = setTimeout(() => resolve(null), UNSAVED_READ_MS)));
    const read = async (): Promise<number | null> => {
        try {
            const win = await ObjectService.GetObject(makeORef("window", windowId));
            const count = (win?.meta as Record<string, unknown> | undefined)?.[UNSAVED_FILES_META];
            return typeof count === "number" ? count : null;
        } catch (e) {
            console.warn("[window-close] couldn't read the window's unsaved count", e);
            return null;
        }
    };
    try {
        return await Promise.race([read(), tooLong]);
    } finally {
        clearTimeout(timer);
    }
}

/** The question before removing a window whose unsaved text would go with it (`unsaved` null: it couldn't be
 *  told). `working`: what the agents in it then do, when one is mid-turn. */
function unsavedWarningText(
    name: string,
    unsaved: number | null,
    working: string | null
): { title: string; description: string } {
    const workspace = currentWorkspaceName();
    const lost = t(unsaved === null ? "windowClose.unsavedMaybeLost" : "windowClose.unsavedLost");
    return {
        title:
            unsaved === null
                ? t("windowClose.unsavedUnknownTitle", { name, workspace })
                : t("windowClose.unsavedTitle", { name, workspace, count: unsaved }),
        description: `${lost} ${working ?? t("windowClose.removeDeletes")}`,
    };
}

/** What the status bar panel asks before it removes a window with agents or unsaved text at stake. */
export interface RemoveQuestion {
    title: string;
    description: string;
    /** What the yes button says, when it isn't "Remove window". */
    confirmLabel?: string;
    /** Runs when the person says yes. */
    remove: () => Promise<void>;
}

/** The status bar panel's delete for an open window: asks first when an agent
 *  in it is mid-turn, then closes it with its contents deleted (srv
 *  `DiscardWorkspaceOnClose`). `onRemoving` runs once the contents are deleted,
 *  just before the window closes: the point the window is certain to go.
 *  A window the host has not yet said the id of (`windowId` null: its panel row
 *  has no opacity slider yet) has nothing of it in srv to delete or ask about,
 *  so it is closed by its label; the row's trash never does nothing.
 *  `onFailed` runs if the window then does not close (after `onRemoving`, which
 *  the caller undoes there): also on the path where an agent is working and the
 *  answer comes from the confirm panel, after this promise has resolved.
 *  `ask` shows that confirm where the caller lives (the status bar panel's
 *  row), not over the window: it gets the words and the `remove` to run on a yes.
 *  It asks too when another window holds unsaved Editor text, or can't be checked for it. `name` is what that
 *  question calls the window; `close` closes it by its label, which for a floating pane goes another way, and
 *  `pane` has the question call it a pane. */
export async function requestRemoveWindow(
    w: { windowId: string | null; label: string },
    onRemoving: (() => void) | undefined,
    onFailed: (() => void) | undefined,
    ask: (question: RemoveQuestion) => void,
    how: { name?: string; close?: (label: string) => Promise<void>; pane?: boolean } = {},
): Promise<void> {
    const close = how.close ?? ((label: string) => getApi().closeWindow(label));
    const name = how.name ?? w.label;
    const confirmLabel = how.pane ? t("windowClose.removePane") : undefined;
    const own = !!w.windowId && w.windowId === atoms.muxWindow()?.oid;
    const closeIt = async (): Promise<void> => {
        try {
            await (own ? leave(() => close(w.label)) : close(w.label));
        } catch (err) {
            notifyError(t("windowClose.removeFailed"), err);
            onFailed?.();
        }
    };
    if (!w.windowId) {
        // Its page can't be checked for unsaved text, so it is not closed without a yes.
        const remove = async (): Promise<void> => {
            onRemoving?.();
            await closeIt();
        };
        ask({ ...unsavedWarningText(name, null, null), confirmLabel, remove });
        return;
    }
    // This window's Editors are asked themselves; another window's can't be, so its record is read instead.
    if (own && !(await confirmClosingUnsaved(unsavedBlocks(), revealForQuestion))) return;
    const [agents, unsaved] = await Promise.all([agentsUnlessAsking(w.windowId), own ? 0 : unsavedIn(w.windowId)]);
    if (!agents) return;
    const remove = async (): Promise<void> => {
        try {
            await WindowService.DiscardWorkspaceOnClose(w.windowId);
        } catch (err) {
            notifyError(t("windowClose.removeFailed"), err);
            return;
        }
        onRemoving?.();
        await closeIt();
    };
    const working = agents.some((a) => a.working);
    if (!working && unsaved === 0) {
        await remove();
        return;
    }
    const keeps = keepsRunningSetting((settingsAtom() as Record<string, unknown> | null)?.["agents:always_available"]);
    const agentsText = working
        ? removeWarningText(agents, currentWorkspaceName(), keeps, how.pane, own ? undefined : name)
        : null;
    const text = unsaved === 0 ? agentsText! : unsavedWarningText(name, unsaved, agentsText?.description ?? null);
    ask({ ...text, confirmLabel, remove });
}

/** The closed windows being opened from here: a double-click on a row is one reopen. */
const reopening = new Set<string>();

/** Reopen a closed window where it was; its agents resume. */
export async function reopenClosedWindow(workspaceId: string): Promise<void> {
    if (reopening.has(workspaceId)) return;
    reopening.add(workspaceId);
    try {
        const at = await WindowService.TakeClosedWindow(workspaceId);
        try {
            await getApi().openRestoredWindow(at);
        } catch (err) {
            // srv holds a taken window as opening for a while; this one is not going to open.
            await WindowService.ReleaseClosedWindow(workspaceId).catch(() => {});
            throw err;
        }
    } catch (err) {
        notifyError(t("windowClose.reopenFailed"), err);
    } finally {
        reopening.delete(workspaceId);
    }
}

/** The status bar panel's delete for a closed window: asks first when agents are still running without it
 *  (they keep running; its tabs and panes go), else removes it at once. `onRemoved` runs after. */
export async function requestRemoveClosedWindow(
    w: { workspaceid: string; running: number },
    onRemoved: () => void,
    ask: (question: RemoveQuestion) => void,
): Promise<void> {
    const remove = async (): Promise<void> => {
        await removeClosedWindow(w.workspaceid);
        onRemoved();
    };
    if (w.running <= 0) {
        await remove();
        return;
    }
    ask({
        title: t("windowClose.removeClosedTitle", { workspace: currentWorkspaceName() }),
        description: t("windowClose.removeClosedKeeps", { count: w.running }),
        remove,
    });
}

/** Remove a closed window from the workspace without reopening it. */
export async function removeClosedWindow(workspaceId: string): Promise<void> {
    try {
        await WindowService.DeleteClosedWindow(workspaceId);
    } catch (err) {
        notifyError(t("windowClose.removeFailed"), err);
    }
}
