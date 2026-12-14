// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// The Agents view's history: the selected entry's CPU and memory over the last
// 10 minutes, as two small charts (two measures, two scales: never one chart
// with two y-axes), each a line over a faint area, with a crosshair and
// tooltip under the pointer (SPEC_TOWER_AGENT_CENTRIC_VIEWS_2026_10_08.md
// §3.1, §5.5). CPU is in the agent's colour, as its rail sparkline, else the
// theme's CPU colour; Memory is always the theme's memory colour, so the two
// read apart (SPEC_TOWER_THEME_SURFACE_AND_COLOR_2026_10_17.md §5.3). Kept in the pane
// only; reopening starts empty.

import { createMemo, createSignal, For, type JSX, Show } from "solid-js";
import { t } from "@/app/i18n/i18n";
import type { HistoryPoint } from "./tower-model";
import { formatAgo, formatMem } from "./tower-util";

/** The window the charts show, ending at the latest sample. */
const WINDOW_MS = 10 * 60 * 1000;

/** "10 min", "1 hour". */
function windowWords(ms: number): string {
    const min = Math.round(ms / 60_000);
    return min === 60 ? t("tower.history.windowHour") : t("tower.history.windowMinutes", { count: min });
}

function windowLabel(ms: number): string {
    const min = Math.round(ms / 60_000);
    return min === 60 ? t("tower.history.labelHour") : t("tower.history.labelMin", { n: String(min) });
}
const W = 600;
const H = 48;

export interface Series {
    label: string;
    /** The value plotted, in the chart's own unit; absent where not known. */
    value: (p: HistoryPoint) => number | undefined;
    format: (v: number | undefined) => string;
    /** The top of the scale: at least this, so a quiet entry stays flat
     *  rather than magnifying noise. */
    floor: number;
    color: string;
}

export function HistoryCharts(props: {
    points: readonly HistoryPoint[];
    color?: string;
    /** CPU as a share of the whole machine. */
    cpuPercent: (fraction: number) => number;
    formatCpu: (fraction: number | undefined) => string;
}): JSX.Element {
    const series = (): Series[] => [
        {
            label: t("tower.view.memory"),
            value: (p) => p.mem,
            format: (v) => formatMem(v),
            floor: 64 * 1024 * 1024,
            color: "var(--sysinfo-mem-color)",
        },
        {
            label: t("tower.view.cpu"),
            value: (p) => (p.cpu == null ? undefined : props.cpuPercent(p.cpu)),
            // Back from percent to the pane's own CPU format.
            format: (v) => (v == null ? "—" : props.formatCpu(v / props.cpuPercent(1))),
            floor: 5,
            color: props.color ?? "var(--sysinfo-cpu-color)",
        },
    ];
    return (
        <Show when={props.points.length >= 2}>
            <div class="tower-history" data-testid="tower-history">
                <For each={series()}>{(s) => <Chart points={props.points} series={s} />}</For>
            </div>
        </Show>
    );
}

/** Where the tooltip sits: on the pointer's line, its own edge meeting the plot's edge at each end (the label is as far
 *  along itself as the line is along the plot), so it is never cut off, and it is centred on the line in the middle. */
function tipStyle(at: number): { left: string; transform: string } {
    const along = Math.min(1, Math.max(0, at / W));
    return { left: `${along * 100}%`, transform: `translate(-${along * 100}%, -100%)` };
}

/** The faint area under a line: the line closed down to the floor of the plot. */
function areaPath(pts: readonly { t: number }[], line: string, x: (t: number) => number): string {
    if (!pts.length) return "";
    return `${line}L${x(pts[pts.length - 1].t).toFixed(1)},${H}L${x(pts[0].t).toFixed(1)},${H}Z`;
}

/** What a screen reader says about a chart: the axis's own sentence, or the label, window, latest and peak. */
function chartAria(series: { label: string; format: (v: number) => string }, axis: { describe?: (latest: string, peak: string) => string } | undefined, latest: number, peak: number, windowMs: number): string {
    return (
        axis?.describe?.(series.format(latest), series.format(peak)) ??
        t("tower.history.aria", { label: series.label, window: windowWords(windowMs), now: series.format(latest), peak: series.format(peak) })
    );
}

