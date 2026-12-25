// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Renderer side of the OS notification system —
 * docs/specs/SPEC_OS_NOTIFICATIONS_SYSTEM_2026_09_24.md §3.
 *
 * The renderer is the authority for three things the srv Router can't see:
 *
 * 1. **Pane events** — turn outcome and AskUserQuestion waiting state exist
 *    only in the agent-pane reducer. Forwarded as `notify.emit`.
 * 2. **Focus** — whether this window is foreground and which block is
 *    focused in it. Forwarded as `notify.focus` on change, plus a heartbeat so
 *    a reconnected WS (new srv-side conn id) is re-registered promptly.
 * 3. **Activation** — when the user clicks a toast, the Router resolves the
 *    pane's tab and the open window showing it, and publishes
 *    `notification:activate` naming that window. Only that window switches
 *    to the tab and focuses the pane; the launcher raises it
 *    (SPEC_OS_NOTIFICATIONS_RICH_CONTENT_AND_CLICK_TO_PANE_2026_09_25.md §3.3).
 *
 * Failures never break the pane or window init. Activation failures are
 * logged (console.warn reaches the host log), so "clicked and nothing
 * happened" can be diagnosed.
 */

import { createEffect, createRoot, on } from "solid-js";

import { APP_KEY_PREFIX } from "@/app/notification/waiting-keys";
import { addEventListener as addPaneListener } from "@/app/store/agent-pane-state-store";
import type { AgentPaneEvent } from "@/app/store/agent-pane-state/types";
import { focusManager } from "@/app/store/focusManager";
import { getApi, getSettingsKeyAtom, workspace } from "@/app/store/global";
import { showNotificationsThroughHost } from "@/app/notification/os/host-notifications";
import { isFailure } from "@/app/selection/selection-machine";
import { revealBlock } from "@/app/util/reveal-block";
import { onMuxEvent } from "@/app/store/mps";
import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";
import { windowId } from "@/app/store/window-identity";
import { makeWindowFocusSignal } from "@/app/window/window-focus";
import type { NotifyPaneEvent } from "@/types/rpc/NotifyPaneEvent";

import { WpsEvent } from "@/app/store/mps-events";
const EVENT_NOTIFICATION_ACTIVATE = WpsEvent.NotificationActivate;
const EVENT_NOTIFICATION_STATE = WpsEvent.NotificationState;

/** Clicks older than this are ignored (stale replay / slow window). */
const ACTIVATION_MAX_AGE_MS = 15_000;
const FOCUS_HEARTBEAT_MS = 20_000;

/**
 * Pure mapping from a reducer event to what the Router cares about.
 *
 * Turn start/finish are NOT reported from here: srv's controller status is
 * the authority (the reducer can report `turn-ended` mid-turn — e.g. a queued
 * message srv releases straight into the next turn — which produced
 * "finished" toasts for agents still working). The renderer only tells srv
 * when the USER stopped/interrupted a turn, so that turn-end isn't announced.
 * `waiting-ended` only resolves on "submitted": "closed" fires when the pane
 * unmounts (e.g. its window closed into background mode) while the agent is
 * still blocked on the question, which is exactly when the toast matters.
 */
export function paneEventToNotify(
    ev: AgentPaneEvent
): { event: NotifyPaneEvent; question?: string; question_count?: number } | null {
    switch (ev.type) {
        case "turn-ended":
            return ev.outcome === "stopped" || ev.outcome === "interrupted" ? { event: "turn_stopped" } : null;
        case "waiting-for-input":
            return ev.ownNotice ? null : { event: "input_waiting", question: ev.question, question_count: ev.questionCount };
        case "waiting-ended":
            return ev.reason === "submitted" ? { event: "input_resolved" } : null;
        default:
            return null;
    }
}

function emit(blockId: string, ev: AgentPaneEvent): void {
    // A request that belongs to no pane has no pane to notify about.
    if (blockId.startsWith(APP_KEY_PREFIX)) return;
    const m = paneEventToNotify(ev);
    if (!m) return;
    RpcApi.NotifyEmitCommand(TabRpcClient, {
        block_id: blockId,
        event: m.event,
        question: m.question,
        question_count: m.question_count,
    }).catch(() => {});
}

async function raiseThisWindow(): Promise<void> {
    try {
        const label = await getApi().getWindowLabel();
        if (label) await getApi().focusWindow(label);
    } catch {
        /* best-effort */
    }
}

/** The `notification:activate` payload (srv `Router::ack`). */
type ActivatePayload = {
    block_id?: string;
    tab_id?: string;
    window_id?: string;
    at_ms?: number;
};

/**
 * Should THIS window act on a click? Only the window srv named (two windows
 * showing one workspace would otherwise both switch and race to the front).
 * A payload without `window_id` comes from an older srv: every window tries,
 * and the one holding the block wins, as before.
 */
export function shouldActivateHere(d: ActivatePayload | undefined, myWindowId: string, nowMs: number): boolean {
    if (!d?.block_id) return false;
    if (typeof d.at_ms === "number" && nowMs - d.at_ms > ACTIVATION_MAX_AGE_MS) return false;
    return !d.window_id || d.window_id === myWindowId;
}

/**
 * Focus `blockId` if it lives in THIS window's workspace, through the one shared
 * reveal path (SPEC_REVEAL_BLOCK_ONE_PATH_2026_09_27.md Phase 2): it finds the
 * tab via `Tab.blockids` (so tabs whose layout isn't built yet are found), uses
 * `tabId` first when srv resolved it, switches a multi-tab pane to the block,
 * and puts the caret in it. Returns whether it was shown here.
 */
