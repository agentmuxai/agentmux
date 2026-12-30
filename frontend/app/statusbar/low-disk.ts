// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Low free space on the volume that holds AgentMux's data, for a page whose host does not push the signal itself
 * (AgentMux Web: `hostHas("hostHealthSignals")` is false). The desktop's heartbeat measures the drive and pushes a
 * `health-signal` event (crates/cef/src/memory_heartbeat/low_disk.rs); a browser tab has no such host, so the page
 * reads the same drive from the system info the Disk pill already shows (`disk:watch:*`, sysinfo.rs).
 *
 * The lines are not copied: both sides read `low-disk-levels.json`, so the desktop and the web warn at the same free
 * space. The step logic below mirrors `classify` in low_disk.rs (entering a level takes being under either of its
 * lines; leaving it takes being clear of both by a margin), and the tests pin the two to the same cases.
 */

import levels from "@/app/store/low-disk-levels.json";
import { t } from "@/app/i18n/i18n";

type DiskLevel = "normal" | "warn" | "critical";

/** One reading of the watched volume. */
export interface DiskReading {
    freeGb: number;
    totalGb: number;
    freePct: number;
}

interface DiskLevels {
    warnPct: number;
    warnGb: number;
    criticalPct: number;
    criticalGb: number;
    clearPct: number;
    clearGb: number;
}

export const DISK_LEVELS: Readonly<DiskLevels> = levels;

/**
 * The lines where the warning goes by how much of the volume is used (`disk.warn`: `share-used`, a web workspace):
 * at 80% used, then at 90%. No line in gigabytes: on a 20 GiB volume, "under 10 GB free" is already at half full.
 */
export const SHARE_DISK_LEVELS: Readonly<DiskLevels> = { warnPct: 20, warnGb: 0, criticalPct: 10, criticalGb: 0, clearPct: 1, clearGb: 0 };

const below = (r: DiskReading, pct: number, gb: number): boolean => r.freePct < pct || r.freeGb < gb;

const severity = (level: DiskLevel): number => (level === "critical" ? 2 : level === "warn" ? 1 : 0);

/** The level for `r`, given the level before: leaving a level needs `clearPct` and `clearGb` of headroom over its line. */
export function classifyDisk(r: DiskReading, prev: DiskLevel, l: Readonly<DiskLevels> = DISK_LEVELS): DiskLevel {
    const critical =
        prev === "critical" ? below(r, l.criticalPct + l.clearPct, l.criticalGb + l.clearGb) : below(r, l.criticalPct, l.criticalGb);
    if (critical) return "critical";
    const warn = prev === "normal" ? below(r, l.warnPct, l.warnGb) : below(r, l.warnPct + l.clearPct, l.warnGb + l.clearGb);
    return warn ? "warn" : "normal";
}

/** What one reading did. `crossed` is the once-per-crossing event: the level got worse than it was. */
interface DiskStep {
    level: DiskLevel;
    crossed: boolean;
}

/** Folds readings into levels. A steady level, and a recovery, are not crossings; the next drop under a line is. */
export function createLowDiskTracker(l: Readonly<DiskLevels> = DISK_LEVELS) {
    let level: DiskLevel = "normal";
    return {
        level: (): DiskLevel => level,
        observe(r: DiskReading, lines: Readonly<DiskLevels> = l): DiskStep {
            const next = classifyDisk(r, level, lines);
            const crossed = severity(next) > severity(level);
            level = next;
            return { level: next, crossed };
        },
    };
}

/** A reading from the sysinfo values, or null when the watched volume is not in them (a torn first tick). */
export function readingFromSysinfo(vals: Record<string, number>): DiskReading | null {
    const freeGb = vals["disk:watch:free_gb"];
    const totalGb = vals["disk:watch:total_gb"];
    const freePct = vals["disk:watch:free_pct"];
    if (freeGb == null || totalGb == null || freePct == null || !(totalGb > 0)) return null;
    return { freeGb, totalGb, freePct };
}

/** "222 GB" or "9.5 GB": one decimal under 100 (the desktop's notice words it the same way). */
export function formatFreeGb(gb: number): string {
    return gb < 100 ? `${gb.toFixed(1)} GB` : `${Math.round(gb)} GB`;
}

interface LowDiskText {
    title: string;
    free: string;
    why: string;
    how: string;
    space: string;
}

/**
 * The words of the notice: how much is free and where, why it matters, how to make room, and where the space may be
 * going. The volume is named by the label the Disk pill uses; the page cannot see inside it, so "what takes the space"
 * points at the one measurement AgentMux has, the history sizes; when the watched volume does not hold the data, there
 * is no such line.
 */
export function lowDiskText(level: Exclude<DiskLevel, "normal">, r: DiskReading, label?: string, onDataVolume = true): LowDiskText {
    const amounts = { free: formatFreeGb(r.freeGb), percent: r.freePct.toFixed(1), total: formatFreeGb(r.totalGb) };
    return {
        title: level === "critical" ? t("lowDisk.titleCritical") : t("lowDisk.titleWarn"),
        free: label ? t("lowDisk.freeOn", { ...amounts, label }) : t("lowDisk.free", amounts),
        why: level === "critical" ? t("lowDisk.whyCritical") : t("lowDisk.whyWarn"),
        how: t("lowDisk.how"),
        // Said only of the volume that holds the history: on Windows the watched one is the page file's drive, which may not.
        space: onDataVolume ? t("lowDisk.space") : "",
    };
}