export function Chart(props: {
    points: readonly HistoryPoint[];
    series: Series;
    /** How much of the points to draw, ending at the latest; the default is
     *  the Agents view's 10 minutes. */
    windowMs?: number;
    /** The long views' words: where the axis starts and ends, how a time reads in the tooltip, and the chart's
     *  description for a screen reader, given the latest and the peak as the series formats them. */
    axis?: {
        start: string;
        end: string;
        at: (t: number, end: number) => string;
        describe: (latest: string, peak: string) => string;
    };
}) {
    const windowMs = () => props.windowMs ?? WINDOW_MS;
    const end = () => props.points[props.points.length - 1]?.t ?? 0;
    const known = createMemo(() =>
        props.points
            .map((p) => ({ t: p.t, v: props.series.value(p) }))
            .filter((p): p is { t: number; v: number } => p.v != null && p.t >= end() - windowMs())
    );
    const top = createMemo(() => Math.max(props.series.floor, ...known().map((p) => p.v)) * 1.1);
    const x = (t: number) => ((t - (end() - windowMs())) / windowMs()) * W;
    const y = (v: number) => H - (v / top()) * (H - 2);
    const line = () =>
        known()
            .map((p, i) => `${i ? "L" : "M"}${x(p.t).toFixed(1)},${y(p.v).toFixed(1)}`)
            .join("");
    const area = () => areaPath(known(), line(), x);
    const latest = () => known()[known().length - 1]?.v;
    const peak = () => (known().length ? Math.max(...known().map((p) => p.v)) : undefined);
    const [hover, setHover] = createSignal<{ t: number; v: number } | null>(null);
    const onMove = (e: PointerEvent) => {
        const box = (e.currentTarget as HTMLElement).getBoundingClientRect();
        const at = end() - windowMs() + ((e.clientX - box.left) / Math.max(1, box.width)) * windowMs();
        let best: { t: number; v: number } | null = null;
        for (const p of known()) if (!best || Math.abs(p.t - at) < Math.abs(best.t - at)) best = p;
        setHover(best);
    };
    return (
        <div class="tower-chart">
            <div class="tower-chart-head">
                <span class="tower-chart-label">{props.series.label}</span>
                <span class="tower-num">{props.series.format(latest())}</span>
                <span class="tower-muted">{t("tower.history.peak", { value: props.series.format(peak()) })}</span>
            </div>
            <div
                class="tower-chart-plot"
                role="img"
                aria-label={chartAria(props.series, props.axis, latest(), peak(), windowMs())}
                onPointerMove={onMove}
                onPointerLeave={() => setHover(null)}
            >
                <svg viewBox={`0 0 ${W} ${H}`} preserveAspectRatio="none" aria-hidden="true">
                    <path class="tower-chart-area" d={area()} style={{ fill: props.series.color }} />
                    <path
                        class="tower-chart-line"
                        d={line()}
                        style={{ stroke: props.series.color }}
                        vector-effect="non-scaling-stroke"
                    />
                    <Show when={hover()}>
                        {(h) => (
                            <line
                                class="tower-chart-crosshair"
                                x1={x(h().t)}
                                x2={x(h().t)}
                                y1={0}
                                y2={H}
                                vector-effect="non-scaling-stroke"
                            />
                        )}
                    </Show>
                </svg>
                <Show when={hover()}>
                    {(h) => (
                        <div
                            class="tower-chart-tip"
                            data-testid="tower-chart-tip"
                            style={tipStyle(x(h().t))}
                        >
                            {props.axis ? props.axis.at(h().t, end()) : formatAgo(h().t, end())} · {props.series.format(h().v)}
                        </div>
                    )}
                </Show>
            </div>
            <div class="tower-chart-axis tower-muted">
                <span>{props.axis?.start ?? t("tower.history.ago", { window: windowLabel(windowMs()) })}</span>
                <span>{props.axis?.end ?? t("tower.history.now")}</span>
            </div>
        </div>
    );
}
