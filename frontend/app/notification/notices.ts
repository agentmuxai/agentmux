// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The window's notices (docs/specs/SPEC_NOTIFICATIONS_STATUS_BAR_ITEM_2026_12_17.md §6): the checks run a few seconds after the
 * window opens and again every hour, the findings are cut down by what the person has done (srv keeps that), and the panel's
 * "To review" section shows what is left.
 *
 * **No toast storm.** A notice never toasts by itself. After a run at start, if at least one notice is new (a subject the person
 * was never told about), Do Not Disturb is off and this window is in front, ONE toast says how many things there are to look at,
 * for ten seconds, under a fixed id (so it is rewritten and never stacks) and not in the history (the notices are the record).
 * srv decides what is new, so two windows that start together do not both say it.
 */
import { createEffect, createRoot, createSignal, on } from "solid-js";
import { t } from "@/app/i18n/i18n";
import { pushNotification } from "@/app/store/flash-notifications";
import { getSettingsKeyAtom } from "@/app/store/global";
import { onMuxEvent } from "@/app/store/mps";
import { WpsEvent } from "@/app/store/mps-events";
import { onMuxbusStatusEvent } from "@/app/store/muxbus-delivery";
import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";
import { makeWindowFocusSignal } from "@/app/window/window-focus";
import { getApi } from "@/util/app-api";
import type { NoticeStateRow } from "@/types/rpc/NoticeStateRow";
import { noticesPaused } from "./attention-toast";
import { CLOUD_SIGN_IN_LAST_DAY_NOTICE, CLOUD_SIGN_IN_NOTICE, runChecks, snoozeArgs, visibleNotices, type Finding, type Notice, type SnoozeChoice } from "./notice-checks";
import { setHistoryRecording, startNotificationHistory } from "./notification-history";
import { setNotificationAction } from "./usenotification";

export const NOTICES_TOAST_ID = "notices:start";
/** After the window opens: the attention toast takes its own grace, and what the checks read arrives a moment later. */
const START_DELAY_MS = 8000;
/** Each check at most once an hour. */
const RECHECK_MS = 60 * 60 * 1000;
const TOAST_LIFETIME_MS = 10_000;

type SetRequest = { key: string; op: "told" | "snooze" | "dismiss"; subjects?: string[]; until_ms?: number; version?: string };

export type NoticeDeps = {
    run: () => Promise<Finding[]>;
    readStates: () => Promise<NoticeStateRow[]>;
    set: (req: SetRequest) => Promise<{ rows: NoticeStateRow[]; fresh: number }>;
    publish: (list: Notice[]) => void;
    version: () => string;
    now: () => number;
    /** The setting `notify:notices` (default on). */
    enabled: () => boolean;
    /** The setting `notify:notices:toast` (default on). */
    toastEnabled: () => boolean;
    /** Whether Do Not Disturb holds notices back now. */
    paused: () => boolean;
    /** Whether this window is the one in front. */
    inFront: () => boolean;
    /** Say how many things there are to look at. */
    toast: (open: number) => void;
};

export function createNotices(deps: NoticeDeps) {
    let findings: Finding[] = [];
    let states: NoticeStateRow[] = [];
    let list: Notice[] = [];
    const apply = () => {
        list = deps.enabled() ? visibleNotices(findings, states, deps.now(), deps.version()) : [];
        deps.publish(list);
    };
    const set = async (req: SetRequest) => {
        const answer = await deps.set(req);
        states = answer.rows;
        apply();
        return answer.fresh;
    };
    /** srv counts what is new: a notice whose subjects it was not told yet. The toast says how many are open, once. */
    async function announce() {
        if (!deps.toastEnabled() || deps.paused() || !deps.inFront()) return;
        let isNew = false;
        for (const n of list.filter((x) => x.fresh.length > 0)) {
            if ((await set({ key: n.key, op: "told", subjects: n.visible }).catch(() => 0)) > 0) isNew = true;
        }
        if (isNew) deps.toast(list.length);
    }
    return {
        /** Run the checks and read what the person did. `announceNew` is true for the run at start. */
        async refresh(announceNew: boolean): Promise<void> {
            if (!deps.enabled()) {
                findings = [];
                return apply();
            }
            const [found, rows] = await Promise.all([deps.run(), deps.readStates().catch(() => states)]);
            findings = found;
            states = rows;
            apply();
            if (announceNew) await announce();
        },
        /** What srv keeps changed (another window snoozed or dismissed): read it again, with the findings as they were. */
        async reread(): Promise<void> {
            states = await deps.readStates().catch(() => states);
            apply();
        },
        async snooze(key: string, choice: SnoozeChoice): Promise<void> {
            await set({ key, op: "snooze", ...snoozeArgs(choice, deps.now(), deps.version()) });
        },
        /** Never again for what the notice names now; what is new later raises a new notice. */
        async dismiss(key: string): Promise<void> {
            await set({ key, op: "dismiss", subjects: findings.find((f) => f.key === key)?.subjects ?? [] });
        },
    };
}

