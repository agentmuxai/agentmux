// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { atoms, backendDeathInfoAtom, getApi, setBackendStatusAtom, termRendererAtom } from "@/store/global";
import { setRestartInProgress } from "@/store/backendStatus";
import { onMuxEvent } from "@/app/store/mps";
import { WpsEvent } from "@/app/store/mps-events";
import { getGpuInfo } from "@/util/gpuutil";
import { Accessor, createEffect, createSignal, onCleanup, onMount, Show, type JSX } from "solid-js";
import { AnchoredPopover, type PopoverAnchor } from "@/app/element/anchored-popover";
import { tip } from "@/app/element/tip";
import { formatUptime, formatUptimeCompact, liveUptimeSecs as liveUptimeAt, publishUptime, resolveUptimeSecs } from "./backend-uptime";
import { useBackendPanelWidth } from "./use-backend-panel-width";
import { Button } from "@/app/element/ui";
import { healthSignals, startHealthSignals, worstHealthLevel } from "@/app/store/health-signals";
import { healthLabel } from "@/app/store/health-signals-text";
import { HealthNotices } from "./HealthNotices";
import { RecentIncidents } from "./RecentIncidents";
import { hasOpenIncident } from "@/app/init/incidents";
import { t } from "@/app/i18n/i18n";
import { statusDotColor, statusDotTip } from "./backend-dot";
import { StatusChip } from "./StatusChip";

/** The chip's one tooltip. The uptime text is inside the chip, so it does not carry its own hover tip. */
function chipTip(labels: string[], status: string | null, secs: number | null): string {
    const uptime = status === "running" && secs != null ? formatUptime(secs) : null;
    return statusDotTip(labels, uptime);
}

function gpuColor(c: ReturnType<typeof getGpuInfo>["classification"]): string {
    switch (c) {
        case "hardware":
            return "var(--accent-color)";
        case "software":
            return "var(--warning-text-color)";
        default:
            return "var(--error-text-color)";
    }
}

/** The tooltip's words while a recovery notice is open. */
const RECOVERED_LABEL = "recovered from a problem, see Recent incidents";

type BackendInfo = {
    pid?: number;
    started_at?: string;
    web_endpoint?: string;
    version: string;
};

interface BackendStatusPanelProps {
    /** The status bar trigger. */
    anchor: PopoverAnchor;
    onClose: () => void;
    backendInfo: Accessor<BackendInfo | null>;
    uptimeSecs: Accessor<number | null>;
    restarting: Accessor<boolean>;
    onRestart: () => void;
    gpu: ReturnType<typeof getGpuInfo>;
}

/** The uptime row. The precise duration is the tooltip; the row shows the short form. */
function UptimeRow(props: { secs: number }): JSX.Element {
    return (
        <div class="status-bar-popover-row">
            <span class="status-bar-popover-label">{t("backendStatus.uptime")}</span>
            <span {...tip(formatUptime(props.secs))}>{formatUptimeCompact(props.secs)}</span>
        </div>
    );
}

/**
 * The actual popover content, split out from `BackendStatus` so it mounts
 * (and unmounts) only while open: AnchoredPopover's positioning, dismiss
 * and airspace cut run for the panel's own lifetime, not the always-mounted
 * trigger's. Spec: SPEC_STATUS_BAR_POPOVER_AIRSPACE_CLIP_2026_08_17.md
 */
