// Copyright 2025, Command Line Inc.
// Copyright 2025-2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { t } from "@/app/i18n/i18n";

export const DefaultNumPoints = 120;

export type DataItem = {
    ts: number;
    [k: string]: number;
};

function defaultCpuMeta(name: () => string): TimeSeriesMeta {
    return {
        get name() {
            return name();
        },
        label: "%",
        miny: 0,
        maxy: 100,
        color: "var(--sysinfo-cpu-color)",
        decimalPlaces: 0,
    };
}

function defaultMemMeta(name: () => string, maxY: string): TimeSeriesMeta {
    return {
        get name() {
            return name();
        },
        label: "GB",
        miny: 0,
        // `mem:total` is a hard cap (can't physically use more than total
        // RAM) — autoMaxY zooms in tighter than that when actual usage sits
        // well below it, without ever showing headroom that doesn't exist.
        // See docs/reports/REPORT_SYSINFO_COMBINED_CHART_RESEARCH_2026_08_17.md.
        maxy: maxY,
        autoMaxY: true,
        // Floor in GB, not a fraction of total — keeps the axis from
        // zooming in on sub-1GB noise on a mostly-idle machine.
        autoMaxYFloor: 1,
        color: "var(--sysinfo-mem-color)",
        decimalPlaces: 1,
    };
}

function defaultNetMeta(name: () => string, color = "var(--sysinfo-in-color)"): TimeSeriesMeta {
    return {
        get name() {
            return name();
        },
        label: "MB/s",
        miny: 0,
        // No hard cap (unlike CPU%/mem:total, there's no real ceiling for
        // throughput) — was a fixed 100, which clipped real spikes above it
        // and wasted most of the chart when idle traffic sat at 0-5 MB/s.
        // See docs/reports/REPORT_SYSINFO_COMBINED_CHART_RESEARCH_2026_08_17.md.
        autoMaxY: true,
        autoMaxYFloor: 1,
        color,
        decimalPlaces: 2,
    };
}

function defaultDiskMeta(name: () => string, color = "var(--sysinfo-in-color)"): TimeSeriesMeta {
    return {
        get name() {
            return name();
        },
        label: "MB/s",
        miny: 0,
        // Same reasoning as defaultNetMeta above — disk throughput has no
        // real ceiling either.
        autoMaxY: true,
        autoMaxYFloor: 1,
        color,
        decimalPlaces: 2,
    };
}

/** The plot type of the Advanced views (CPU, Memory, Disk, Network, Everything with their controls), as saved. */
export const AreaPlotType = "Overview";

/** The plot type a pane shows until one is chosen: simple CPU, one chart, cheap to open. */
export const DefaultPlotType = "CPU";

export const PlotTypes: Record<string, (dataItem: DataItem) => string[]> = {
    // CPU, memory, network, disk and every core at once (sysinfo-overview.tsx);
    // its metrics list is only what the other plot types' code expects.
    Overview: function (dataItem: DataItem): Array<string> {
        return ["cpu"];
    },
    CPU: function (dataItem: DataItem): Array<string> {
        return ["cpu"];
    },
    Mem: function (dataItem: DataItem): Array<string> {
        return ["mem:used"];
    },
    "CPU + Mem": function (dataItem: DataItem): Array<string> {
        return ["cpu", "mem:used"];
    },
    Net: function (dataItem: DataItem): Array<string> {
        return ["net:bytestotal"];
    },
    "Net (Sent/Recv)": function (dataItem: DataItem): Array<string> {
        return ["net:bytessent", "net:bytesrecv"];
    },
    "CPU + Mem + Net": function (dataItem: DataItem): Array<string> {
        return ["cpu", "mem:used", "net:bytestotal"];
    },
    "Disk I/O": function (dataItem: DataItem): Array<string> {
        return ["disk:total"];
    },
    "Disk I/O (R/W)": function (dataItem: DataItem): Array<string> {
        return ["disk:read", "disk:write"];
    },
    "All CPU": function (dataItem: DataItem): Array<string> {
        return Object.keys(dataItem)
            .filter((item) => item.startsWith("cpu") && item != "cpu")
            .sort((a, b) => {
                const valA = parseInt(a.replace("cpu:", ""));
                const valB = parseInt(b.replace("cpu:", ""));
                return valA - valB;
            });
    },
};

/**
 * The simple views: one plain chart per measure, no controls, offered under
 * "Simple" in the pane's menus. `type` is the plot type saved in the pane's
 * meta (`sysinfo:type`), kept as it was so saved panes still open on it;
 * `label` is how the menus and the pane's title name it, `short` how the
 * control row does.
 */
const simpleView = (type: string, labelKey: string, shortKey: string) => ({
    type,
    get label() {
        return t(labelKey);
    },
    get short() {
        return t(shortKey);
    },
});

export const SIMPLE_VIEWS: { type: string; label: string; short: string }[] = [
    simpleView("CPU", "sysinfo.cpu", "sysinfo.cpu"),
    simpleView("All CPU", "sysinfoView.allCores", "sysinfoView.cores"),
    simpleView("Mem", "tower.view.memory", "tower.view.memory"),
    simpleView("Net", "sysinfoView.network", "sysinfoView.network"),
    simpleView("Net (Sent/Recv)", "sysinfoView.netSentRecv", "sysinfoView.netSentRecvShort"),
    simpleView("Disk I/O", "sysinfoView.disk", "sysinfoView.disk"),
    simpleView("Disk I/O (R/W)", "systemStats.ioTip", "sysinfoView.diskReadWriteShort"),
    simpleView("CPU + Mem", "sysinfoView.cpuMem", "sysinfoView.cpuMemShort"),
    simpleView("CPU + Mem + Net", "sysinfoView.cpuMemNet", "sysinfoView.cpuMemNetShort"),
];

export const DefaultPlotMeta: Record<string, TimeSeriesMeta> = {
    cpu: defaultCpuMeta(() => t("sysinfo.cpu")),
    "mem:total": defaultMemMeta(() => t("sysinfoMeasure.memoryTotal"), "mem:total"),
    "mem:used": defaultMemMeta(() => t("sysinfo.memoryUsed"), "mem:total"),
    "mem:free": defaultMemMeta(() => t("sysinfoMeasure.memoryFree"), "mem:total"),
    "mem:available": defaultMemMeta(() => t("sysinfoMeasure.memoryAvailable"), "mem:total"),
    "net:bytessent": defaultNetMeta(() => t("sysinfoMeasure.networkOut"), "var(--sysinfo-out-color)"),
    "net:bytesrecv": defaultNetMeta(() => t("sysinfoMeasure.networkIn")),
    "net:bytestotal": defaultNetMeta(() => t("sysinfoView.network")),
    "disk:read": defaultDiskMeta(() => t("sysinfoMeasure.diskRead")),
    "disk:write": defaultDiskMeta(() => t("sysinfoMeasure.diskWrite"), "var(--sysinfo-out-color)"),
    "disk:total": defaultDiskMeta(() => t("sysinfoView.disk")),
};
for (let i = 0; i < 32; i++) {
    DefaultPlotMeta[`cpu:${i}`] = defaultCpuMeta(() => t("cpuCores.coreRow", { n: String(i) }));
}
