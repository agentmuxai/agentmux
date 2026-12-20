// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { useWidthFit } from "@/app/element/width-fit";
import { chromeZoomAtom } from "@/app/store/chrome-zoom";
import { getApi, windowCountAtom, backendStatusAtom, isDev } from "@/store/global";
import { createSignal, For, onCleanup, onMount, Show, type JSX } from "solid-js";
import { BackendStatus } from "./BackendStatus";
import { ChatStatus } from "./ChatStatus";
import { ConfigStatus } from "./ConfigStatus";
import { DreamsStatus } from "./DreamsStatus";
import { dreamsPulse } from "./dreams-pulse";
import { ConnectivityIndicator } from "./ConnectivityIndicator";
import { BrowserPauseAllStatus } from "./BrowserPauseAllStatus";
import { DebugAttachStatus } from "./DebugAttachStatus";
import { FloaterStatus } from "./FloaterStatus";
import { GpuStatus } from "./GpuStatus";
import { HostPopover } from "./HostPopover";
import { ViewingStatus } from "./ViewingStatus";
import { InstancePanel } from "./InstancePanel";
import { SummaryPartStatus, type BarPart } from "./SummaryStatus";
import { LastSoundStatus } from "./LastSoundStatus";
import { WaitingLedStatus } from "./WaitingLedStatus";
import { WorkspaceStopStatus } from "./WorkspaceStopStatus";
import { sharedUiBusyAlert } from "./ui-busy";
import { ambientFailingCount } from "@/app/store/ambient-health";
import { barOverrun, FIT_TIERS, NOTIFICATIONS_ID, slotDropAt, type DropAt } from "./status-bar-fit";
import { openNotices } from "@/app/notification/notices";
import { historyBadge } from "./notification-history-view";
import { NotificationsStatus } from "./NotificationsStatus";
import { useRowEdges } from "./status-bar-row-edges";
import { MultiInputStatus } from "./MultiInputStatus";
import { MuxBusIndicator } from "./MuxBusIndicator";
import { registerStatusBarItem, statusBarItems, type StatusBarItem } from "./status-bar-registry";
import { StatusBarTip } from "./StatusBarTip";
import { SystemStats } from "./SystemStats";
import { HistoryUsageIndicator } from "./HistoryUsageIndicator";
import { TokenUsageIndicator } from "./TokenUsageIndicator";
import { UpdateStatus } from "./UpdateStatus";
import { VersionSkewStatus } from "./VersionSkewStatus";
import { SharedFolderStatus } from "./SharedFolderStatus";
import { t } from "@/app/i18n/i18n";
import "./StatusBar.scss";

/** The version chip at the right end of the status bar, and the instance
 *  panel it opens. */
const VersionChip = (): JSX.Element => {
    const version = getApi().getAboutModalDetails()?.version ?? "";
    const windowCount = windowCountAtom;

    // The chip is the button, or the offline span while the backend is down.
    // The instance panel anchors to whichever is showing ("Open Maintenance"
    // can open it while the backend is down).
    let versionRef: HTMLElement | undefined;
    const [panelOpen, setPanelOpen] = createSignal(false);

    // BackendStatus dot can request the version panel to open (e.g. "Open Maintenance ↗").
    onMount(() => {
        const handler = () => setPanelOpen(true);
        window.addEventListener("agentmux:open-version-panel", handler);
        onCleanup(() => window.removeEventListener("agentmux:open-version-panel", handler));
    });

    return (
        <>
            <Show when={version}>
                <Show
                    when={backendStatusAtom() !== "crashed"}
                    fallback={
                        <span
                            ref={(el) => { versionRef = el; }}
                            class="status-version status-version-offline"
                            data-tip={t("statusVersion.offline")}
                            aria-label={t("statusVersion.offline")}
                        >
                            {t("versionTag.v", { version })}
                            <Show when={isDev()}>
                                <span class="status-version-dev">{t("versionTag.dev")}</span>
                            </Show>
                        </span>
                    }
                >
                    <button
                        ref={(el) => { versionRef = el; }}
                        type="button"
                        class="status-version clickable"
                        onClick={() => setPanelOpen(!panelOpen())}
                        data-tip={t("statusVersion.tip")}
                        aria-label={t("statusVersion.aria")}
                        aria-haspopup="dialog"
                        aria-expanded={panelOpen()}
                    >
                        {t("versionTag.v", { version })}
                        <Show when={isDev()}>
                            <span class="status-version-dev">{t("versionTag.dev")}</span>
                        </Show>
                        <Show when={windowCount() > 1}>
                            <span class="instance-num"> ({windowCount()})</span>
                        </Show>
                    </button>
                </Show>
            </Show>
            <Show when={panelOpen()}>
                <InstancePanel anchor={versionRef} onClose={() => setPanelOpen(false)} />
            </Show>
        </>
    );
};

