// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { describe, expect, it } from "vitest";
import {
    formatAgoPrecise,
    formatCountdownCompact,
    formatDurationShort,
    formatElapsedClock,
    formatElapsedCompact,
    formatExactTime,
    formatExactTimeWithDate,
    formatPeekTime,
    formatRelativeTime,
    formatTimeAgo,
    formatTimeLeft,
    formatTimeOrDate,
    formatUtcTimestamp,
} from "./format-time";

describe("formatElapsedCompact", () => {
    it("renders seconds only under a minute", () => {
        expect(formatElapsedCompact(0)).toBe("0s");
        expect(formatElapsedCompact(999)).toBe("0s");
        expect(formatElapsedCompact(1_000)).toBe("1s");
        expect(formatElapsedCompact(42_000)).toBe("42s");
        expect(formatElapsedCompact(59_000)).toBe("59s");
    });

    it("renders minutes + seconds at/above a minute", () => {
        expect(formatElapsedCompact(60_000)).toBe("1m0s");
        expect(formatElapsedCompact(185_000)).toBe("3m5s");
        expect(formatElapsedCompact(300_000)).toBe("5m0s");
        expect(formatElapsedCompact(3_599_000)).toBe("59m59s");
    });

    it("adds hours from an hour on, seconds still shown", () => {
        expect(formatElapsedCompact(3_600_000)).toBe("1h0m0s");
        expect(formatElapsedCompact(3_605_000)).toBe("1h0m5s");
        expect(formatElapsedCompact(3_760_000)).toBe("1h2m40s");
        expect(formatElapsedCompact(3_823_000)).toBe("1h3m43s");
        expect(formatElapsedCompact(86_399_000)).toBe("23h59m59s");
    });

    it("adds days from 24 hours on", () => {
        expect(formatElapsedCompact(86_400_000)).toBe("1d0h0m0s");
        expect(formatElapsedCompact(93_823_000)).toBe("1d2h3m43s");
    });

    it("floors negative durations to 0s", () => {
        expect(formatElapsedCompact(-500)).toBe("0s");
    });
});

describe("formatElapsedClock", () => {
    it("renders mm:ss, zero-padded", () => {
        expect(formatElapsedClock(0)).toBe("0:00");
        expect(formatElapsedClock(5_000)).toBe("0:05");
        expect(formatElapsedClock(185_000)).toBe("3:05");
        expect(formatElapsedClock(600_000)).toBe("10:00");
    });

    it("floors negative durations to 0:00 (fixes the PersistentShellBlock gap)", () => {
        expect(formatElapsedClock(-65_000)).toBe("0:00");
    });

    // The dock exists for processes that outlive a turn, so the minutes field
    // overflowing past 60 was the common case, not an edge case.
    it("grows an hours field instead of counting minutes past 60", () => {
        expect(formatElapsedClock(3_599_000)).toBe("59:59");
        expect(formatElapsedClock(3_600_000)).toBe("1:00:00");
        expect(formatElapsedClock(4_505_000)).toBe("1:15:05");
        // Previously rendered "75:03".
        expect(formatElapsedClock(4_503_000)).toBe("1:15:03");
    });

    it("grows a days field instead of counting hours past 24", () => {
        expect(formatElapsedClock(86_399_000)).toBe("23:59:59");
        expect(formatElapsedClock(86_400_000)).toBe("1:00:00:00");
        // Previously rendered "1508:22".
        expect(formatElapsedClock(90_502_000)).toBe("1:01:08:22");
    });

    it("keeps the short form short — no leading zero fields under an hour", () => {
        expect(formatElapsedClock(5_000)).toBe("0:05");
        expect(formatElapsedClock(600_000)).toBe("10:00");
    });
});

describe("formatTimeAgo", () => {
    it("returns 'just now' for sub-minute deltas", () => {
        expect(formatTimeAgo(1_000_000 - 30_000, 1_000_000)).toBe("just now");
    });
    it("returns 'Xm ago' for sub-hour deltas", () => {
        expect(formatTimeAgo(10_000_000 - 5 * 60_000, 10_000_000)).toBe("5m ago");
    });
    it("returns 'Xh ago' for sub-day deltas", () => {
        expect(formatTimeAgo(100_000_000 - 3 * 3_600_000, 100_000_000)).toBe("3h ago");
    });
    it("returns 'Xd ago' for multi-day deltas", () => {
        expect(formatTimeAgo(1_000_000_000 - 2 * 86_400_000, 1_000_000_000)).toBe("2d ago");
    });
    it("returns '' for zero (falsy ms)", () => {
        expect(formatTimeAgo(0, Date.now())).toBe("");
    });
    it("defaults `now` to Date.now() when omitted", () => {
        expect(formatTimeAgo(Date.now() - 5_000)).toBe("just now");
    });
});

