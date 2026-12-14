// @vitest-environment jsdom
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** A Warden section polls only while it is shown (pollWhileVisible). */

import { createRoot, createSignal } from "solid-js";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { formatAge, pollWhileVisible, WARDEN_REFRESH_MS } from "./warden-shared";

describe("pollWhileVisible", () => {
    beforeEach(() => vi.useFakeTimers());
    afterEach(() => vi.useRealTimers());

    it("refreshes at once and every interval while shown, not while hidden, and at once when shown again", () => {
        const refresh = vi.fn();
        const [visible, setVisible] = createSignal(true);
        const dispose = createRoot((d) => {
            pollWhileVisible(refresh, visible);
            return d;
        });
        expect(refresh).toHaveBeenCalledTimes(1);
        vi.advanceTimersByTime(WARDEN_REFRESH_MS * 2);
        expect(refresh).toHaveBeenCalledTimes(3);
        setVisible(false);
        vi.advanceTimersByTime(WARDEN_REFRESH_MS * 5);
        expect(refresh).toHaveBeenCalledTimes(3);
        setVisible(true);
        expect(refresh).toHaveBeenCalledTimes(4);
        dispose();
        vi.advanceTimersByTime(WARDEN_REFRESH_MS * 5);
        expect(refresh).toHaveBeenCalledTimes(4);
    });
});

describe("formatAge", () => {
    const S = 1000;
    const M = 60 * S;
    const H = 60 * M;
    const D = 24 * H;

    it("counts seconds, minutes and hours, up to 47 hours", () => {
        expect(formatAge(0)).toBe("0s");
        expect(formatAge(59 * S + 999)).toBe("59s");
        expect(formatAge(M)).toBe("1m");
        expect(formatAge(59 * M + 59 * S)).toBe("59m");
        expect(formatAge(H)).toBe("1h");
        expect(formatAge(47 * H + 59 * M)).toBe("47h");
    });

    it("counts days from 48 hours up to 13 days", () => {
        expect(formatAge(48 * H)).toBe("2d");
        expect(formatAge(214 * H)).toBe("8d");
        expect(formatAge(13 * D + 23 * H)).toBe("13d");
    });

    it("counts weeks from 14 days", () => {
        expect(formatAge(14 * D)).toBe("2w");
        expect(formatAge(1238 * H)).toBe("7w");
    });
});