let builtinsRegistered = false;

/** Which fit tier hides each of AgentMux's items in a bar too narrow even for its rows (the rest stay: the backend dot,
 *  update and version notices). The bar wraps onto a second row, and a third, before any of these goes. Higher tiers
 *  hide more; before it goes, system-stats sheds its readouts in StatusBar.scss. */
const DROP_AT: Record<string, DropAt | undefined> = {
    gpu: 2,
    "history-usage": 2,
    "token-usage": 2,
    // The first to go, at a tier of its own: it comes and goes on its own, so it never takes another readout with it.
    "last-sound": 0,
    "browser-pause-all": 3,
    // Kept longer than the readouts: while it shows, an agent is reading this instance and the person must be able to see and end it.
    "debug-attach": 3,
    // A count that asks for the person: kept longer than the readouts, shed before the network indicators.
    chat: 3,
    // Quiet unless a dream runs or a retirement counts down; while one counts down it is kept (slotDropAt), as a countdown has a veto.
    dreams: 3,
    "multi-input": 3,
    config: 3,
    host: 3,
    // One icon for each floating pane: past the readouts that matter more, before the network indicators go.
    floaters: 3,
    connectivity: 4,
    muxbus: 4,
    "system-stats": 4,
};


/** A widget's item goes before AgentMux's own readouts do. */
const WIDGET_DROP_AT = 2;

/** The nine summary part items, at explicit orders 300–380 (not nine steps of 100, which would push chat off 400). */
function registerSummaryPartSlots(): void {
    const slots: { id: string; part: BarPart; order: number; dropAt?: DropAt }[] = [
        { id: "summary-agents", part: "agents", order: 300, dropAt: 2 },
        { id: "summary-asks", part: "asks", order: 310 },
        { id: "summary-browser", part: "browser", order: 320 },
        { id: "summary-vault", part: "vault", order: 330 },
        { id: "summary-signedout", part: "signedout", order: 340 },
        { id: "summary-quota", part: "quota", order: 350 },
        { id: "summary-held", part: "held", order: 360 },
        { id: "summary-tasks", part: "tasks", order: 370 },
        { id: "summary-ended", part: "ended", order: 380, dropAt: 2 },
    ];
    for (const slot of slots) {
        registerStatusBarItem({
            id: `agentmux:${slot.id}`,
            side: "right",
            order: slot.order,
            render: () => <SummaryPartStatus part={slot.part} />,
            dropAt: slot.dropAt,
        });
    }
}

/** AgentMux's own items, in the status bar registry. Widgets add theirs
 *  there too (`widget-contributions.tsx`). */
