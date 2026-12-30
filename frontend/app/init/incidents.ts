// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * After AgentMux recovers from something (a window's renderer crashing,
 * running out of memory or hanging; quitting because its window closed), the
 * user is told what happened and what AgentMux did to keep their work, in a
 * toast that stays until they close it
 * (docs/specs/SPEC_RECOVERY_NOTICES_AND_TOASTS_2026_10_16.md §4.2). The host
 * keeps the record (crates/cef `commands::incidents`); closing the toast
 * acknowledges it there, which closes it in every window and keeps it from
 * coming back on the next start.
 */

import { onMuxEvent } from "@/app/store/mps";
import { WpsEvent } from "@/app/store/mps-events";
import { getApi, pushNotification, removeNotificationById } from "@/store/global";
import { createSignal } from "solid-js";
import { t } from "@/app/i18n/i18n";

export type Incident = {
    id: string;
    at_ms: number;
    kind: string;
    what: string;
    cause?: string;
    did?: string[];
    lost?: string[];
    evidence?: string;
    acknowledged_at_ms?: number;
};

/** The toast's id for an incident, shared by every window. */
function incidentToastId(id: string): string {
    return `incident-${id}`;
}

/** The toast's body: why (when known), what was kept, what may be lost. */
export function incidentMessage(i: Incident): string {
    const parts: string[] = [];
    if (i.cause) parts.push(i.cause);
    // Each `did` line is a whole sentence saying what AgentMux did or kept.
    if (i.did?.length) parts.push(i.did.join(" "));
    if (i.lost?.length) parts.push(t("incidents.mayBeLost", { items: i.lost.join(" ") }));
    return parts.join(" ");
}

/** `i`'s toast. `earlier` is the ids of the same notice's earlier records: the title says how many times it
 *  happened, and closing the toast acknowledges them all. */
export function incidentNotification(i: Incident, earlier: readonly string[] = []): NotificationType {
    const times = earlier.length + 1;
    return {
        id: incidentToastId(i.id),
        persistent: true,
        type: "warning",
        icon: "triangle-exclamation",
        title: times > 1 ? t("incidents.repeated", { what: i.what, count: times }) : i.what,
        message: incidentMessage(i),
        timestamp: new Date(i.at_ms).toLocaleString(),
        onClose: () => {
            for (const id of [...earlier, i.id]) void getApi().acknowledgeIncident?.(id);
        },
    };
}

/** Recoveries that were already done when they were recorded: a restart says nothing about the app that is
 *  running now once it has been up a day. */
const RECOVERED_KINDS = new Set(["host_restarted", "host_restarted_safe_mode", "srv_restarted", "restarted_after_system_update"]);

/** How long a notice of a `RECOVERED_KINDS` kind stays unread before it is closed for the user. */
const RECOVERED_NOTICE_MAX_AGE_MS = 24 * 60 * 60 * 1000;

/** Everything a notice says, so a repeat of it is the same notice: two crashes of the window are one notice seen
 *  twice, while records that differ in what was kept or may be lost (a service restart that stopped one agent, another
 *  that stopped three) are two, and neither's words are hidden behind the other's. */
function noticeKey(i: Incident): string {
    return [i.kind, i.what, i.cause ?? "", ...(i.did ?? []), "\u0001", ...(i.lost ?? [])].join("\u0000");
}

/** The notices open in this window: each one's records, and the id of the toast on show for it. */
const open = new Map<string, { records: Incident[]; toastId: string }>();

/** (Re)draw the toast of the notice `key`: the newest record's words, the count of its records; no records, no toast. */
function render(key: string): void {
    const n = open.get(key);
    if (!n) return;
    if (!n.records.length) {
        open.delete(key);
        removeNotificationById(n.toastId);
        return;
    }
    const latest = n.records.reduce((a, b) => (b.at_ms >= a.at_ms ? b : a));
    // The toast is keyed by its newest record, so a newer one replaces it (a toast with the same id is updated).
    if (n.toastId && n.toastId !== incidentToastId(latest.id)) removeNotificationById(n.toastId);
    n.toastId = incidentToastId(latest.id);
    const toast = incidentNotification(
        latest,
        n.records.filter((r) => r !== latest).map((r) => r.id)
    );
    const acknowledgeAll = toast.onClose;
    // Closed by the user here: the whole notice is closed, so the acknowledgements coming back do not draw it again.
    toast.onClose = () => {
        open.delete(key);
        acknowledgeAll?.();
    };
    pushNotification(toast);
}

/** How many incidents the status bar's history keeps (§4.3). */
const HISTORY_MAX = 20;

const [history, setHistory] = createSignal<Incident[]>([]);

