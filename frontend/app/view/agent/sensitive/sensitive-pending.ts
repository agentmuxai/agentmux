// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Sensitive operations counting down (docs/specs/SPEC_SUPER_AGENT_2026_10_25.md §5): srv publishes
 * `sensitive:pending` when the super agent approved one, and `sensitive:cleared` when the person's
 * veto is recorded or it ran. Between a veto and its record srv publishes `sensitive:pending` once
 * more, with status `vetoed`: every pane stops counting and says so. The events are global, so one
 * subscription serves every pane that shows the banner, and the chime plays once per countdown, not
 * once per pane.
 */

import { createSignal, type Accessor } from "solid-js";
import { t } from "@/app/i18n/i18n";
import { onReconnectRefresh } from "@/app/store/domain-store";
import { onMuxEvent } from "@/app/store/mps";
import { WpsEvent } from "@/app/store/mps-events";
import { readMuxEventHistory } from "@/app/store/mps-history";
import { playShutdownPendingTone } from "@/app/notification/sound/sound-service";
import type { SensitiveView } from "@/types/rpc/SensitiveView";

/** The second chime, this long before the deadline. */
export const LAST_CALL_MS = 5_000;
/** How many of each event srv keeps for a pane that opens mid-countdown. */
const REPLAY_EVENTS = 32;
/** A countdown whose end was never announced is dropped this long after its deadline. */
const STALE_MS = 5_000;
/** A countdown that began longer ago than this was replayed to a window that connected later, not just started. */
const FRESH_MS = 5_000;
/** A countdown's first chime waits this long, so a replayed one that was already cleared stays silent. */
export const CHIME_DELAY_MS = 300;
/** How long a live clear is remembered. */
const KEEP_CLEARED_MS = 10 * 60 * 1000;

export interface SensitiveCountdown {
    request_id: string;
    op: string;
    /** What will happen, built by srv from the request's facts. */
    summary: string;
    /** The words of its two buttons, srv's: the cancel and the do-it-now ("Don't upgrade", "Upgrade now"). */
    cancel_label: string;
    now_label: string;
    requester: string;
    /** The super agent that approved it; empty when none reviewed it. */
    approver: string;
    deadline_ms: number;
    /** When srv began the countdown; 0 when it did not say. */
    opened_ms: number;
    /** The person vetoed it, and srv has not recorded that yet: it counts down no more, and stays until srv clears it. */
    recording: boolean;
}

/** A countdown still running, or vetoed and not recorded yet, from a `sensitive:pending` payload. */
export function parseCountdown(data: unknown): SensitiveCountdown | null {
    const d = data as Partial<SensitiveView> | null;
    if (!d || typeof d.request_id !== "string" || typeof d.deadline_ms !== "number") return null;
    if (d.status != null && d.status !== "pending" && d.status !== "vetoed") return null;
    return {
        request_id: d.request_id,
        op: typeof d.op === "string" ? d.op : "",
        summary: typeof d.summary === "string" ? d.summary : "",
        cancel_label: typeof d.cancel_label === "string" && d.cancel_label ? d.cancel_label : t("sensitiveBanner.veto"),
        now_label: typeof d.now_label === "string" && d.now_label ? d.now_label : t("sensitiveBanner.approveNow"),
        requester: typeof d.requester === "string" ? d.requester : "",
        approver: typeof d.approver === "string" ? d.approver : "",
        deadline_ms: d.deadline_ms,
        opened_ms: typeof d.opened_ms === "number" ? d.opened_ms : 0,
        recording: d.status === "vetoed",
    };
}

/** Whether `c` is over although no clear came: its deadline passed `grace` ago. One being recorded waits for srv. */
function isOver(c: SensitiveCountdown, now: number, grace = 0): boolean {
    return !c.recording && now - c.deadline_ms >= grace;
}

/** `list` with `c` in it. One that is there already keeps its place, so another row's buttons don't move under the person's mouse. */
export function withCountdown(list: SensitiveCountdown[], c: SensitiveCountdown): SensitiveCountdown[] {
    return list.some((x) => x.request_id === c.request_id) ? list.map((x) => (x.request_id === c.request_id ? c : x)) : [...list, c];
}

export function withoutCountdown(list: SensitiveCountdown[], requestId: string): SensitiveCountdown[] {
    return list.filter((x) => x.request_id !== requestId);
}

/**
 * What a pane that opens mid-countdown should show, from the persisted `pending` and `cleared`
 * events: every one not cleared since and not past its deadline. Several countdowns can
 * overlap, so this is a set, not the latest event.
 */
export function replayCountdowns(pending: unknown[], cleared: unknown[], now: number): SensitiveCountdown[] {
    const clearedIds = new Set(cleared.map((c) => (c as { request_id?: unknown } | null)?.request_id));
    let list: SensitiveCountdown[] = [];
    for (const p of pending) {
        const c = parseCountdown(p);
        if (c && !isOver(c, now) && !clearedIds.has(c.request_id)) list = withCountdown(list, c);
    }
    return list;
}

