// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * An activity row's time reads in hours from an hour up ("8h 51m", not "531m 45s"). Only the row's: the shared
 * `formatElapsedCompact`, which the working row, the status line and the pending panel use, says what it did.
 */

import { cleanup, render } from "@solidjs/testing-library";
import { createSignal } from "solid-js";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { formatElapsedCompact } from "@/util/format-time";
import { ActivityRow } from "./ActivityRow";
import type { PinnedActivity } from "../../../agent-model/activity-types";

const NOW = 100_000_000;
const MIN = 60_000;
const HOUR = 60 * MIN;

beforeEach(() => {
    vi.useFakeTimers();
    vi.setSystemTime(NOW);
});

afterEach(() => {
    cleanup();
    vi.useRealTimers();
});

function shown(over: Partial<PinnedActivity>): string | null {
    const [a] = createSignal<PinnedActivity | undefined>({
        id: "bg-1",
        kind: "tool",
        title: "Bash",
        status: "running",
        startedAt: NOW,
        canStop: false,
        ...over,
    });
    const { container } = render(() => (
        <ActivityRow activity={a} expanded={() => false} leaving={() => false} onToggle={() => {}} onStop={() => {}} onDismiss={() => {}} />
    ));
    return container.querySelector(".agent-activity-elapsed")?.textContent ?? null;
}

describe("ActivityRow, the time from an hour up", () => {
    it("reads in hours and minutes for a running row", () => {
        expect(shown({ startedAt: NOW - (8 * HOUR + 51 * MIN + 45_000) })).toBe("8h 51m");
        cleanup();
        expect(shown({ startedAt: NOW - HOUR })).toBe("1h 0m");
    });

    it("reads in hours for a finished row's final time", () => {
        expect(shown({ status: "done", startedAt: NOW - 3 * HOUR, endedAt: NOW - HOUR })).toBe("2h 0m");
    });

    it("reads in hours in an unknown row's last-seen line", () => {
        expect(shown({ status: "unknown", startedAt: NOW - 3 * HOUR, endedAt: NOW - (2 * HOUR + 5 * MIN) })).toBe(
            "seen 2h 5m ago"
        );
    });

    it("stays as it was under an hour", () => {
        expect(shown({ startedAt: NOW - (4 * MIN + 12_000) })).toBe("4m 12s");
        cleanup();
        expect(shown({ startedAt: NOW - 4 * MIN })).toBe("4m 0s");
        cleanup();
        expect(shown({ startedAt: NOW - (HOUR - 1) })).toBe("59m 59s");
    });

    it("leaves the shared formatter, and so the other places that show a time, as they were", () => {
        expect(formatElapsedCompact(HOUR)).toBe("60m 0s");
        expect(formatElapsedCompact(8 * HOUR + 51 * MIN + 45_000)).toBe("531m 45s");
    });
});