const BackendStatusPanel = (props: BackendStatusPanelProps): JSX.Element => {
    const backendStatus = atoms.backendStatusAtom;
    const backendInfo = props.backendInfo;
    const color = () => statusDotColor(backendStatus(), worstHealthLevel());

    // Opens upward, left-aligned to the status dot; positioning, zoom, dismiss and the airspace cut are AnchoredPopover's.
    const panelWidth = useBackendPanelWidth();

    return (
        <AnchoredPopover
            anchor={props.anchor}
            placement="top-start"
            fitHeight
            onDismiss={props.onClose}
            class="status-bar-popover"
            role="dialog"
            aria-label={t("backendStatus.aria")}
            style={{ width: `${panelWidth()}px` }}
        >
            <HealthNotices />
            <RecentIncidents />
            <div class="status-bar-popover-row">
                <span class="status-bar-popover-label">{t("backendStatus.status")}</span>
                <span style={{ color: color() }}>{backendStatus()}</span>
            </div>
            <Show when={backendInfo()?.pid}>
                <div class="status-bar-popover-row">
                    <span class="status-bar-popover-label">{t("backendStatus.pid")}</span>
                    <span>{backendInfo().pid}</span>
                </div>
            </Show>
            <Show when={props.uptimeSecs() != null}>
                <UptimeRow secs={props.uptimeSecs() ?? 0} />
            </Show>
            <Show when={backendInfo()?.web_endpoint}>
                <div class="status-bar-popover-row">
                    <span class="status-bar-popover-label">{t("backendStatus.endpoint")}</span>
                    <span class="status-bar-popover-mono">{backendInfo().web_endpoint}</span>
                </div>
            </Show>
            {/* No separate "Version" row here — the srv version always
                matches the app version already shown in the Instance panel
                (v{about().version} in the status bar's bottom-right chip),
                since both ship from the same workspace release. */}
            {/* GPU / WebGL rendering — enabled/disabled + driver info.
                Surfaces the silent DOM-renderer fallback when the GPU
                process is unavailable. */}
            <div class="status-bar-popover-divider" />
            <div class="status-bar-popover-section-title">{t("backendStatus.gpu")}</div>
            <div class="status-bar-popover-row">
                <span class="status-bar-popover-label">{t("backendStatus.status")}</span>
                <span style={{ color: gpuColor(props.gpu.classification) }}>
                    {props.gpu.classification === "unavailable"
                        ? t("backendStatus.gpuDisabled")
                        : props.gpu.classification === "software"
                            ? t("backendStatus.gpuSoftware")
                            : t("backendStatus.gpuHardware")}
                </span>
            </div>
            <Show when={props.gpu.webgl}>
                <div class="status-bar-popover-row">
                    <span class="status-bar-popover-label">{t("backendStatus.webgl")}</span>
                    <span>{props.gpu.webgl2 ? "2.0" : "1.0"}</span>
                </div>
            </Show>
            <Show when={props.gpu.renderer}>
                <div class="status-bar-popover-row">
                    <span class="status-bar-popover-label">{t("backendStatus.driver")}</span>
                    <span class="status-bar-popover-mono">{props.gpu.renderer}</span>
                </div>
            </Show>
            <Show when={props.gpu.vendor}>
                <div class="status-bar-popover-row">
                    <span class="status-bar-popover-label">{t("backendStatus.vendor")}</span>
                    <span class="status-bar-popover-mono">{props.gpu.vendor}</span>
                </div>
            </Show>
            <Show when={termRendererAtom() != null}>
                <div class="status-bar-popover-row">
                    <span class="status-bar-popover-label">{t("backendStatus.terminal")}</span>
                    <span style={{ color: termRendererAtom() === "webgl" ? "var(--accent-color)" : "var(--warning-text-color)" }}>
                        {termRendererAtom() === "webgl" ? t("backendStatus.termWebgl") : t("backendStatus.termDom")}
                    </span>
                </div>
            </Show>
            <Show when={backendStatus() === "crashed" && backendDeathInfoAtom() != null}>
                <div class="status-bar-popover-divider" />
                <div class="status-bar-popover-row">
                    <span class="status-bar-popover-label">{t("backendStatus.diedAt")}</span>
                    <span>{new Date(backendDeathInfoAtom()!.died_at).toLocaleTimeString()}</span>
                </div>
                <Show when={backendDeathInfoAtom()!.uptime_secs != null}>
                    <div class="status-bar-popover-row">
                        <span class="status-bar-popover-label">{t("backendStatus.wasUp")}</span>
                        <span>{formatUptime(backendDeathInfoAtom()!.uptime_secs!)}</span>
                    </div>
                </Show>
                <Show when={backendDeathInfoAtom()!.code != null}>
                    <div class="status-bar-popover-row">
                        <span class="status-bar-popover-label">{t("backendStatus.exitCode")}</span>
                        <span class="status-bar-popover-mono">{backendDeathInfoAtom()!.code}</span>
                    </div>
                </Show>
                <Show when={backendDeathInfoAtom()!.signal != null}>
                    <div class="status-bar-popover-row">
                        <span class="status-bar-popover-label">{t("backendStatus.signal")}</span>
                        <span class="status-bar-popover-mono">{backendDeathInfoAtom()!.signal}</span>
                    </div>
                </Show>
                <div class="status-bar-popover-divider" />
                <div class="status-bar-popover-row">
                    <Button
                        density="compact"
                        tone="danger"
                        class="status-bar-restart-btn"
                        disabled={props.restarting()}
                        onClick={props.onRestart}
                    >
                        {props.restarting() ? t("backendStatus.restarting") : t("backendStatus.restart")}
                    </Button>
                </div>
            </Show>
        </AnchoredPopover>
    );
};

