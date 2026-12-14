// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Sysinfo's area view: the machine one area at a time, or every area at once.
 *
 * - CPU, Memory, Disk or Network alone (`sysinfo-focus.tsx`), or Everything,
 *   every area. The control row and the table are the view's
 *   (`sysinfo-bar.tsx`, `sysinfo-view.tsx`), the same as the simple views'.
 * - Everything adds a tile per area (its value now, its low and high over the
 *   window, and a sparkline) over charts that share one time axis and one
 *   crosshair: CPU, every core as a heatmap, memory, and network and disk with
 *   what comes in above the axis and what goes out below.
 *
 * Only what is on screen is computed: the tiles' figures exist only in
 * Everything, and the table's only while the table is shown.
 *
 * docs/reports/REPORT_SYSINFO_REWRITE_AND_MODERN_MONITOR_2026_10_13.md section 5.3.
 */

import type { JSX } from "solid-js";
import { createMemo, For, Show } from "solid-js";
import { t } from "@/app/i18n/i18n";

import "./sysinfo-overview.scss";

import { formatValue, type SeriesSpec, yRange } from "./sysinfo-chart";
import { FocusView } from "./sysinfo-focus";
import { CoreHeatmap } from "./sysinfo-heatmap";
import {
    type AreaChoice,
    coreKeys,
    type FocusArea,
    formatGB,
    formatRate,
    mirroredRange,
    unitFormat,
    windowStats,
    type WindowStats,
} from "./sysinfo-overview-data";
import { TimeChart } from "./sysinfo-plot-lazy";
import { type DataItem, DefaultPlotMeta } from "./sysinfo-types";

const CPU = "var(--sysinfo-cpu-color)";
const MEM = "var(--sysinfo-mem-color)";
const IN = "var(--sysinfo-in-color)";
const OUT = "var(--sysinfo-out-color)";

const pct = (v: number) => formatValue(v, 0, "%");

type OverviewProps = {
    plotData: DataItem[];
    targetLen: number;
    intervalSecs: number;
    /** The area shown. */
    focus: AreaChoice;
    syncKey: string;
};

/** What the charts below the controls need. */
type ChartProps = { plotData: DataItem[]; targetLen: number; intervalSecs: number; syncKey: string };

type Stats = Record<"cpu" | "mem" | "total" | "recv" | "sent" | "read" | "write", WindowStats | null>;

/**
 * One tile. Its figures are read from the window's stats as they change; the
 * tile itself, and its sparkline, stay built.
 */
interface Tile {
    name: string;
    value: (s: Stats) => string;
    range: (s: Stats) => string;
    sparkKey: string;
    color: string;
    format: (v: number) => string;
    range0: (rows: DataItem[]) => [number, number];
}

/** Both directions' peaks over the window ("peak ↓ 2.5 MB/s  ↑ 400 KB/s"), leaving out one with no readings. */
function peaks(inLabel: string, inStats: WindowStats | null, outLabel: string, outStats: WindowStats | null): string {
    const parts = [
        inStats ? `${inLabel} ${formatRate(inStats.max)}` : "",
        outStats ? `${outLabel} ${formatRate(outStats.max)}` : "",
    ].filter(Boolean);
    return parts.length ? t("sysinfoTile.peak", { parts: parts.join("  ") }) : "";
}

function lowHigh(s: WindowStats | null, f: (v: number) => string): string {
    return s ? `${f(s.min)} – ${f(s.max)}` : "";
}

/** The memory tile's figure: what is used now, "of" the total when the machine reports one. */
function memoryNow(used: WindowStats, total: WindowStats | null): string {
    const now = formatGB(used.now);
    return total ? t("tower.kind.memOf", { used: now, total: formatGB(total.now) }) : now;
}