const [open, setOpen] = createSignal<Notice[]>([]);
/** The notices to review now. Reactive. */
export const openNotices = open;

let controller: ReturnType<typeof createNotices> | null = null;

const [panelRequest, setPanelRequest] = createSignal(0);
/** Counts the times something asked for the notifications panel to open (the toast's button). Reactive. */
export const noticePanelRequest = panelRequest;
const openNoticesPanel = () => setPanelRequest((n) => n + 1);

export const snoozeNotice = (key: string, choice: SnoozeChoice) => controller?.snooze(key, choice);
export const dismissNotice = (key: string) => controller?.dismiss(key);

/** The one toast of a start: how many things there are to look at, and a button that opens the list. */
export function toastFor(count: number): NotificationType {
    const now = Date.now();
    setNotificationAction("notices:open", openNoticesPanel);
    return {
        id: NOTICES_TOAST_ID,
        icon: "bell",
        type: "info",
        title: t("notices.toast.title", { count }),
        message: t("notices.toast.message"),
        timestamp: new Date(now).toISOString(),
        expiration: now + TOAST_LIFETIME_MS,
        // A toast with a button stays until it is acted on unless it says it expires anyway.
        expiresWithActions: true,
        source: "app",
        history: false,
        actions: [{ label: t("notices.toast.open"), actionKey: "notices:open" }],
    };
}

let installed = false;

/** Start the notices in this window. Call once per window. */
function installNotices(): void {
    if (installed) return;
    installed = true;
    createRoot(() => {
        const inFront = makeWindowFocusSignal();
        const enabled = getSettingsKeyAtom("notify:notices");
        const toastOn = getSettingsKeyAtom("notify:notices:toast");
        const pauseUntil = getSettingsKeyAtom("notify:pause:until");
        const notices = createNotices({
            run: () => runChecks(),
            readStates: async () => (await RpcApi.NotificationsNoticesCommand(TabRpcClient))?.rows ?? [],
            set: async (req) => {
                const answer = await RpcApi.NotificationsNoticeSetCommand(TabRpcClient, req);
                return { rows: answer?.rows ?? [], fresh: answer?.fresh ?? 0 };
            },
            publish: setOpen,
            version: () => getApi()?.getAboutModalDetails?.()?.version ?? "",
            now: Date.now,
            enabled: () => enabled() !== false,
            toastEnabled: () => toastOn() !== false,
            // A review reminder is not an agent asking for input, so "allow attention" never lets it through.
            paused: () => noticesPaused(pauseUntil(), false, Date.now()),
            inFront,
            toast: (count) => pushNotification(toastFor(count)),
        });
        controller = notices;
        // A change of the setting shows or clears the notices now, not at the next refresh.
        createEffect(on(() => enabled() !== false, (now, before) => before !== undefined && now !== before && void notices.refresh(false)));
        setTimeout(() => void notices.refresh(true), START_DELAY_MS);
        setInterval(() => void notices.refresh(false), RECHECK_MS);
        onMuxEvent(WpsEvent.NotificationsChanged, () => void notices.reread());
        // A new sign-in takes its notice away at once, not at the next hourly run.
        onMuxbusStatusEvent(() => {
            if (open().some((n) => n.key === CLOUD_SIGN_IN_NOTICE || n.key === CLOUD_SIGN_IN_LAST_DAY_NOTICE)) void notices.refresh(false);
        });
    });
}

/** The window is up: toasts go to the history (unless `notify:history` is off), and the notices start. Once per window. */
export function startNotifications(): void {
    createRoot(() => {
        const keep = getSettingsKeyAtom("notify:history");
        setHistoryRecording(() => keep() !== false);
    });
    startNotificationHistory();
    installNotices();
}
