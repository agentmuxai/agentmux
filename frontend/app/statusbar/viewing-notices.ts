// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// A notice on this computer when a device first watches its agents in this window's session, and when one first
// drives (docs/specs/SPEC_REMOTE_PANES_WATCH_AND_DRIVE_AN_AGENT_ON_ANOTHER_COMPUTER_2026_11_20.md §5.2). Who was
// already watching when the window loaded is taken as known: a reload is not a new connection.

import { t } from "@/app/i18n/i18n";
import { pushNotification } from "@/app/store/global";
import { createEffect } from "solid-js";
import { createViewing, type Viewer } from "./viewing-state";

const WATCHING_NOTICE_MS = 8_000;
const DRIVING_NOTICE_MS = 12_000;

/**
 * Tell the person of new viewers and drivers for as long as the calling owner lives: the window's workspace, which is
 * always there, so notices come and their history lasts while the status bar (which can be hidden) is not shown.
 */
export function startViewingNotices(notify?: (n: NotificationType) => void): void {
    const v = createViewing();
    const notices = createViewingNotices(notify);
    createEffect(() => notices(v.loaded() ? v.viewers() : null));
}

/** What tells the person, given the viewers each time they change (`null` until they are first loaded). */
export function createViewingNotices(notify: (n: NotificationType) => void = pushNotification) {
    let seeded = false;
    const watched = new Set<string>();
    const drove = new Set<string>();
    return (viewers: Viewer[] | null): void => {
        if (viewers === null) return;
        if (!seeded) {
            seeded = true;
            for (const v of viewers) {
                watched.add(v.device_id);
                if (v.driving) drove.add(v.device_id);
            }
            return;
        }
        for (const v of viewers) {
            const name = v.device_name;
            if (!watched.has(v.device_id)) {
                watched.add(v.device_id);
                notify({
                    icon: "fa-eye",
                    title: t("viewing.notice.watchingTitle", { name }),
                    message: t("viewing.notice.watching", { name, agents: v.agents.map((a) => a.agent).join(", ") }),
                    timestamp: new Date().toISOString(),
                    type: "info",
                    expiration: Date.now() + WATCHING_NOTICE_MS,
                });
            }
            if (v.driving && !drove.has(v.device_id)) {
                drove.add(v.device_id);
                const agents = v.agents
                    .filter((a) => a.driving)
                    .map((a) => a.agent)
                    .join(", ");
                notify({
                    icon: "fa-keyboard",
                    title: t("viewing.notice.drivingTitle", { name }),
                    message: t("viewing.notice.driving", { name, agents }),
                    timestamp: new Date().toISOString(),
                    type: "warning",
                    expiration: Date.now() + DRIVING_NOTICE_MS,
                });
            }
        }
    };
}