// Built once: a list made again on every sample would make <For> build every
// tile and its sparkline again each second.
const TILES: Tile[] = [
    {
        get name() {
            return t("sysinfo.cpu");
        },
        value: (s) => (s.cpu ? pct(s.cpu.now) : "–"),
        range: (s) => lowHigh(s.cpu, pct),
        sparkKey: "cpu",
        color: CPU,
        format: pct,
        range0: () => [0, 100],
    },
    {
        get name() {
            return t("tower.view.memory");
        },
        value: (s) => (s.mem ? memoryNow(s.mem, s.total) : "–"),
        range: (s) => lowHigh(s.mem, formatGB),
        sparkKey: "mem:used",
        color: MEM,
        format: formatGB,
        range0: (r) => yRange(r, "mem:used", DefaultPlotMeta["mem:used"]),
    },
    {
        get name() {
            return t("sysinfoView.network");
        },
        value: (s) => (s.recv || s.sent ? `↓ ${formatRate(s.recv?.now)}  ↑ ${formatRate(s.sent?.now)}` : "–"),
        range: (s) => peaks("↓", s.recv, "↑", s.sent),
        sparkKey: "net:bytesrecv",
        color: IN,
        format: formatRate,
        range0: (r) => yRange(r, "net:bytesrecv", DefaultPlotMeta["net:bytesrecv"]),
    },
    {
        get name() {
            return t("sysinfoView.disk");
        },
        value: (s) =>
            s.read || s.write
                ? `${t("systemStats.read")} ${formatRate(s.read?.now)}  ${t("systemStats.write")} ${formatRate(s.write?.now)}`
                : "–",
        range: (s) => peaks(t("systemStats.read"), s.read, t("systemStats.write"), s.write),
        sparkKey: "disk:read",
        color: IN,
        format: formatRate,
        range0: (r) => yRange(r, "disk:read", DefaultPlotMeta["disk:read"]),
    },
];

const NET_SERIES: SeriesSpec[] = [
    { key: "net:bytesrecv", get label() { return t("sysinfo.focus.in"); }, color: IN },
    { key: "net:bytessent", get label() { return t("sysinfo.focus.out"); }, color: OUT, below: true },
];
const DISK_SERIES: SeriesSpec[] = [
    { key: "disk:read", get label() { return t("sysinfo.focus.read"); }, color: IN },
    { key: "disk:write", get label() { return t("sysinfo.focus.write"); }, color: OUT, below: true },
];

/** Everything's tiles: each area's figure now, its low and high, and a sparkline. */
function Tiles(props: { plotData: DataItem[]; targetLen: number; intervalSecs: number }): JSX.Element {
    const rows = () => props.plotData;
    const stats = createMemo((): Stats => ({
        cpu: windowStats(rows(), "cpu"),
        mem: windowStats(rows(), "mem:used"),
        total: windowStats(rows(), "mem:total"),
        recv: windowStats(rows(), "net:bytesrecv"),
        sent: windowStats(rows(), "net:bytessent"),
        read: windowStats(rows(), "disk:read"),
        write: windowStats(rows(), "disk:write"),
    }));
    return (
        <div class="sysinfo-overview-tiles">
            <For each={TILES}>
                {(t) => (
                    <div class="sysinfo-tile">
                        <div class="sysinfo-tile-name">{t.name}</div>
                        <div class="sysinfo-tile-value">{t.value(stats())}</div>
                        <div class="sysinfo-tile-range">{t.range(stats())}</div>
                        <TimeChart
                            plotData={rows()}
                            series={[{ key: t.sparkKey, label: t.name, color: t.color }]}
                            yRange={t.range0}
                            format={t.format}
                            targetLen={props.targetLen}
                            intervalSecs={props.intervalSecs}
                            sparkline
                            class="sysinfo-tile-spark"
                        />
                    </div>
                )}
            </For>
        </div>
    );
}

/**
 * The figures as a table: now, low, high and average. An Advanced view lists
 * its area's measures (every area's in Everything); a simple view lists `keys`,
 * exactly the measures it charts.
 */
export function MeasureTable(props: { plotData: DataItem[]; focus?: AreaChoice; keys?: string[] }): JSX.Element {
    const rows = createMemo(() => {
        const data = props.plotData;
        const line = (name: string, key: string, f: (v: number) => string) => {
            const st = windowStats(data, key);
            return {
                name,
                now: st ? f(st.now) : "–",
                min: st ? f(st.min) : "–",
                max: st ? f(st.max) : "–",
                avg: st ? f(st.avg) : "–",
            };
        };
        const coreName = (n: string) => t("cpuCores.coreRow", { n });
        const cores = coreKeys(data[data.length - 1]).map((k) => line(coreName(k.slice(4)), k, pct));
        const mem = [
            line(t("sysinfo.memoryUsed"), "mem:used", formatGB),
            line(t("sysinfoMeasure.memoryAvailable"), "mem:available", formatGB),
            line(t("sysinfoMeasure.memoryCommitted"), "mem:commit:used", formatGB),
        ];
        const net = [
            line(t("sysinfoMeasure.networkIn"), "net:bytesrecv", formatRate),
            line(t("sysinfoMeasure.networkOut"), "net:bytessent", formatRate),
        ];
        const disk = [
            line(t("sysinfoMeasure.diskRead"), "disk:read", formatRate),
            line(t("sysinfoMeasure.diskWrite"), "disk:write", formatRate),
        ];
        if (props.keys) {
            return props.keys.map((k) => {
                const meta = DefaultPlotMeta[k];
                const core = /^cpu:(\d+)$/.exec(k);
                const name = meta?.name ?? (core ? coreName(core[1]) : k);
                return line(name, k, core ? pct : unitFormat(meta));
            });
        }
        switch (props.focus) {
            case "cpu":
                return [line(t("sysinfo.cpu"), "cpu", pct), ...cores];
            case "mem":
                return mem.filter((r) => r.now !== "–");
            case "net":
                return net;
            case "disk":
                return disk;
            default:
                return [line(t("sysinfo.cpu"), "cpu", pct), mem[0], ...net, ...disk, ...cores];
        }
    });
    return (
        <table class="sysinfo-overview-table">
            <thead>
                <tr>
                    <th scope="col">{t("sysinfo.measure")}</th>
                    <th scope="col">{t("sysinfo.now")}</th>
                    <th scope="col">{t("sysinfo.low")}</th>
                    <th scope="col">{t("sysinfo.high")}</th>
                    <th scope="col">{t("sysinfo.average")}</th>
                </tr>
            </thead>
            <tbody>
                <For each={rows()}>
                    {(r) => (
                        <tr>
                            <th scope="row">{r.name}</th>
                            <td>{r.now}</td>
                            <td>{r.min}</td>
                            <td>{r.max}</td>
                            <td>{r.avg}</td>
                        </tr>
                    )}
                </For>
            </tbody>
        </table>
    );
}