BackendStatusPanel.displayName = "BackendStatusPanel";

/** The backend's uptime, kept out of the chip component: the published sample the bar shows, and the live
 *  value derived from it (sample plus monotonic time since receipt, frozen while the backend is not
 *  running) that a tip reads at hover time. */
function useBackendUptime(
    backendStatus: Accessor<string | null>,
    setBackendInfo: (next: BackendInfo | null) => void,
): { uptimeSecs: Accessor<number | null>; liveUptimeSecs: Accessor<number | null> } {
    const [startedAt, setStartedAt] = createSignal<number | null>(null);
    const [uptimeSample, setUptimeSample] = createSignal<{ secs: number; atMonoMs: number } | null>(null);
    const uptimeSecs = () => uptimeSample()?.secs ?? null;
    const liveUptimeSecs = () => {
        const sample = uptimeSample();
        return sample
            ? liveUptimeAt(sample.secs, sample.atMonoMs, performance.now(), backendStatus() === "running")
            : null;
    };

    // Fetch started_at when backend becomes running
    createEffect(() => {
        const status = backendStatus();
        if (status === "running" && startedAt() == null) {
            getApi().getBackendInfo().then((info) => {
                setBackendInfo(info);
                if (info?.started_at) {
                    setStartedAt(new Date(info.started_at).getTime());
                }
            }).catch(() => {});
        }
    });

    // Drive uptime from the sysinfo event so all windows update in sync — every window receives the same tick
    // and shows the same integer, eliminating phase drift. The value comes from srv's MONOTONIC `uptime_secs`,
    // not from subtracting the event's wall-clock `ts` from the host's `started_at` stamp: two independent
    // wall-clock reads spanning the backend's whole lifetime go negative under any backwards clock step (NTP
    // correction, manual set, VM resume). `ts` is still passed as a clamped fallback for a payload that
    // predates the field. Receipt is stamped with `performance.now()` too, so the live value derived from the
    // sample is immune to wall-clock steps as well.
    onMount(() => {
        const unsub = onMuxEvent(WpsEvent.SysInfo, (data) => {
                const resolved = resolveUptimeSecs(data?.uptime_secs, data?.ts, startedAt());
                const next = publishUptime(uptimeSecs(), resolved);
                if (next != null) setUptimeSample({ secs: next, atMonoMs: performance.now() });
            }, "local");
        onCleanup(() => unsub?.());
    });

    return { uptimeSecs, liveUptimeSecs };
}