/** The newest incidents, newest first, as this window knows them: the
 *  status bar's "Recent incidents" (§4.3). */
export const recentIncidents = history;

/** Whether any notice is still open: the uptime's marker (§4.3). */
export const hasOpenIncident = (): boolean => history().some((i) => !i.acknowledged_at_ms);

function remember(i: Incident): void {
    setHistory((h) => [i, ...h.filter((x) => x.id !== i.id)].slice(0, HISTORY_MAX));
}

function acknowledged(id: string): void {
    setHistory((h) => h.map((x) => (x.id === id && !x.acknowledged_at_ms ? { ...x, acknowledged_at_ms: Date.now() } : x)));
}

/** Add `i` to its notice, opening it if need be; the notice's key, or nothing for a record that is closed or known. */
function add(i: Incident): string | undefined {
    if (!i?.id || i.acknowledged_at_ms) return undefined;
    const key = noticeKey(i);
    const n = open.get(key);
    if (n?.records.some((r) => r.id === i.id)) return undefined;
    if (n) n.records.push(i);
    else open.set(key, { records: [i], toastId: "" });
    return key;
}

/** Show `i`; a record of a notice that is already open joins it (one toast with a count, the newest words). */
function show(i: Incident): void {
    const key = add(i);
    if (key !== undefined) render(key);
}

/** Record `id` is acknowledged (here or in another window): it leaves its notice, which stays open for the records
 *  that are not. */
function close(id: string): void {
    for (const [key, n] of open) {
        if (!n.records.some((r) => r.id === id)) continue;
        n.records = n.records.filter((r) => r.id !== id);
        render(key);
    }
}

/** An incident as text for a bug report: everything the record says. */
export function incidentReport(i: Incident): string {
    const lines = [`AgentMux incident ${i.id} (${i.kind})`, `When: ${new Date(i.at_ms).toISOString()}`, `What: ${i.what}`];
    if (i.cause) lines.push(`Why: ${i.cause}`);
    for (const d of i.did ?? []) lines.push(`Did: ${d}`);
    for (const l of i.lost ?? []) lines.push(`May be lost: ${l}`);
    if (i.evidence) lines.push(`Evidence: ${i.evidence}`);
    return lines.join("\n");
}

let started = false;

/** Show what the user hasn't closed yet, and follow new incidents and
 *  acknowledgements from other windows. Never throws: it must not hold up or
 *  break startup. */
export async function surfaceIncidents(): Promise<void> {
    if (started) return;
    started = true;
    const api = getApi();
    try {
        void api.listen<Incident>("incident-recorded", (i) => {
            if (!i?.id) return;
            remember(i);
            show(i);
        });
        // One srv recorded (a corrupt transcript zone): the host doesn't know of it, so srv says so itself. It says the same way
        // that one gave way to a newer one: then it comes acknowledged.
        onMuxEvent(WpsEvent.IncidentRecorded, (i) => {
            if (!i?.id) return;
            if (i.acknowledged_at_ms) {
                acknowledged(i.id);
                close(i.id);
                return;
            }
            remember(i);
            show(i);
        });
        void api.listen<{ id: string }>("incident-acknowledged", (p) => {
            if (!p?.id) return;
            acknowledged(p.id);
            close(p.id);
        });
        const listed = (await api.listIncidents?.()) as { incidents?: Incident[] } | null | undefined;
        const all = (listed?.incidents ?? []).filter((i) => i?.id);
        // A restart from a day ago was dealt with long ago: close it, so a start that is clean shows nothing of it.
        const now = Date.now();
        const stale = (i: Incident) => !i.acknowledged_at_ms && RECOVERED_KINDS.has(i.kind) && now - i.at_ms > RECOVERED_NOTICE_MAX_AGE_MS;
        for (const i of all.filter(stale)) void api.acknowledgeIncident?.(i.id);
        const incidents = all.map((i) => (stale(i) ? { ...i, acknowledged_at_ms: now } : i));
        // Keep what the events brought while the list was on its way.
        setHistory((live) => {
            const ids = new Set(live.map((i) => i.id));
            return [...live, ...incidents.filter((i) => !ids.has(i.id))].sort((a, b) => b.at_ms - a.at_ms).slice(0, HISTORY_MAX);
        });
        // Oldest first, so the newest ends up on top; a notice of several records is drawn once, not once per record.
        const keys = new Set<string>();
        for (const i of [...incidents].reverse()) {
            const key = add(i);
            if (key !== undefined) keys.add(key);
        }
        for (const key of keys) render(key);
    } catch {
        // An older host, or no record: nothing to tell.
    }
}