/** Everything's charts: CPU, the cores, memory, and network and disk in and out. */
function EverythingCharts(props: ChartProps): JSX.Element {
    const rows = () => props.plotData;
    const cores = createMemo(() => coreKeys(rows()[rows().length - 1]));
    return (
        <div class="sysinfo-overview-charts">
            <TimeChart
                plotData={rows()}
                series={[{ key: "cpu", label: t("sysinfo.cpu"), color: CPU }]}
                yRange={() => [0, 100]}
                format={pct}
                targetLen={props.targetLen}
                intervalSecs={props.intervalSecs}
                syncKey={props.syncKey}
                title={t("sysinfo.cpu")}
                class="sysinfo-overview-wide"
            />
            <Show when={cores().length > 0}>
                <div class="sysinfo-overview-wide sysinfo-overview-cores">
                    <div class="sysinfo-chart-title">{t("sysinfo.cores", { n: cores().length })}</div>
                    <CoreHeatmap
                        plotData={rows()}
                        cores={cores()}
                        color={CPU}
                        targetLen={props.targetLen}
                        intervalSecs={props.intervalSecs}
                    />
                </div>
            </Show>
            <TimeChart
                plotData={rows()}
                series={[{ key: "mem:used", label: t("tower.view.memory"), color: MEM }]}
                yRange={(r) => yRange(r, "mem:used", DefaultPlotMeta["mem:used"])}
                format={formatGB}
                targetLen={props.targetLen}
                intervalSecs={props.intervalSecs}
                syncKey={props.syncKey}
                title={t("sysinfo.memoryUsed")}
            />
            <TimeChart
                plotData={rows()}
                series={NET_SERIES}
                yRange={(r) => mirroredRange(r, "net:bytesrecv", "net:bytessent", 1)}
                format={formatRate}
                targetLen={props.targetLen}
                intervalSecs={props.intervalSecs}
                syncKey={props.syncKey}
                title={t("sysinfo.network")}
            />
            <TimeChart
                plotData={rows()}
                series={DISK_SERIES}
                yRange={(r) => mirroredRange(r, "disk:read", "disk:write", 1)}
                format={formatRate}
                targetLen={props.targetLen}
                intervalSecs={props.intervalSecs}
                syncKey={props.syncKey}
                title={t("sysinfo.disk")}
                class="sysinfo-overview-wide"
            />
        </div>
    );
}

/** The Advanced views' content: one area alone, or every area with its tiles. */
export function Overview(props: OverviewProps): JSX.Element {
    const everything = () => props.focus === "everything";
    return (
        <div class="sysinfo-overview">
            <Show
                when={everything()}
                fallback={
                    <FocusView
                        area={props.focus as FocusArea}
                        plotData={props.plotData}
                        targetLen={props.targetLen}
                        intervalSecs={props.intervalSecs}
                        syncKey={props.syncKey}
                    />
                }
            >
                <Tiles plotData={props.plotData} targetLen={props.targetLen} intervalSecs={props.intervalSecs} />
                <EverythingCharts
                    plotData={props.plotData}
                    targetLen={props.targetLen}
                    intervalSecs={props.intervalSecs}
                    syncKey={props.syncKey}
                />
            </Show>
        </div>
    );
}
