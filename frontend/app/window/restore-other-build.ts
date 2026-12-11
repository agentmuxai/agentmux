// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Restoring the layout another build saved (srv `session_other_builds.rs`).
// A window that came up with the default because nothing was restored offers
// the newest. (☰ → Layouts → "Restore layout from another build…" went with
// the Layouts menu, SPEC_WORKSPACES_2026_10_23.md §3.2: a new version copies
// the previous one's workspaces, and Import… opens another build's export.)

import { t } from "@/app/i18n/i18n";
import { reopenRestoredWindows } from "@/app/init/restored-windows";
import { setNotificationAction } from "@/app/notification/usenotification";
import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";
import { windowId } from "@/app/store/window-identity";
import { pushNotification } from "@/store/global";
import type { OtherBuildLayout } from "@/types/rpc/OtherBuildLayout";

/** Older layouts are not offered unasked; the menu still lists them. */
export const OFFER_MAX_AGE_MS = 14 * 24 * 60 * 60 * 1000;

/** The notice's id. */
export const NOTICE_ID = "restore-other-build";

const pad = (n: number): string => String(n).padStart(2, "0");

/** "closed 03:28 today", "closed yesterday at 22:10", "closed Oct 17 at 22:10".
 *  A layout whose save time isn't recorded says when its build last ran. */
export function whenSaved(l: OtherBuildLayout, now: Date = new Date()): string {
    const at = new Date(l.saved_at_ms);
    const closed = l.saved_at_exact;
    const time = `${pad(at.getHours())}:${pad(at.getMinutes())}`;
    const startOfDay = (d: Date): number => new Date(d.getFullYear(), d.getMonth(), d.getDate()).getTime();
    const days = Math.round((startOfDay(now) - startOfDay(at)) / 86_400_000);
    if (days === 0) return t(closed ? "restoreBuild.closedToday" : "restoreBuild.lastUsedToday", { time });
    if (days === 1) return t(closed ? "restoreBuild.closedYesterday" : "restoreBuild.lastUsedYesterday", { time });
    const date = at.toLocaleDateString(undefined, { month: "short", day: "numeric" });
    return t(closed ? "restoreBuild.closedOn" : "restoreBuild.lastUsedOn", { date, time });
}

const tabCount = (count: number): string => t("workspaceModals.import.tabs", { count });

/** "4 tabs, 10 agents", with the windows when there are several. */
export function layoutSummary(l: OtherBuildLayout): string {
    const parts = [tabCount(l.tabs)];
    if (l.windows > 1) parts.unshift(t("workspaceModals.import.windows", { count: l.windows }));
    parts.push(
        l.agents.length > 0
            ? t("swarm.fleet.agentCount", { count: l.agents.length })
            : t("restoreBuild.panes", { count: l.panes })
    );
    return parts.join(", ");
}

function agentsLine(l: OtherBuildLayout): string {
    if (l.agents.length === 0) return "";
    const shown = l.agents.slice(0, 6).join(", ");
    return l.agents.length > 6 ? t("blockStats.andMore", { names: shown, count: l.agents.length - 6 }) : shown;
}

function notify(type: "info" | "warning" | "error", title: string, message: string): void {
    pushNotification({
        icon: type === "error" ? "triangle-exclamation" : "clock-rotate-left",
        title,
        message,
        timestamp: new Date().toISOString(),
        type,
        expiration: Date.now() + (type === "info" ? 6000 : 15000),
    });
}

const errorText = (err: unknown): string => (err instanceof Error ? err.message : String(err));

let actionSeq = 0;

/** An action key for a notice button that runs `fn`. */
function action(fn: () => void): string {
    const key = `restoreOtherBuild:${++actionSeq}`;
    setNotificationAction(key, fn);
    return key;
}

/** Rebuild `l` in this window. */
export async function restoreLayoutFromOtherBuild(l: OtherBuildLayout): Promise<void> {
    let result;
    try {
        result = await RpcApi.RestoreOtherBuildLayoutCommand(TabRpcClient, {
            window_id: windowId(),
            channel: l.channel,
            version: l.version,
        });
    } catch (err) {
        notify("error", t("restoreBuild.failed", { version: l.version }), errorText(err));
        return;
    }
    if (result.other_windows > 0) {
        await reopenRestoredWindows();
    }
    const added = result.replaced_default ? "restoreBuild.added" : "restoreBuild.addedBeside";
    notify("info", t("restoreBuild.restored", { version: l.version }), t(added, { tabs: tabCount(result.tab_ids.length) }));
}

async function listLayouts(): Promise<{ offer: boolean; layouts: OtherBuildLayout[] }> {
    return RpcApi.OtherBuildLayoutsCommand(TabRpcClient, { window_id: windowId(), offer_only: true });
}

/** At startup: offer the newest recent layout another build saved, when this
 *  window shows the default layout because there was nothing to restore. */
export async function offerLayoutFromOtherBuild(now: number = Date.now()): Promise<void> {
    let found;
    try {
        found = await listLayouts();
    } catch (err) {
        console.warn("[restore-other-build] couldn't look for other builds' layouts", err);
        return;
    }
    const l = found.offer ? found.layouts.find((c) => now - c.saved_at_ms <= OFFER_MAX_AGE_MS) : undefined;
    if (!l) return;
    const agents = agentsLine(l);
    pushNotification({
        id: NOTICE_ID,
        persistent: true,
        type: "info",
        icon: "clock-rotate-left",
        title: t("restoreBuild.offer", {
            version: l.version,
            when: whenSaved(l, new Date(now)),
            summary: layoutSummary(l),
        }),
        message: agents ? t("restoreBuild.noLayoutAgents", { agents }) : t("restoreBuild.noLayout"),
        timestamp: new Date(now).toISOString(),
        actions: [
            { label: t("session.notice.restore"), actionKey: action(() => void restoreLayoutFromOtherBuild(l)), color: "green" },
            { label: t("browserSigninOffer.notNow"), actionKey: action(() => {}), color: "grey" },
        ],
    });
}