describe("formatExactTime", () => {
    // 2026-08-30: switched from a 24-hour clock to 12-hour with AM/PM at
    // operator request. Local time throughout — `getHours()` always was.
    it("renders local 12-hour time with an AM suffix, minutes/seconds zero-padded", () => {
        const d = new Date(2026, 0, 1, 9, 5, 3);
        expect(formatExactTime(d.getTime())).toBe("9:05:03 AM");
    });
    it("renders afternoon times as PM on a 12-hour clock", () => {
        const d = new Date(2026, 0, 1, 14, 32, 7);
        expect(formatExactTime(d.getTime())).toBe("2:32:07 PM");
    });
    it("midnight is 12 AM, not 0 AM", () => {
        const d = new Date(2026, 0, 1, 0, 7, 9);
        expect(formatExactTime(d.getTime())).toBe("12:07:09 AM");
    });
    it("noon is 12 PM, not 0 PM", () => {
        const d = new Date(2026, 0, 1, 12, 0, 0);
        expect(formatExactTime(d.getTime())).toBe("12:00:00 PM");
    });
    it("does not zero-pad the hour", () => {
        const d = new Date(2026, 0, 1, 15, 4, 5);
        expect(formatExactTime(d.getTime())).toBe("3:04:05 PM");
    });
});

describe("formatUtcTimestamp", () => {
    it("renders the UTC date and a 24-hour time", () => {
        expect(formatUtcTimestamp(Date.UTC(2026, 9, 6, 15, 4, 59))).toBe("Oct 6, 2026 15:04 UTC");
    });
    it("zero-pads the hour and minute", () => {
        expect(formatUtcTimestamp(Date.UTC(2019, 0, 3, 8, 2))).toBe("Jan 3, 2019 08:02 UTC");
    });
    it("midnight is 00:00, not 12 AM", () => {
        expect(formatUtcTimestamp(Date.UTC(2026, 11, 31, 0, 0))).toBe("Dec 31, 2026 00:00 UTC");
    });
    it("ignores the machine's time zone", () => {
        const saved = process.env.TZ;
        try {
            // Tokyo is UTC+9: locally this instant is already 08:30 on Mar 1.
            process.env.TZ = "Asia/Tokyo";
            const ms = Date.UTC(2026, 1, 28, 23, 30);
            expect(new Date(ms).getHours()).toBe(8); // the zone really is in effect
            expect(formatUtcTimestamp(ms)).toBe("Feb 28, 2026 23:30 UTC");
        } finally {
            if (saved === undefined) delete process.env.TZ;
            else process.env.TZ = saved;
        }
    });
});

describe("formatCountdownCompact", () => {
    it("rounds up, so a wait that hasn't run out never reads 0s", () => {
        expect(formatCountdownCompact(14_200)).toBe("15s");
        expect(formatCountdownCompact(1)).toBe("1s");
        expect(formatCountdownCompact(0)).toBe("0s");
        expect(formatCountdownCompact(-500)).toBe("0s");
        expect(formatCountdownCompact(59_001)).toBe("1m0s");
        expect(formatCountdownCompact(75_000)).toBe("1m15s");
    });
});

describe("formatTimeLeft", () => {
    it("is whole seconds, rounded up and clamped at 0", () => {
        expect(formatTimeLeft(259_100)).toBe("~260s left");
        expect(formatTimeLeft(300_000)).toBe("~300s left");
        expect(formatTimeLeft(-2_000)).toBe("~0s left");
    });
});

describe("formatDurationShort", () => {
    it("drops the seconds on a round minute and goes to hours past one", () => {
        expect(formatDurationShort(93_000)).toBe("1m 33s");
        expect(formatDurationShort(42_000)).toBe("42s");
        expect(formatDurationShort(240_000)).toBe("4m");
        expect(formatDurationShort(2 * 3_600_000 + 14 * 60_000 + 5_000)).toBe("2h 14m");
    });
});

