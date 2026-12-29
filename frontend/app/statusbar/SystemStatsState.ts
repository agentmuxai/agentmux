// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The status bar's system readouts, the state: the latest system-info reading, the drives in it, and whether the
// per-core CPU and per-drive Disk panels are open.

import { attentionLevel, onAttention } from "@/app/attention/attention";
import { onMuxEvent } from "@/app/store/mps";
import { flightRecorder } from "@/perf/flight-recorder";
import { WpsEvent } from "@/app/store/mps-events";
import { serverCapIs } from "@/app/store/server-caps";
import { freshSrvInfo, OLDER_SRV, versionSkew } from "@/app/store/srv-info";
import { hostHas } from "@/util/host-caps";
import { createSignal, onCleanup, onMount } from "solid-js";
import { parseDiskVolumes, type DiskVolume } from "./disk-volumes";
import { createLowDiskTracker, DISK_LEVELS, readingFromSysinfo, SHARE_DISK_LEVELS } from "./low-disk";
import type { LowDiskNoticeData } from "./LowDiskNotice";

export type SysStats = {
    cpu: number;
    gpu: number | null;
    /** The fullest adapter's memory in use, percent: null where it is not known. */
    gpuMem: number | null;
    memUsed: number;
    memTotal: number;
    commitUsed: number;
    commitTotal: number;
    diskRead: number;
    diskWrite: number;
    netSent: number;
    netRecv: number;
    watchVolumeFreeGb: number | null;
    watchVolumeFreePct: number | null;
    /** null off Windows — see watchVolumeColor's tri-state. */
    pagefileSystemManaged: boolean | null;
};

type SystemStatsState = ReturnType<typeof createSystemStats>;

/** A system-info reading as the status bar shows it. */
function sysStatsOf(vals: Record<string, number>): SysStats {
    return {
        cpu: vals["cpu"] ?? 0,
        gpu: vals["gpu"] != null ? vals["gpu"] : null,
        gpuMem: vals["gpu:mem"] != null ? vals["gpu:mem"] : null,
        memUsed: vals["mem:used"] ?? 0,
        memTotal: vals["mem:total"] ?? 0,
        commitUsed: vals["mem:commit:used"] ?? 0,
        commitTotal: vals["mem:commit:total"] ?? 0,
        diskRead: vals["disk:read"] ?? 0,
        diskWrite: vals["disk:write"] ?? 0,
        netSent: vals["net:bytessent"] ?? 0,
        netRecv: vals["net:bytesrecv"] ?? 0,
        watchVolumeFreeGb: vals["disk:watch:free_gb"] ?? null,
        watchVolumeFreePct: vals["disk:watch:free_pct"] ?? null,
        // Presence, not truthiness: an ABSENT key means "not
        // Windows", which is a different state from an explicit
        // false (fixed-size page file). Collapsing them mutes the
        // pill everywhere off Windows.
        pagefileSystemManaged:
            vals["disk:pagefile_system_managed"] != null ? vals["disk:pagefile_system_managed"] > 0 : null,
    };
}

export function createSystemStats() {
    const [stats, setStats] = createSignal<SysStats | null>(null);
    // Per-volume list — feeds the Disk readout's tooltip (naming the drive
    // the % refers to) and is re-parsed live inside DiskVolumesPopover.
    const [diskVolumes, setDiskVolumes] = createSignal<DiskVolume[]>([]);

    // Per-core CPU and per-drive Disk panels, opened by clicking the
    // readout. Dismiss and positioning are AnchoredPopover's.
    const [cpuPanelOpen, setCpuPanelOpen] = createSignal(false);
    const toggleCpuPanel = () => setCpuPanelOpen(!cpuPanelOpen());

    const [diskPanelOpen, setDiskPanelOpen] = createSignal(false);
    const toggleDiskPanel = () => setDiskPanelOpen(!diskPanelOpen());

    // Low free space, for a host that does not push the signal itself (a browser tab): the notice's level and numbers
    // while the volume is low, and whether its panel is showing. The panel opens on a crossing (the level got worse)
    // and stays closed after a dismissal until the next one; a polled reading at the same level opens nothing.
    const lowDiskTracker = createLowDiskTracker();
    const [lowDisk, setLowDisk] = createSignal<LowDiskNoticeData | null>(null);
    const [lowDiskOpen, setLowDiskOpen] = createSignal(false);
    const dismissLowDisk = () => setLowDiskOpen(false);

    onMount(() => {
        // The readouts are drawn for a person looking: while the window is hidden a reading is kept, not drawn
        // (a status bar redraw each second is style and layout for nobody), and the newest one is drawn the moment
        // the window is back. The low-disk watch below still sees every reading.
        let held: Record<string, number> | null = null;
        const show = (vals: Record<string, number>, volumes: DiskVolume[]) => {
            setStats(sysStatsOf(vals));
            setDiskVolumes(volumes);
        };
        const stopAttention = onAttention((next, prev) => {
            if (prev === "away" && next !== "away" && held) {
                const vals = held;
                held = null;
                show(vals, parseDiskVolumes(vals));
            }
        });
        const unsub = onMuxEvent(
            WpsEvent.SysInfo,
            (data) => {
                const vals = data.values;
                flightRecorder()?.host(vals["cpu"] ?? 0, { srv: vals["proc:srv:cpu"], cef: vals["proc:cef:cpu"] });
                const volumes = parseDiskVolumes(vals);
                if (attentionLevel() === "away") held = vals;
                else {
                    held = null;
                    show(vals, volumes);
                }
                if (!hostHas("hostHealthSignals")) {
                    // What the warning goes by is the server's to say (`disk.warn`, in `srvinfo`), and until it has, a
                    // reading is judged by neither set of lines: at page load a half-full 20 GB workspace would be under
                    // the free-space ones. A server too old to say (no `srvinfo`, or no such row) keeps those.
                    const notSaidYet = freshSrvInfo() === null && versionSkew() !== OLDER_SRV;
                    const reading = notSaidYet ? null : readingFromSysinfo(vals);
                    if (reading) {
                        const lines = serverCapIs("disk.warn", "share-used") ? SHARE_DISK_LEVELS : DISK_LEVELS;
                        const step = lowDiskTracker.observe(reading, lines);
                        if (step.level === "normal") {
                            setLowDisk(null);
                            setLowDiskOpen(false);
                        } else {
                            const watched = volumes.find((v) => v.isWatch);
                            setLowDisk({ level: step.level, reading, label: watched?.label, onDataVolume: watched?.isData === true });
                            if (step.crossed) setLowDiskOpen(true);
                        }
                    }
                }
            },
            "local"
        );
        onCleanup(() => {
            stopAttention();
        });
        onCleanup(() => unsub?.());
    });

    return {
        stats,
        diskVolumes,
        cpuPanelOpen,
        setCpuPanelOpen,
        toggleCpuPanel,
        diskPanelOpen,
        setDiskPanelOpen,
        toggleDiskPanel,
        lowDisk,
        lowDiskOpen,
        dismissLowDisk,
    };
}
