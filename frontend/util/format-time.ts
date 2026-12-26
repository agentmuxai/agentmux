// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Shared elapsed-time display formatting — consolidates 5 independently-
 * duplicated implementations found across the composer strip, footer,
 * activity dock, persistent shell block, and swarm pane.
 *
 * Two genuinely different conventions were already live in the product, so
 * this exports both rather than forcing one on every call site:
 *   - `formatElapsedCompact` — prose form ("42s", "3m5s", "1h3m43s"), used in
 *     the composer strip and footer.
 *   - `formatElapsedClock`   — mm:ss form ("3:05"), used in the activity
 *     dock, persistent shell block, and swarm pane.
 *
 * See docs/specs/SPEC_TOKEN_STATS_NUMBER_FORMATTING_2026_08_02.md §7.1.
 */

/**
 * Prose form, tight, with a field added as the time grows: "42s", "3m5s", "1h3m43s", "1d2h3m43s". The seconds are
 * always shown, so a running time is seen to run.
 */
export function formatElapsedCompact(ms: number): string {
    const s = Math.max(0, Math.floor(ms / 1000));
    if (s < 60) return `${s}s`;
    const seconds = `${s % 60}s`;
    const m = Math.floor(s / 60);
    if (m < 60) return `${m}m${seconds}`;
    const h = Math.floor(m / 60);
    if (h < 24) return `${h}h${m % 60}m${seconds}`;
    return `${Math.floor(h / 24)}d${h % 24}h${m % 60}m${seconds}`;
}

/** A countdown in the prose form: whole seconds rounded up, so a wait that
 *  has not quite run out never reads "0s". "up to 14s", "retrying in 1m5s". */
export function formatCountdownCompact(ms: number): string {
    return formatElapsedCompact(Math.ceil(Math.max(0, ms) / 1000) * 1000);
}

/** A known wait's remaining time beside its elapsed clock: "~260s left". */
export function formatTimeLeft(ms: number): string {
    return `~${Math.ceil(Math.max(0, ms) / 1000)}s left`;
}

/** `93s` / `4m 12s` / `2h 14m`: a duration, no trailing "0s" on a round minute. */
export function formatDurationShort(ms: number): string {
    const s = Math.max(0, Math.floor(ms / 1000));
    if (s < 60) return `${s}s`;
    const m = Math.floor(s / 60);
    if (m < 60) return s % 60 === 0 ? `${m}m` : `${m}m ${s % 60}s`;
    return `${Math.floor(m / 60)}h ${m % 60}m`;
}

/** "Time ago" to the second, for things checked within the last hours:
 *  "just now" under a second, then "45s ago", "5m ago", "3h ago". */
export function formatAgoPrecise(thenMs: number, nowMs: number = Date.now()): string {
    const s = Math.floor(Math.max(0, nowMs - thenMs) / 1000);
    if (s < 1) return "just now";
    if (s < 60) return `${s}s ago`;
    const m = Math.floor(s / 60);
    return m < 60 ? `${m}m ago` : `${Math.floor(m / 60)}h ago`;
}

/**
 * Clock form, growing a field at a time as the duration does:
 * `M:SS` → `H:MM:SS` → `D:HH:MM:SS`.
 *
 * The hour and day fields are not cosmetic. This drives the long-running
 * process dock, whose whole purpose is processes that outlive a turn, and the
 * minutes-only form silently kept counting past 60 — an hour-old `task dev`
 * read "75:03", which is not a duration anyone can parse at a glance, and a
 * day-old one read "1508:22".
 *
 * Fields are added rather than always padded (no "0:00:05" for a five-second
 * tool call) because the overwhelmingly common case is seconds-to-minutes, and
 * the dock shows these inline next to a title where width matters. Same
 * convention as ffmpeg/YouTube timestamps.
 *
 * Floors negative durations to 0 — one of the 5 original copies
 * (`PersistentShellBlock.tsx`) was missing this guard and could render e.g.
 * "-1:05" on a clock-skew edge case; the other clock-style copies already
 * had it.
 */
export function formatElapsedClock(ms: number): string {
    const totalSec = Math.max(0, Math.floor(ms / 1000));
    const s = totalSec % 60;
    const m = Math.floor(totalSec / 60) % 60;
    const h = Math.floor(totalSec / 3_600) % 24;
    const d = Math.floor(totalSec / 86_400);

    const ss = String(s).padStart(2, "0");
    if (d > 0) return `${d}:${String(h).padStart(2, "0")}:${String(m).padStart(2, "0")}:${ss}`;
    if (h > 0) return `${h}:${String(m).padStart(2, "0")}:${ss}`;
    return `${m}:${ss}`;
}

/**
 * Relative "time ago" form — consolidates 6+ independently-duplicated
 * implementations (`MyAgentsList.tsx`, the since-removed launch modal,
 * `AgentDisconnectedBanner.tsx`, `swarm-view.tsx`, `usenotification.tsx`,
 * plus devtools-only copies). Migrated from
 * `MyAgentsList.tsx`'s `formatRelative` (the one with existing test
 * coverage) — same behavior, `now` reordered to a trailing, defaulted
 * parameter so production call sites don't need to pass it explicitly
 * while tests still can.
 *
 * See docs/specs/SPEC_TRANSCRIPT_NODE_HOVER_PEEK_2026_08_03.md §2.2.
 */