const BackendStatus = (): JSX.Element => {
    const backendStatus = atoms.backendStatusAtom;
    const [popoverOpen, setPopoverOpen] = createSignal(false);
    const [restarting, setRestarting] = createSignal(false);
    // Bumped when the chip is hovered or focused, so the tip text is derived from the live uptime at that
    // moment rather than from whenever the chip last rendered (the published sample changes once a minute).
    const [tipEpoch, setTipEpoch] = createSignal(0);

    const handleRestart = () => {
        setRestarting(true);
        setRestartInProgress(true); // suppress backend-terminated → crashed during restart
        setBackendStatusAtom("connecting");
        setPopoverOpen(false);
        getApi().restartBackend().catch((e: unknown) => {
            console.error("[BackendStatus] restart failed:", e);
            setRestartInProgress(false); // clear flag — restart failed, allow future crash events
            setBackendStatusAtom("crashed");
        }).finally(() => {
            setRestarting(false);
        });
    };

    const [backendInfo, setBackendInfo] = createSignal<BackendInfo | null>(null);
    const { uptimeSecs, liveUptimeSecs } = useBackendUptime(backendStatus, setBackendInfo);
    let triggerRef: HTMLButtonElement | undefined;
    const gpu = getGpuInfo(); // WebGL/GPU capability — static for the renderer process

    onMount(() => onCleanup(startHealthSignals()));

    const icon = () => {
        switch (backendStatus()) {
            case "running": return "●";
            case "connecting": return "◌";
            case "crashed": return "●";
            default: return null;
        }
    };

    const color = () => statusDotColor(backendStatus(), worstHealthLevel());
    const healthLabels = () => healthSignals().map((s) => healthLabel(s.kind, s.payload));
    const tipLabels = () => (hasOpenIncident() ? [...healthLabels(), RECOVERED_LABEL] : healthLabels());
    const chipTipNow = () => {
        tipEpoch();
        return chipTip(tipLabels(), backendStatus(), liveUptimeSecs());
    };

    const iconSpin = () => backendStatus() === "connecting";

    const handleClick = async () => {
        if (popoverOpen()) {
            setPopoverOpen(false);
            return;
        }
        try {
            const info = await getApi().getBackendInfo();
            setBackendInfo(info);
        } catch {
            setBackendInfo(null);
        }
        setPopoverOpen(true);
    };

    return (
        <Show when={backendStatus() !== null && icon() !== null}>
            <StatusChip
                ref={(el) => { triggerRef = el; }}
                data-tip={chipTipNow()}
                aria-label={chipTipNow()}
                aria-haspopup="dialog"
                aria-expanded={popoverOpen()}
                onMouseEnter={() => setTipEpoch((n) => n + 1)}
                onFocus={() => setTipEpoch((n) => n + 1)}
                onClick={handleClick}
            >
                {/* Says a new signal aloud, as the old banner did; nothing visible. */}
                <span class="status-bar-sr-only" aria-live="polite">
                    {healthLabels().join(", ")}
                </span>
                <span class={`status-icon${iconSpin() ? " status-icon-spin" : ""}`} style={{ color: color() }}>
                    {icon()}
                </span>
                <Show when={backendStatus() === "running" && uptimeSecs() != null}>
                    <span class="stat-mono stat-uptime">
                        {formatUptimeCompact(uptimeSecs() ?? 0)}
                    </span>
                </Show>
                {/* A recovery notice is still open (spec §4.3); the dot keeps its colour. */}
                <Show when={hasOpenIncident()}>
                    <span class="stat-incident-marker" aria-hidden="true">ⓘ</span>
                </Show>
                <Show when={backendStatus() === "connecting"}>
                    <span style={{ color: color() }}>{t("backendStatus.connecting")}</span>
                </Show>
                <Show when={backendStatus() === "crashed"}>
                    <span style={{ color: color() }}>{t("backendStatus.offline")}</span>
                </Show>
            </StatusChip>
            <Show when={popoverOpen()}>
                <BackendStatusPanel
                    anchor={triggerRef}
                    onClose={() => setPopoverOpen(false)}
                    backendInfo={backendInfo}
                    uptimeSecs={liveUptimeSecs}
                    restarting={restarting}
                    onRestart={handleRestart}
                    gpu={gpu}
                />
            </Show>
        </Show>
    );
};

BackendStatus.displayName = "BackendStatus";

export { BackendStatus };
