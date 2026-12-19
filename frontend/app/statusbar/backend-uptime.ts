// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Backend uptime: which clock to trust, and how to render it.
 *
 * Extracted from `BackendStatus.tsx` as pure functions for direct unit
 * coverage, same rationale as `disk-volumes.ts` in this directory.
 *
 * Why this exists as its own module: uptime used to be derived entirely
 * from two independent WALL-CLOCK stamps —
 * `backend_started_at` (`chrono::Utc::now()`, stamped once by the host in
 * `crates/cef/src/sidecar.rs` when it spawns the sidecar, never
 * re-stamped) and the sysinfo event's `ts` (`SystemTime::now()` on every
 * tick in `crates/srv-core/src/backend/sysinfo.rs`). Subtracting them is only
 * correct while the system clock is monotonic across the backend's whole
 * lifetime, which it is not: an NTP correction, a manual clock set, or a VM
 * resume steps it, and any BACKWARDS step makes the difference negative for
 * the rest of that backend's life.
 *
 * Observed live on 0.55.26: the app started while the machine's clock read
 * 2081-02-05 and the clock was later corrected to 2026-08-29, with no
 * restart in between (one `agentmuxsrv starting` line spanning both eras in
 * the same log file). uptimeSecs sat at about -1.7e9 and the status bar
 * rendered `-59:0-14`, ticking `0-14` -> `0-13` -> `0-12` — a padded minus
 * sign that read as a countdown.
 *
 * The fix is to stop subtracting wall-clock stamps at all: srv now reports
 * `uptime_secs` measured from a monotonic `Instant` captured at its own
 * start, which no clock step can perturb. The wall-clock path is kept only
 * as a clamped fallback for a sysinfo payload that predates that field
 * (e.g. one replayed from the persist ring across an upgrade).
 */

import { t } from "@/app/i18n/i18n";

function pad2(n: number): string {
    return n < 10 ? `0${n}` : `${n}`;
}

/**
 * Render a duration in seconds as `m:ss` / `h:mm:ss` / `d:hh:mm:ss`.
 *
 * Negative and non-finite input clamps to zero. That guard is deliberately
 * here rather than only at the call site: this is also the formatter for the
 * crash popover's `backendDeathInfo.uptime_secs`, which arrives from the
 * host's own wall-clock arithmetic and is exposed to the exact same class of
 * clock step.
 */
export function formatUptime(secs: number): string {
    const safe = Number.isFinite(secs) && secs > 0 ? Math.floor(secs) : 0;
    const s = safe % 60;
    const m = Math.floor(safe / 60) % 60;
    const h = Math.floor(safe / 3600) % 24;
    const d = Math.floor(safe / 86400);
    if (d > 0) return `${d}:${pad2(h)}:${pad2(m)}:${pad2(s)}`;
    if (h > 0) return `${h}:${pad2(m)}:${pad2(s)}`;
    return `${m}:${pad2(s)}`;
}

/**
 * A short form for the status bar: `45s`, `12m`, `3h 4m`, `3d 4h`.
 * The precise `formatUptime` value stays in the tooltip.
 * Zero units are left off, except under a minute, which says `0s`.
 */
export function formatUptimeCompact(secs: number): string {
    const safe = Number.isFinite(secs) && secs > 0 ? Math.floor(secs) : 0;
    const m = Math.floor(safe / 60) % 60;
    const h = Math.floor(safe / 3600) % 24;
    const d = Math.floor(safe / 86400);
    if (d > 0) return h > 0 ? t("backendStatus.uptimeDaysHours", { d, h }) : t("backendStatus.uptimeDays", { n: d });
    if (h > 0) return m > 0 ? t("backendStatus.uptimeHoursMinutes", { h, m }) : t("backendStatus.uptimeHours", { n: h });
    if (safe >= 60) return t("backendStatus.uptimeMinutes", { n: m });
    return t("backendStatus.uptimeSeconds", { n: safe });
}

/**
 * Whether a new sample should replace the one on screen.
 *
 * The first sample is shown. A later sample in the same minute is dropped,
 * so the bar does not re-render on every sysinfo tick. The next minute
 * publishes again. `null` means "keep what is already shown".
 *
 * The first sample is shown even when no host start time is known: srv's own
 * monotonic uptime needs none, so the row appears for every host.
 */
export function publishUptime(previous: number | null, next: number | null): number | null {
    if (next == null) return null;
    if (previous != null && Math.floor(previous / 60) === Math.floor(next / 60)) return null;
    return next;
}

/**
 * The uptime a published sample says now: the sample plus the monotonic time
 * since it was received (`performance.now()` at receipt and at read time, so a
 * system-clock step cannot stretch it). The published value only changes once
 * a minute (above), so a tip derived from it alone can lag the clock by up to a
 * minute; deriving from the sample at read time keeps the hovered duration
 * honest. A reading that is somehow behind the sample counts as no elapsed
 * time.
 */
export function freshUptimeSecs(sampleSecs: number, sampleAtMonoMs: number, nowMonoMs: number): number {
    return sampleSecs + Math.max(0, Math.floor((nowMonoMs - sampleAtMonoMs) / 1000));
}

/**
 * The uptime a published sample shows at read time for a backend in
 * `running`: only a running backend extends the sample with elapsed monotonic
 * time; any other status freezes the value at the sample's own seconds so
 * time spent crashed is not counted.
 */
export function liveUptimeSecs(sampleSecs: number, sampleAtMonoMs: number, nowMonoMs: number, running: boolean): number {
    return running ? freshUptimeSecs(sampleSecs, sampleAtMonoMs, nowMonoMs) : sampleSecs;
}

/**
 * Decide the uptime to display from one sysinfo tick.
 *
 * Prefers `reported` — srv's monotonic `uptime_secs`. Falls back to the
 * legacy wall-clock difference (clamped at zero) when that field is absent,
 * and returns `null` when neither source is usable so the caller leaves its
 * previous value alone rather than flashing a zero.
 */
export function resolveUptimeSecs(
    reported: unknown,
    sysinfoTsMs: unknown,
    startedAtMs: number | null,
): number | null {
    if (typeof reported === "number" && Number.isFinite(reported) && reported >= 0) {
        return Math.floor(reported);
    }
    if (typeof sysinfoTsMs === "number" && Number.isFinite(sysinfoTsMs) && startedAtMs != null) {
        return Math.max(0, Math.floor((sysinfoTsMs - startedAtMs) / 1000));
    }
    return null;
}