describe("formatAgoPrecise", () => {
    it("counts seconds, then minutes, then hours, rounding down", () => {
        expect(formatAgoPrecise(0, 999)).toBe("just now");
        expect(formatAgoPrecise(0, 45_000)).toBe("45s ago");
        expect(formatAgoPrecise(0, 150_000)).toBe("2m ago");
        expect(formatAgoPrecise(0, 3 * 3_600_000)).toBe("3h ago");
        expect(formatAgoPrecise(10_000, 0)).toBe("just now");
    });
});

describe("formatRelativeTime", () => {
    const NOW = 1_700_000_000_000;
    const ago = (secs: number, locale = "en", nowBelowSecs?: number) =>
        formatRelativeTime(NOW - secs * 1000, NOW, { locale, nowBelowSecs });

    it("steps from seconds to days in the locale's words", () => {
        expect(ago(2)).toBe("now");
        expect(ago(42)).toBe("42 sec. ago");
        expect(ago(5 * 60)).toBe("5 min. ago");
        expect(ago(3 * 3600)).toBe("3 hr. ago");
        expect(ago(5 * 86400)).toBe("5 days ago");
    });

    it("follows the locale", () => {
        expect(ago(5 * 60, "de")).toBe("vor 5 Min.");
        expect(ago(3 * 3600, "ja")).toBe("3 時間前");
    });

    it("floors, so a time has not reached the next unit early", () => {
        expect(ago(59 * 60 + 59)).toBe("59 min. ago");
        expect(ago(86399)).toBe("23 hr. ago");
    });

    it("reads a time ahead of the clock as now, never negative", () => {
        expect(formatRelativeTime(NOW + 60_000, NOW, { locale: "en" })).toBe("now");
    });

    it("says now under nowBelowSecs", () => {
        expect(ago(30, "en", 60)).toBe("now");
        expect(ago(60, "en", 60)).toBe("1 min. ago");
    });
});

describe("formatTimeOrDate", () => {
    // Built inside each test: another test in this file changes TZ, and a date made before it is in the old zone.
    const at = () => new Date(2026, 9, 3, 14, 5);
    it("shows the clock for today and the day for another day", () => {
        expect(formatTimeOrDate(at().getTime(), new Date(2026, 9, 3, 20, 0), "en-GB")).toBe("14:05");
        expect(formatTimeOrDate(at().getTime(), new Date(2026, 9, 4, 9, 0), "en-US")).toBe("Oct 3");
    });
    it("uses the locale's order and not a fixed one", () => {
        expect(formatTimeOrDate(at().getTime(), new Date(2026, 9, 4), "en-GB")).toBe("3 Oct");
        expect(formatTimeOrDate(at().getTime(), new Date(2026, 9, 4), "de")).toBe("3. Okt.");
    });
});

describe("the hover peek's time line", () => {
    const at = (y: number, mo: number, d: number, h: number, mi = 0, sec = 0) => new Date(y, mo - 1, d, h, mi, sec).getTime();
    // Built inside each test: another test in this file changes TZ, and a date made before it is in the old zone.
    const nowMs = () => at(2026, 11, 10, 18, 0, 0);

    it("is the time of day alone for a time today", () => {
        expect(formatExactTimeWithDate(at(2026, 11, 10, 15, 46, 12), nowMs())).toBe("3:46:12 PM");
    });

    it("names the day for an earlier day, and the year for an earlier year", () => {
        expect(formatExactTimeWithDate(at(2026, 11, 8, 15, 46, 12), nowMs())).toBe("Nov 8, 3:46:12 PM");
        expect(formatExactTimeWithDate(at(2025, 12, 31, 23, 59, 59), nowMs())).toBe("Dec 31, 2025, 11:59:59 PM");
        expect(formatExactTimeWithDate(at(2026, 11, 9, 23, 59, 59), at(2026, 11, 10, 0, 0, 5))).toBe("Nov 9, 11:59:59 PM");
    });

    it("reads 3h ago for three hours back and 2d ago, dated, for two days back", () => {
        expect(formatPeekTime(nowMs() - 3 * 3_600_000, nowMs())).toBe(`3:00:00 PM · 3h ago`);
        expect(formatPeekTime(at(2026, 11, 8, 18, 0, 0), nowMs())).toBe("Nov 8, 6:00:00 PM · 2d ago");
    });

    it("reads just now for a time a few seconds ago", () => {
        expect(formatPeekTime(nowMs() - 5_000, nowMs())).toBe("5:59:55 PM · just now");
    });
});
