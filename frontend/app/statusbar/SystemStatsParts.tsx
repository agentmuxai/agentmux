// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The status bar's system readouts, the views: the GPU, memory, page file, network and disk I/O readouts of a
// reading from SystemStatsState.ts. (The CPU and Disk buttons, which open the panels, stay in SystemStats.tsx.)

import { Button } from "@/app/element/ui";
import { t } from "@/app/i18n/i18n";
import { Show, type JSX } from "solid-js";
import { gpuColor } from "./gpu-format";
import { closeGpuPanel, gpuPanelAnchor, toggleGpuPanel } from "./gpu-panel-state";
import { GpuPanel } from "./GpuPanel";
import type { SysStats } from "./SystemStatsState";
import { sharedUiBusy } from "./ui-busy";
import { Tint } from "./StatusTint";

function formatMemBytes(gb: number): string {
    if (gb >= 1) return `${gb.toFixed(1)}G`;
    const mb = gb * 1024;
    return `${Math.round(mb)}M`;
}

/** The same, whole units, for a bar that is short of room ("11G/32G"). */
function formatMemShort(gb: number): string {
    return gb >= 1 ? `${Math.round(gb)}G` : formatMemBytes(gb);
}

/** A memory figure in both forms; StatusBar.scss shows the short one once the bar is short of room (status-bar-fit.ts). */
function MemFigure(props: { used: number; total: number; field: string }): JSX.Element {
    return (
        <>
            <span class="stat-long">
                <Tint field={props.field} text={`${formatMemBytes(props.used)}/${formatMemBytes(props.total)}`} />
            </span>
            <span class="stat-short">
                <Tint field={props.field} text={`${formatMemShort(props.used)}/${formatMemShort(props.total)}`} />
            </span>
        </>
    );
}

function formatRate(mbps: number): string {
    if (mbps >= 1000) return `${(mbps / 1024).toFixed(1)}G`;
    if (mbps >= 1) return `${mbps.toFixed(1)}M`;
    const kbps = mbps * 1024;
    if (kbps >= 1) return `${Math.round(kbps)}K`;
    return "0K";
}

function memColor(used: number, total: number): string {
    if (total <= 0) return "var(--secondary-text-color)";
    if (used / total > 0.9) return "var(--warning-text-color)";
    return "var(--secondary-text-color)";
}

function commitColor(used: number, total: number): string {
    if (total <= 0) return "var(--secondary-text-color)";
    const ratio = used / total;
    if (ratio > 0.95) return "var(--error-text-color)";
    if (ratio > 0.85) return "var(--warning-text-color)";
    return "var(--secondary-text-color)";
}

type Reading = { s: () => SysStats };

/**
 * The GPU's use, as a meter beside CPU and Mem, with its separator: the busiest adapter's, from srv's one GPU sampler
 * (`gpu` and `gpu:mem` of the sysinfo event). It is absent while nothing can be read, never 0%. A click opens the
 * GPU panel; the label turns the warning colour at 90% use or 90% memory.
 */
export function GpuReadout(props: Reading): JSX.Element {
    const s = props.s;
    let ref: HTMLButtonElement | undefined;
    const open = () => ref != null && gpuPanelAnchor() === ref;
    return (
        <Show when={s().gpu != null}>
            <span class="stat-separator">|</span>
            <Button
                variant="chrome"
                ref={ref}
                class="stat-mono stat-gpu stat-gpu-button"
                style={{ color: gpuColor(s().gpu, s().gpuMem) }}
                data-tip={s().gpuMem != null ? t("gpuMeter.tip", { mem: Math.round(s().gpuMem!) }) : t("gpuMeter.tipNoMem")}
                aria-label={t("gpuMeter.aria")}
                aria-haspopup="dialog"
                aria-expanded={open()}
                onClick={() => ref && toggleGpuPanel(ref)}
            >
                <Tint field="gpu" text={`${t("gpuMeter.label")} ${Math.round(s().gpu!)}%`} />
            </Button>
            <Show when={open()}>
                <GpuPanel anchor={ref} uiBusy={sharedUiBusy()()} onClose={closeGpuPanel} />
            </Show>
        </Show>
    );
}

/** Memory used and total, then, while there is a commit total, the page file's. */
export function MemReadouts(props: Reading): JSX.Element {
    const s = props.s;
    return (
        <>
            <span class="stat-separator">|</span>
            <span
                class="stat-mono stat-mem"
                style={{ color: memColor(s().memUsed, s().memTotal) }}
                data-tip={t("systemStats.memTip")}
                aria-label={t("systemStats.memAria")}
            >
                <Tint field="mem" text={t("systemStats.mem")} /> <MemFigure field="mem" used={s().memUsed} total={s().memTotal} />
            </span>
            <Show when={s().commitTotal > 0}>
                <span class="stat-separator">|</span>
                <span
                    class="stat-mono stat-commit"
                    style={{ color: commitColor(s().commitUsed, s().commitTotal) }}
                    data-tip={t("systemStats.commitTip")}
                    aria-label={t("systemStats.commitAria")}
                >
                    <Tint field="pf" text={t("systemStats.commit")} /> <MemFigure field="pf" used={s().commitUsed} total={s().commitTotal} />
                </span>
            </Show>
        </>
    );
}

/** The network and disk I/O rates. */
export function RateReadouts(props: Reading): JSX.Element {
    const s = props.s;
    return (
        <>
            {/* Network indicator stays mounted even at 0/0 so the user
                can glance at the bar and see "nothing going in or out",
                instead of wondering whether the widget broke. Zero
                state is visually muted via CSS. Per
                SPEC_STATUSBAR_TOKEN_USAGE_2026_04_24.md §4.3. */}
            <span class="stat-separator">|</span>
            <span
                class="stat-mono stat-net"
                classList={{ "stat-idle": s().netSent === 0 && s().netRecv === 0 }}
                data-tip={t("systemStats.netTip")}
                aria-label={t("systemStats.netAria")}
            >
                <span class="sb" data-field="net">
                    <span class="stat-disk-arrow sb-l">↑</span>
                </span>
                <Tint field="net" text={formatRate(s().netSent)} />{" "}
                <span class="sb" data-field="net">
                    <span class="stat-disk-arrow sb-l">↓</span>
                </span>
                <Tint field="net" text={formatRate(s().netRecv)} />
            </span>
            {/* Disk I/O stays mounted even at 0/0 so the bar's layout
                is stable — matches the network widget's always-visible
                treatment (§4.3 of SPEC_STATUSBAR_TOKEN_USAGE).
                Windows note: sysinfo currently reports disk read/write
                as zero; readout will show muted `R0K W0K` until that's
                addressed. Preferable to a missing widget. */}
            <span class="stat-separator">|</span>
            <span
                class="stat-mono stat-disk"
                classList={{ "stat-idle": s().diskRead === 0 && s().diskWrite === 0 }}
                data-tip={t("systemStats.ioTip")}
                aria-label={t("systemStats.ioAria")}
            >
                <span class="sb stat-label" data-field="io">
                    <span class="stat-disk-arrow sb-l">{t("systemStats.read")}</span>
                </span>
                <Tint field="io" text={formatRate(s().diskRead)} />{" "}
                <span class="sb stat-label" data-field="io">
                    <span class="stat-disk-arrow sb-l">{t("systemStats.write")}</span>
                </span>
                <Tint field="io" text={formatRate(s().diskWrite)} />
            </span>
        </>
    );
}
