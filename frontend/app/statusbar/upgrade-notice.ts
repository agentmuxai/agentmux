// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The notice of an upgrade that did not finish (SPEC_UNATTENDED_UPGRADES_NEVER_WAIT_ON_A_PERSON_2026_12_20.md §4): what it
// says and the actions under it, for the update chip's popover (UpgradeNoticePanel.tsx) and the version panel's rows
// (maintenance-table.ts). It is a panel in the thing that shows it, never a modal.

import { createSignal } from "solid-js";

import { t } from "@/app/i18n/i18n";
import { appUpdate, checkForUpdate, dismissUpgradeNotice, downloadPageUrl, releaseNotesUrl, startAppUpdateDownload, upgradeNotice } from "@/store/app-update";
import { openLink } from "@/store/global";

/** The seconds clock the Try again countdown reads: it runs only while a countdown does. */
const [nowSeconds, setNowSeconds] = createSignal(Math.floor(Date.now() / 1000));
let timer: ReturnType<typeof setInterval> | undefined;

function stopClock(): void {
    if (timer !== undefined) clearInterval(timer);
    timer = undefined;
}

function startClock(): void {
    if (timer !== undefined) return;
    setNowSeconds(Math.floor(Date.now() / 1000));
    timer = setInterval(() => {
        const now = Math.floor(Date.now() / 1000);
        setNowSeconds(now);
        const notice = upgradeNotice();
        if (!notice || notice.retry_after_unix <= now) stopClock();
    }, 1000);
}

/** How many seconds are left before Try again is offered again (a minute after a failed try); 0 when it is. */
export function retryWaitSeconds(): number {
    const notice = upgradeNotice();
    if (!notice) return 0;
    const left = notice.retry_after_unix - nowSeconds();
    if (left > 0) startClock();
    return Math.max(0, left);
}

/** One button under the notice. */
export type NoticeAction = { label: string; onClick: () => unknown; primary?: boolean; disabled?: boolean };

/** What the notice says and offers now, or null when there is none. */
export type NoticeView = { text: string; actions: NoticeAction[] };

export function noticeView(): NoticeView | null {
    const notice = upgradeNotice();
    if (!notice) return null;
    const actions: NoticeAction[] = [];
    if (notice.kind === "not_updated") {
        // Nothing could be started: the installer's own download link takes the place of Try again.
        actions.push({
            label: t("upgradeNotice.downloadInstaller"),
            primary: true,
            onClick: () => void openLink(downloadPageUrl(appUpdate()?.install) ?? releaseNotesUrl(notice.to)),
        });
    } else {
        const wait = retryWaitSeconds();
        actions.push({
            label: wait > 0 ? t("upgradeNotice.tryAgainIn", { seconds: String(wait) }) : t("upgradeNotice.tryAgain"),
            primary: true,
            disabled: wait > 0,
            // Offers the same update again: the release is looked up afresh (what was known may be old), then srv downloads
            // and stages it, and the chip says Restart to update.
            onClick: async () => {
                await checkForUpdate();
                await startAppUpdateDownload();
            },
        });
    }
    actions.push({ label: t("upgradeNotice.dismiss"), onClick: () => dismissUpgradeNotice() });
    return { text: notice.line, actions };
}