function registerBuiltinStatusBarItems(): void {
    if (builtinsRegistered) return;
    builtinsRegistered = true;
    const builtins: [string, "left" | "right", () => JSX.Element][] = [
        ["backend", "left", () => <BackendStatus />],
        ["system-stats", "left", () => <SystemStats />],
        ["gpu", "left", () => <GpuStatus />],
        ["last-sound", "right", () => <LastSoundStatus />],
        // The LED of the waiting chime: no drop tier, so a narrow bar keeps it while it shows (it shows only while something waits).
        ["waiting-led", "right", () => <WaitingLedStatus />],
        // Chat stays at 400, after the summary part items at orders 300–380.
        ["chat", "right", () => <ChatStatus />],
        ["dreams", "right", () => <DreamsStatus />],
        ["workspace-stop", "right", () => <WorkspaceStopStatus />],
        ["browser-pause-all", "right", () => <BrowserPauseAllStatus />],
        // An agent attached read-only to read this instance's timings: shown only while one is, with the person's Stop.
        ["debug-attach", "right", () => <DebugAttachStatus />],
        ["multi-input", "right", () => <MultiInputStatus />],
        ["history-usage", "right", () => <HistoryUsageIndicator />],
        ["token-usage", "right", () => <TokenUsageIndicator />],
        ["config", "right", () => <ConfigStatus />],
        ["connectivity", "right", () => <ConnectivityIndicator />],
        ["muxbus", "right", () => <MuxBusIndicator />],
        ["floaters", "right", () => <FloaterStatus />],
        ["version-skew", "right", () => <VersionSkewStatus />],
        ["shared-folder", "right", () => <SharedFolderStatus />],
        ["update", "right", () => <UpdateStatus />],
        // Who is watching this computer's agents: no drop tier, so a narrow bar keeps it (it is the one place that says so).
        ["viewing", "right", () => <ViewingStatus />],
        ["host", "right", () => <HostPopover />],
        ["version", "right", () => <VersionChip />],
    ];
    // The bell sits before the agents item (order 300) of the summary, so the two groups read as what happened, then what waits.
    registerStatusBarItem({ id: NOTIFICATIONS_ID, side: "right", order: 290, render: () => <NotificationsStatus />, dropAt: 3 });
    registerSummaryPartSlots();
    const next = { left: 0, right: 0 };
    for (const [id, side, render] of builtins) {
        // The summary part items occupy orders 300–380 on the right; the right items after them resume at 400.
        if (side === "right" && next.right === 200) next.right = 300;
        next[side] += 100;
        registerStatusBarItem({ id: `agentmux:${id}`, side, order: next[side], render, dropAt: DROP_AT[id] });
    }
}

const StatusBar = (): JSX.Element => {
    registerBuiltinStatusBarItems();
    // The Graphics item is kept while this window's page is busy: its red colour is the only place that says so.
    const busyAlert = sharedUiBusyAlert();
    let barRef: HTMLDivElement | undefined;
    // Latched: once a value's length has put the bar on a second row, it stays there until the window's width or the
    // chrome zoom changes (width-fit.ts), so a value at the border does not flip the bar between one row and two.
    useWidthFit(() => barRef, FIT_TIERS, (el) => [...el.querySelectorAll(".status-bar-flow, .status-bar-left, .status-bar-right")], chromeZoomAtom, barOverrun, true);
    // A separator that wrapping leaves at the end or start of a row is not drawn.
    useRowEdges(() => barRef);
    // The separator goes with its item, so a hidden item leaves none behind.
    const slot = (item: StatusBarItem, separated: boolean) => (
        <span
            class="status-bar-slot"
            data-drop-at={slotDropAt(
                item.id,
                item.dropAt ?? (item.id.startsWith("agentmux:") ? undefined : WIDGET_DROP_AT),
                ambientFailingCount() > 0,
                busyAlert(),
                dreamsPulse().retiring > 0,
                historyBadge().unread + openNotices().length > 0
            )}
        >
            <Show when={separated}>
                <span class="stat-separator">|</span>
            </Show>
            {item.render()}
        </span>
    );
    return (
        <div class="status-bar" data-toast-avoid data-theme-scope ref={barRef}>
            <div class="status-bar-flow">
                <div class="status-bar-left">
                    <For each={statusBarItems("left")}>{(item, i) => slot(item, i() > 0)}</For>
                </div>
                <div class="status-bar-center" />
                <div class="status-bar-right">
                    <For each={statusBarItems("right")}>{(item) => slot(item, false)}</For>
                </div>
            </div>
            <StatusBarTip />
        </div>
    );
};

StatusBar.displayName = "StatusBar";

export { StatusBar };