export function formatTimeAgo(ms: number, now: number = Date.now()): string {
    if (!ms) return "";
    const delta = Math.max(0, now - ms);
    if (delta < 60_000) return "just now";
    if (delta < 3_600_000) return `${Math.floor(delta / 60_000)}m ago`;
    if (delta < 86_400_000) return `${Math.floor(delta / 3_600_000)}h ago`;
    return `${Math.floor(delta / 86_400_000)}d ago`;
}

/**
 * Absolute local time, 12-hour with an AM/PM suffix — "3:46:12 PM".
 *
 * Was "HH:MM:SS" (24-hour) until 2026-08-30; see the inline note in the
 * body for what did and didn't change. Adapted from the unshipped
 * `docs/specs/node-timestamp-hover.md`'s draft — dropped the tenths-of-a-
 * second digit that draft used (not meaningful at the granularity this is
 * actually used at: hovering a tool call or thinking clump, not diagnosing
 * out-of-order sub-second delivery).
 */
export function formatExactTime(ms: number): string {
    const d = new Date(ms);
    // `getHours()` is already LOCAL time — this was never UTC. What changed
    // (2026-08-30, operator request) is the presentation: 12-hour with an
    // AM/PM suffix instead of a 24-hour clock. Hour is NOT zero-padded, per
    // the usual 12-hour convention ("3:46:12 PM", not "03:46:12 PM");
    // minutes and seconds still are.
    const h24 = d.getHours();
    const h = h24 % 12 === 0 ? 12 : h24 % 12;
    const m = String(d.getMinutes()).padStart(2, "0");
    const s = String(d.getSeconds()).padStart(2, "0");
    return `${h}:${m}:${s} ${h24 < 12 ? "AM" : "PM"}`;
}

/**
 * The exact time with its date when it isn't today: "3:46:12 PM" for today, "Nov 8, 3:46:12 PM" for an earlier day
 * this year, "Nov 8, 2025, 3:46:12 PM" for an earlier year. Looking back through history, the time of day alone
 * doesn't say which day.
 */
export function formatExactTimeWithDate(ms: number, now: number = Date.now()): string {
    const d = new Date(ms);
    const today = new Date(now);
    if (d.toDateString() === today.toDateString()) return formatExactTime(ms);
    const year = d.getFullYear() === today.getFullYear() ? "" : `, ${d.getFullYear()}`;
    return `${MONTHS_SHORT[d.getMonth()]} ${d.getDate()}${year}, ${formatExactTime(ms)}`;
}

/** The hover peek's time line: the exact time (dated when not today), then how long ago: "Nov 8, 3:46:12 PM · 2d ago". */
export function formatPeekTime(ms: number, now: number = Date.now()): string {
    return `${formatExactTimeWithDate(ms, now)} · ${formatTimeAgo(ms, now)}`;
}

const MONTHS_SHORT = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];

/**
 * Absolute UTC timestamp, 24-hour, zero-padded hour — "Jan 3, 2019 08:12 UTC".
 *
 * Used for the build time in the Instance panel. It was local time with AM/PM
 * and the local zone's short name ("Jan 3, 2019 8:12AM PDT") until
 * 2026-10-06, when the operator asked for UTC and a 24-hour clock: a build
 * stamp is compared across machines and against CI logs, which are UTC.
 * Built from the UTC getters rather than `toLocaleString`, so the output
 * doesn't vary with the runtime's locale data.
 */
export function formatUtcTimestamp(ms: number): string {
    const d = new Date(ms);
    const hh = String(d.getUTCHours()).padStart(2, "0");
    const mm = String(d.getUTCMinutes()).padStart(2, "0");
    return `${MONTHS_SHORT[d.getUTCMonth()]} ${d.getUTCDate()}, ${d.getUTCFullYear()} ${hh}:${mm} UTC`;
}

/**
 * How long ago, in the locale's own words: "now", "42 sec. ago", "5 min. ago", "3 hr. ago", "2 days ago"
 * (`Intl.RelativeTimeFormat`). The compact English forms above ("5m ago") sit next to an exact time; this is for
 * text that stands alone, so it follows the person's language with no table of ours. A time in the future (a
 * clock a little ahead) reads as now, and so does anything under `nowBelowSecs` seconds (5 by default).
 * `locale` is a BCP 47 tag; left out, it is the browser's.
 */
export function formatRelativeTime(
    thenMs: number,
    nowMs: number = Date.now(),
    opts: { locale?: string | string[]; nowBelowSecs?: number } = {}
): string {
    const secs = Math.max(0, Math.floor((nowMs - thenMs) / 1000));
    const rtf = new Intl.RelativeTimeFormat(opts.locale, { numeric: "auto", style: "short" });
    if (secs < (opts.nowBelowSecs ?? 5)) return rtf.format(0, "second");
    if (secs < 60) return rtf.format(-secs, "second");
    const mins = Math.floor(secs / 60);
    if (mins < 60) return rtf.format(-mins, "minute");
    const hours = Math.floor(mins / 60);
    if (hours < 24) return rtf.format(-hours, "hour");
    return rtf.format(-Math.floor(hours / 24), "day");
}

/** "14:05" for a time today, "Oct 3" for another day, in the locale's format (the browser's when left out). */
export function formatTimeOrDate(ms: number, now: Date = new Date(), locale?: string | string[]): string {
    const at = new Date(ms);
    return at.toDateString() === now.toDateString()
        ? at.toLocaleTimeString(locale, { hour: "2-digit", minute: "2-digit" })
        : at.toLocaleDateString(locale, { month: "short", day: "numeric" });
}
