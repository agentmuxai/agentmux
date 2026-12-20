// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import {
    availableRelease,
    loadAppUpdate,
    loadStoreCameBack,
    openVersionPanel,
    releaseDownload,
    stagedRelease,
    stagedUrgency,
    upgradeNotice,
    useStoreOffer,
} from "@/store/app-update";
import { serverCapIs } from "@/app/store/server-caps";
import { atoms, getApi } from "@/store/global";
import { createSignal, onMount, Show, type JSX } from "solid-js";
import { Dynamic } from "solid-js/web";
import { RestartToUpdatePopover } from "./RestartToUpdatePopover";
import { StatusChip } from "./StatusChip";
import { UpgradeNoticePopover } from "./UpgradeNoticePanel";
import { t } from "@/app/i18n/i18n";

type ChipStatus = string | null | undefined;

const iconFor = (status: ChipStatus): string | null => {
    switch (status) {
        case "available": return "●";
        case "downloading": return "↓";
        case "ready": return "↑";
        case "installing": return "⟳";
        case "error": return "✕";
        default: return null;
    }
};

// A staged release is quiet at first and warms once the release has been out for days (Chrome's relaunch icon does the same).
const colorFor = (status: ChipStatus, urgency: "calm" | "warm" | "hot"): string | null => {
    switch (status) {
        case "available": return "var(--success-text-color)";
        case "downloading": return "var(--warning-text-color)";
        case "ready":
            return urgency === "hot" ? "var(--error-text-color)" : urgency === "warm" ? "var(--warning-text-color)" : "var(--accent-color)";
        case "installing": return "var(--warning-text-color)";
        case "error": return "var(--error-text-color)";
        default: return null;
    }
};

const labelFor = (status: ChipStatus, version: string | null | undefined, restarting: boolean): string | null => {
    switch (status) {
        case "available": return version ? `Update to ${version}` : "Update available";
        case "downloading": return "Downloading update…";
        case "ready": return restarting ? "Restarting…" : "Restart to update";
        case "installing": return "Installing…";
        case "error": return "Update failed";
        default: return null;
    }
};

const tipFor = (staged: boolean, fromSrv: boolean, clickable: boolean, restarting = false): string => {
    if (restarting) return "AgentMux is restarting to install the update";
    if (staged) return "AgentMux has downloaded an update: restart to install it";
    if (fromSrv) return "A newer AgentMux is out: see what's new";
    return clickable ? "Update available, click to install" : "Update status";
};

// The status-bar chip for a newer AgentMux. srv's release check
// (store/app-update.ts) says when one exists and downloads and stages it by
// itself (update/auto.rs): once staged the chip reads "Restart to update" and
// opens a small panel (What's new, Restart now, Later); while it downloads
// there is nothing to click, so no chip. The host updater's states
// (downloading, ready, …) are kept for a host that has one.
// A server the cloud updates has no installer on this page, so the chip stays hidden.
const UpdateStatus = (): JSX.Element => {
    onMount(() => {
        void loadAppUpdate();
        void loadStoreCameBack();
    });
    useStoreOffer();
    // A Store install shows the chip only once the Store itself lists the update (availableRelease).
    const fromSrv = () => availableRelease();
    const staged = () => stagedRelease();
    // srv is fetching it: nothing to click yet, and the version panel has the progress.
    const fetching = () => {
        const state = fromSrv() ? releaseDownload()?.state : undefined;
        return state === "downloading" || state === "unpacking";
    };
    // The panel is for a staged release, for the wait on agents after Restart now, and for the
    // restart that follows by itself: once the launcher has been asked the panel only says so,
    // since the restart can no longer be cancelled from here.
    // An upgrade that did not finish has its notice here too (a panel with Try again and Dismiss), staged release or not.
    const hasPanel = () => !!staged() || !!upgradeNotice();
    const [panelOpen, setPanelOpen] = createSignal(false);
    let chipRef: HTMLElement | undefined;
    // An upgrade that did not finish keeps the chip while no release is on offer (the check is behind, or offline): it reads
    // "Update failed" and opens the notice.
    const updaterStatus = () => (staged() ? "ready" : fromSrv() ? "available" : upgradeNotice() ? "error" : atoms.updaterStatusAtom());
    const updaterVersion = () => fromSrv()?.version ?? atoms.updaterVersionAtom();
    const clickable = () => updaterStatus() === "ready" || updaterStatus() === "available" || !!upgradeNotice();

    const handleClick = () => {
        // A release srv staged: What's new / Restart now / Later, and what a restart under way
        // waits for. A release srv found but did not stage: the version panel, which has the rest.
        // The click itself installs nothing: Restart now starts srv's wait, then the restart.
        if (hasPanel()) {
            setPanelOpen(!panelOpen());
            return;
        }
        if (fromSrv()) {
            openVersionPanel();
            return;
        }
        if (clickable()) {
            getApi().installAppUpdate();
        }
    };

    const color = () => colorFor(updaterStatus(), stagedUrgency());
    const label = () => labelFor(updaterStatus(), updaterVersion(), staged()?.state === "restarting");

    return (
        <Show when={!serverCapIs("update.who", "cloud") && !fetching() && updaterStatus() !== "up-to-date" && updaterStatus() !== "checking" && iconFor(updaterStatus()) !== null}>
            {/* A button while there is something to do (a release to get or a restart to make), so Tab reaches it;
                a plain readout otherwise. */}
            <Dynamic
                component={clickable() ? StatusChip : "div"}
                ref={(el: HTMLElement) => {
                    chipRef = el;
                }}
                class={clickable() ? undefined : "status-bar-item"}
                // Read when clicked, not when the chip is built: a read here would tie the whole chip and its
                // panel to every status srv sends, and each one (every couple of seconds while a restart waits)
                // would build them again, so the open panel blinked.
                onClick={() => {
                    if (clickable()) handleClick();
                }}
                // A chip with a panel (a staged release) has no tip: its label says it, and a tip already
                // showing under the pointer would stay drawn over the panel's buttons once it opens.
                // Screen readers still get the sentence, as the description.
                data-tip={hasPanel() ? undefined : tipFor(!!staged(), !!fromSrv(), clickable())}
                aria-label={t("updateStatus.aria", { label: label() })}
                aria-description={hasPanel() ? tipFor(true, !!fromSrv(), clickable(), staged()?.state === "restarting") : undefined}
                aria-haspopup={hasPanel() ? "dialog" : undefined}
                aria-expanded={hasPanel() ? panelOpen() : undefined}
            >
                <span class="status-icon" style={{ color: color() ?? undefined }}>
                    {iconFor(updaterStatus())}
                </span>
                <span style={{ color: color() ?? undefined }}>{label()}</span>
            </Dynamic>
            <Show when={panelOpen() && hasPanel()}>
                <Show when={staged()} fallback={<UpgradeNoticePopover anchor={chipRef} onClose={() => setPanelOpen(false)} />}>
                    <RestartToUpdatePopover anchor={chipRef} onClose={() => setPanelOpen(false)} />
                </Show>
            </Show>
        </Show>
    );
};

UpdateStatus.displayName = "UpdateStatus";

export { UpdateStatus };