export async function activateBlockLocally(blockId: string, tabId?: string): Promise<boolean> {
    const shown = await revealBlock(blockId, { tabId, source: "os-notify", localOnly: true });
    if (isFailure(shown)) {
        const why = shown.reason === "not-found" ? "block not in this window's workspace" : `could not show it (${shown.reason})`;
        console.warn(`[os-notify] activation: ${why}`, { blockId, tabId });
        return false;
    }
    // The launcher already raised this window; this is a second try that
    // is harmless when it already worked.
    await raiseThisWindow();
    return true;
}

/** Count of on-screen "needs you" notifications in a Router snapshot. */
export function attentionCount(data: unknown): number {
    const a = (data as { attention?: unknown[] } | undefined)?.attention;
    return Array.isArray(a) ? a.length : 0;
}

/** Of those, how many are "agent is waiting on your input" — the only kind
 *  that flashes the taskbar (spec Phase 4); crashes / review requests badge
 *  without flashing. */
export function inputWaitingCount(data: unknown): number {
    const a = (data as { attention?: { kind?: string }[] } | undefined)?.attention;
    return Array.isArray(a) ? a.filter((x) => x?.kind === "input_waiting").length : 0;
}

/**
 * Taskbar badge + flash (spec Phase 4). Each window badges its own taskbar
 * button; the host ignores the call on platforms without an implementation.
 */
async function applyTaskbarAttention(count: number, inputCount: number): Promise<void> {
    try {
        const label = await getApi().getWindowLabel();
        if (!label) return;
        await getApi().setTaskbarAttention(label, count, inputCount);
    } catch {
        /* older host without the verb */
    }
}

let installed = false;

export function installOsNotifyBridge(): () => void {
    if (installed) return () => {};
    installed = true;

    const paneUnsub = addPaneListener((blockId, event) => {
        try {
            emit(blockId, event);
        } catch {
            /* never break the reducer's listener fan-out */
        }
    });

    let lastSent = "";
    const report = (force = false) => {
        const windowFocused = makeWindowFocusSignal()();
        const blockId = focusManager.blockFocusAtom() ?? undefined;
        const key = `${windowFocused}|${blockId ?? ""}|${windowId()}`;
        if (!force && key === lastSent) return;
        lastSent = key;
        RpcApi.NotifyFocusCommand(TabRpcClient, {
            window_focused: windowFocused,
            block_id: blockId,
            window_id: windowId() || undefined,
        }).catch(() => {
            lastSent = ""; // retry on next tick
        });
    };
    const disposeRoot = createRoot((dispose) => {
        const focused = makeWindowFocusSignal();
        createEffect(on([focused, focusManager.blockFocusAtom], () => report()));
        return dispose;
    });
    const heartbeat = setInterval(() => report(true), FOCUS_HEARTBEAT_MS);

    const activateUnsub = onMuxEvent(EVENT_NOTIFICATION_ACTIVATE, (d) => {
        if (!shouldActivateHere(d, windowId(), Date.now())) return;
        void activateBlockLocally(d.block_id, d.tab_id).catch((e) =>
            console.warn("[os-notify] activation failed", { blockId: d.block_id, error: String(e) })
        );
    });

    // A host with no presenter beside it (AgentMux Web): this window shows the notifications.
    const host = getApi().systemNotifications;
    const hostUnsub =
        typeof host?.show === "function"
            ? showNotificationsThroughHost(host, (blockId) => {
                  void activateBlockLocally(blockId).catch((e) => console.warn("[os-notify] activation failed", { blockId, error: String(e) }));
              })
            : () => {};

    let lastKey = "";
    let latestCount = 0;
    let latestInput = 0;
    const taskbarOn = () => (getSettingsKeyAtom("notify:taskbar:attention" as any)() as boolean | undefined) ?? true;
    const syncTaskbar = () => {
        const on = taskbarOn();
        const count = on ? latestCount : 0;
        const input = on ? latestInput : 0;
        const key = `${count}|${input}`;
        if (key === lastKey) return;
        lastKey = key;
        void applyTaskbarAttention(count, input);
    };
    const stateUnsub = onMuxEvent(EVENT_NOTIFICATION_STATE, (tray) => {
        latestCount = attentionCount(tray);
        latestInput = inputWaitingCount(tray);
        syncTaskbar();
    });
    const disposeTaskbarRoot = createRoot((dispose) => {
        createEffect(on(taskbarOn, () => syncTaskbar(), { defer: true }));
        return dispose;
    });

    // A click whose pane's workspace was open in no window: the launcher
    // opened this window on that workspace; pick the target up once. srv
    // hands it only to a window on the right workspace, within 30 s.
    void RpcApi.NotifyTakeActivationCommand(TabRpcClient, { workspace_id: workspace()?.oid })
        .then((r) => (r?.block_id ? activateBlockLocally(r.block_id, r.tab_id) : false))
        .catch((e) => console.warn("[os-notify] takeactivation failed", String(e)));

    return () => {
        paneUnsub();
        disposeRoot();
        clearInterval(heartbeat);
        activateUnsub();
        hostUnsub();
        stateUnsub();
        disposeTaskbarRoot();
        installed = false;
    };
}