/** Whole seconds left, never negative, and never more than the countdown has: a pane's `now` can be a moment older than its start. */
export function secondsLeft(c: SensitiveCountdown, now: number): number {
    return Math.max(0, Math.ceil((c.deadline_ms - Math.max(now, c.opened_ms)) / 1000));
}

/** "Parlo asked: install a widget (…). Approved by Y. Starts in 12 s." A vetoed one says that first. The words come from srv. */
export function countdownText(c: SensitiveCountdown, seconds: number): string {
    if (c.recording) return t("sensitiveBanner.recording", { summary: c.summary });
    const who = c.requester || t("sensitiveBanner.anAgent");
    const review = c.approver ? t("sensitiveBanner.approvedBy", { approver: c.approver }) : t("sensitiveBanner.notReviewed");
    return t("sensitiveBanner.asked", { who, summary: c.summary, review, seconds });
}

const [open, setOpen] = createSignal<SensitiveCountdown[]>([]);
let users = 0;
let stop: (() => void) | null = null;

function begin(): () => void {
    // Cleared by a live event, and when: a history replay that lands later must not bring these
    // back. srv keeps a finished countdown ten minutes, so no id is remembered longer.
    const clearedLive = new Map<string, number>();
    const lastCalled = new Set<string>();
    // Set when the last pane lets go: a history read still on its way must not touch the store then.
    let disposed = false;
    const chimes = new Set<ReturnType<typeof setTimeout>>();
    // The broker replays its kept events through these same handlers whenever this connection
    // subscribes: an expired one is ignored, only a countdown that has just begun chimes, and the
    // chime waits a moment so one cleared right behind it never sounds.
    const unsubPending = onMuxEvent(WpsEvent.SensitivePending, (view) => {
        const c = parseCountdown(view);
        if (!c || isOver(c, Date.now()) || clearedLive.has(c.request_id)) return;
        const known = open().some((x) => x.request_id === c.request_id);
        setOpen((list) => withCountdown(list, c));
        if (known || c.recording || Date.now() - c.opened_ms > FRESH_MS) return;
        const t = setTimeout(() => {
            chimes.delete(t);
            if (open().some((x) => x.request_id === c.request_id && !x.recording)) playShutdownPendingTone();
        }, CHIME_DELAY_MS);
        chimes.add(t);
    });
    const unsubCleared = onMuxEvent(WpsEvent.SensitiveCleared, (cleared) => {
        if (typeof cleared.request_id !== "string") return;
        clearedLive.set(cleared.request_id, Date.now());
        lastCalled.delete(cleared.request_id);
        setOpen((list) => withoutCountdown(list, cleared.request_id));
    });
    // Another srv may answer now, one that never clears what the last one was still recording. If it is the same one, its kept
    // events bring the row back.
    const unsubReconnect = onReconnectRefresh(() => setOpen((list) => list.filter((c) => !c.recording)));
    void Promise.all([
        readMuxEventHistory(WpsEvent.SensitivePending, "", REPLAY_EVENTS).catch(() => []),
        readMuxEventHistory(WpsEvent.SensitiveCleared, "", REPLAY_EVENTS).catch(() => []),
    ]).then(([pending, cleared]) => {
        if (disposed) return;
        // Merged by request: what the live events already said stands, the rest is added.
        const replayed = replayCountdowns(pending, cleared, Date.now()).filter((c) => !clearedLive.has(c.request_id));
        setOpen((list) => replayed.reduce((l, c) => (l.some((x) => x.request_id === c.request_id) ? l : withCountdown(l, c)), list));
    });
    const timer = setInterval(() => {
        const now = Date.now();
        for (const c of open()) {
            if (!c.recording && c.deadline_ms - now <= LAST_CALL_MS && c.deadline_ms > now && !lastCalled.has(c.request_id)) {
                lastCalled.add(c.request_id);
                playShutdownPendingTone();
            }
        }
        setOpen((list) => (list.some((c) => isOver(c, now, STALE_MS)) ? list.filter((c) => !isOver(c, now, STALE_MS)) : list));
        for (const [id, at] of clearedLive) if (now - at > KEEP_CLEARED_MS) clearedLive.delete(id);
        for (const id of lastCalled) if (!open().some((c) => c.request_id === id)) lastCalled.delete(id);
    }, 250);
    return () => {
        unsubPending();
        unsubCleared();
        unsubReconnect();
        clearInterval(timer);
        chimes.forEach(clearTimeout);
        disposed = true;
        setOpen([]);
    };
}

/**
 * The countdowns open now. Call once per component that shows them; the returned `release`
 * goes in its cleanup. The subscription lives while any component holds it.
 */
export function useSensitiveCountdowns(): { open: Accessor<SensitiveCountdown[]>; release: () => void } {
    if (users++ === 0) stop = begin();
    let released = false;
    return {
        open,
        release: () => {
            if (released) return;
            released = true;
            if (--users === 0) {
                stop?.();
                stop = null;
            }
        },
    };
}

/** Forget a countdown that srv says is too late to decide. One being recorded stays: srv says when that is done. */
export function dropCountdown(requestId: string): void {
    setOpen((list) => list.filter((c) => c.request_id !== requestId || c.recording));
}
