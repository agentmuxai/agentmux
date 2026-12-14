// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/*
 * "Reload window (free memory)": reload this window's page to give back the
 * memory its renderer keeps after a long session, without the user losing
 * anything (docs/specs/SPEC_RENDERER_RECYCLE_WHEN_IDLE_2026_10_13.md §3).
 *
 * 1. Refuse while something a reload would lose is in flight (recycle-blockers.ts).
 * 2. Write what each pane keeps for a reload: snapshots, scroll positions, drafts.
 * 3. Ask the host to measure the renderer and keep a picture of the window, then
 *    look at the blockers again: anything started meanwhile cancels it.
 * 4. Reload; the new document shows that picture while it boots (`showReloadCover`).
 */

import { t } from "@/app/i18n/i18n";
import { getApi } from "@/app/store/global";
import { pushFlashError } from "@/app/store/flash-notifications";
import { reasonWithHold, recycleBlockers, registerRecycleBlocker } from "@/app/store/recycle-blockers";
import { saveForReload } from "@/app/store/recycle-savers";

function ownWindowLabel(): string {
    return new URLSearchParams(window.location.search).get("windowLabel") ?? "main";
}

function refuse(reasons: string[]): void {
    pushFlashError({
        id: "",
        icon: "triangle-exclamation",
        title: t("recycle.cantReload"),
        message: t("recycle.tryAgain", { reasons: reasons.join("; ") }),
        expiration: Date.now() + 8_000,
    });
}

/** Set while a recycle runs: the page goes away at its end, so it is cleared only if it fails first. */
let recycling = false;

/** Test-only: forget a recycle in flight (a real one ends with the page). */
export function resetRecycleForTests(): void {
    recycling = false;
}

/**
 * Recycle this window's renderer now, unless something would be lost.
 * Resolves false when refused. `onRefused` replaces the toast (the governor's
 * request reports to the host instead of interrupting the user).
 */
export async function recycleWindow(
    reason = "command",
    onRefused: (reasons: string[]) => void = refuse,
    /** More reasons to wait, checked with the blockers at the start and again just before the reload. */
    busyNow: () => string[] = () => []
): Promise<boolean> {
    // A second call (a double Enter in the palette) would measure and reload twice.
    if (recycling) return false;
    const blocked = [...new Set([...recycleBlockers(), ...busyNow()])];
    if (blocked.length > 0) {
        onRefused(blocked);
        return false;
    }
    recycling = true;
    let unsaved: string[];
    try {
        unsaved = await saveForReload();
    } catch (e) {
        recycling = false;
        throw e;
    }
    // A reload now would lose what didn't save.
    if (unsaved.length > 0) {
        recycling = false;
        onRefused(unsaved);
        return false;
    }
    try {
        await getApi().windows.recycleBegin(ownWindowLabel(), reason);
    } catch (e) {
        // No measurement and no cover picture; the reload still frees the memory.
        console.warn("recycle: the host didn't record the recycle", e);
    }
    // Saving and the cover can take seconds while the window stays usable:
    // whatever started meanwhile would be lost too, so look again.
    const late = [...new Set([...recycleBlockers(), ...busyNow()])];
    if (late.length > 0) {
        recycling = false;
        void getApi().windows.recycleCancel(ownWindowLabel()).catch(() => {});
        onRefused(late);
        return false;
    }
    try {
        getApi().reloadWindow();
    } catch (e) {
        abandon();
        throw e;
    }
    // The page normally goes away now; if it is still here later, the reload
    // didn't happen, so free the command again.
    setTimeout(abandon, RELOAD_GRACE_MS);
    return true;
}

/** How long a reload may take to unload the page before it counts as not happening. */
const RELOAD_GRACE_MS = 15_000;

function abandon(): void {
    if (!recycling) return;
    recycling = false;
    void getApi().windows.recycleCancel(ownWindowLabel()).catch(() => {});
}

/** How long the window must have had no input, when the host's request doesn't say (spec §4.3). */
const IDLE_MS = 10 * 60_000;

/**
 * The governor's `recycle:request` (spec §4.3): recycle this window if nobody
 * has used it for the idle time and nothing would be lost; otherwise tell the
 * host why not, so it leaves the window alone for a while. Never a toast: the
 * user didn't ask for this.
 */
export async function answerRecycleRequest(idleMs = IDLE_MS): Promise<boolean> {
    const decline = (reasons: string[]) => {
        void getApi().windows.recycleDeclined(ownWindowLabel(), reasons.map((r) => reasonWithHold(r)).join("; ")).catch(() => {});
    };
    const [{ msSinceLastInput }] = await Promise.all([import("@/app/store/last-input"), installGovernorBlockers()]);
    // Checked now and again just before the reload: the window can come into
    // use while the recycle saves and the host takes its picture.
    const busyNow = (): string[] => {
        const busy = recycleBlockers(Date.now(), true);
        if (msSinceLastInput() < idleMs) busy.push("the window was used recently");
        return busy;
    };
    return recycleWindow("idle", decline, busyNow);
}

let governorBlockersInstalled: Promise<void> | null = null;

/**
 * What holds back only the governor's idle recycle, registered once as blockers (so the state line and the decline
 * text see them and say how long each has held): an agent waiting for an answer, an open dialog, a drag. No time
 * limit: a form in a dialog may hold what the person typed and has not saved. Loaded on first use, not at startup.
 */
export function installGovernorBlockers(): Promise<void> {
    governorBlockersInstalled ??= (async () => {
        const [{ anyAgentWaitingForYou }, { modalsModel }, { anyModalOpen }, { isAnyUnderway, ALL_DRAG_KINDS }] = await Promise.all([
            import("@/app/notification/waiting-for-you"),
            import("@/app/store/modalmodel"),
            import("@/app/element/modal-stack"),
            import("@/app/drag/drag-session"),
        ]);
        const governorOnly = { governorOnly: true };
        // `openModal` dialogs and declarative `<Modal>`s are tracked apart.
        registerRecycleBlocker(() => (anyAgentWaitingForYou() ? "an agent is waiting for an answer" : null), governorOnly);
        registerRecycleBlocker(() => (modalsModel.hasOpenModals() || anyModalOpen() ? "a dialog is open" : null), governorOnly);
        registerRecycleBlocker(() => (isAnyUnderway(ALL_DRAG_KINDS) ? "a drag is in progress" : null), governorOnly);
    })();
    return governorBlockersInstalled;
}

/** Answer the governor's requests in this window (once, at startup). */
export function installRecycleRequests(): void {
    void import("@/app/store/last-input").then(({ installLastInput }) => installLastInput());
    // So the state line names a dialog or a waiting agent that holds the window, from the first one on.
    void installGovernorBlockers();
    void getApi().listen<{ idle_ms?: number }>("recycle:request", (payload) => {
        // The host's idle time: shorter under memory pressure or a lab override.
        const idleMs = typeof payload?.idle_ms === "number" ? payload.idle_ms : IDLE_MS;
        void answerRecycleRequest(idleMs);
    });
}

/**
 * While booting: if a recycle reloaded this window, show its picture in the
 * startup splash until the app is back (the tear-off snapshot's mechanism).
 */
export async function showReloadCover(): Promise<void> {
    try {
        const { jpeg_base64 } = await getApi().windows.takeReloadSnapshot(ownWindowLabel());
        if (!jpeg_base64) return;
        const { showTearOffSnapshot } = await import("@/app/init/startup-splash");
        showTearOffSnapshot(jpeg_base64);
    } catch {
        // Not a recycle, or a host without it: the ordinary splash.
    }
}
