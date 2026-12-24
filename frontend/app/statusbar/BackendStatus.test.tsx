// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// The status bar's backend chip shows srv's uptime as a live clock, updated on every sysinfo tick: `m:ss`, `h:mm:ss`
// and `d:hh:mm:ss`. It needs no host start time, so a page with none (headless, AgentMux Web) shows it too.

import { cleanup, render } from "@solidjs/testing-library";
import { createSignal } from "solid-js";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const h = vi.hoisted(() => ({
    tick: null as null | ((data: unknown) => void),
    status: null as null | ReturnType<typeof import("solid-js").createSignal<"connecting" | "running" | "crashed">>,
}));

vi.mock("@/store/global", () => ({
    atoms: { backendStatusAtom: () => h.status![0]() },
    backendDeathInfoAtom: () => null,
    getApi: () => ({ getBackendInfo: () => Promise.resolve({ version: "0.0.0" }) }),
    setBackendStatusAtom: () => {},
    termRendererAtom: () => "dom",
}));
vi.mock("@/store/backendStatus", () => ({ setRestartInProgress: () => {} }));
vi.mock("@/app/store/mps", () => ({
    onMuxEvent: (_event: string, cb: (data: unknown) => void) => {
        h.tick = cb;
        return () => {};
    },
}));
vi.mock("@/app/store/health-signals", () => ({
    healthSignals: () => [],
    startHealthSignals: () => () => {},
    worstHealthLevel: () => "normal",
}));
vi.mock("@/app/store/health-signals-text", () => ({ healthLabel: () => "" }));
vi.mock("@/app/init/incidents", () => ({ hasOpenIncident: () => false }));
vi.mock("@/util/gpuutil", () => ({ getGpuInfo: () => ({ classification: "hardware" }) }));
vi.mock("./HealthNotices", () => ({ HealthNotices: () => null }));
vi.mock("./RecentIncidents", () => ({ RecentIncidents: () => null }));

import { BackendStatus } from "./BackendStatus";

const chip = (container: HTMLElement) => container.querySelector<HTMLElement>(".stat-uptime");

beforeEach(() => {
    h.status = createSignal<"connecting" | "running" | "crashed">("running");
    h.tick = null;
});
afterEach(cleanup);

describe("the backend chip's uptime", () => {
    it("shows nothing until a sysinfo tick brings a reading", () => {
        const { container } = render(() => <BackendStatus />);
        expect(chip(container)).toBeNull();
    });

    it("shows the clock and moves it on every tick, with no host start time", () => {
        const { container } = render(() => <BackendStatus />);
        h.tick!({ uptime_secs: 45 });
        expect(chip(container)?.textContent).toBe("0:45");
        h.tick!({ uptime_secs: 46 });
        expect(chip(container)?.textContent).toBe("0:46");
        h.tick!({ uptime_secs: 3 * 3600 + 4 * 60 + 5 });
        expect(chip(container)?.textContent).toBe("3:04:05");
        h.tick!({ uptime_secs: 2 * 86400 + 3 * 3600 + 4 * 60 + 5 });
        expect(chip(container)?.textContent).toBe("2:03:04:05");
    });

    it("widens in the same three steps as before", () => {
        const { container } = render(() => <BackendStatus />);
        h.tick!({ uptime_secs: 59 });
        expect(chip(container)?.style.minWidth).toBe("5ch");
        h.tick!({ uptime_secs: 3600 });
        expect(chip(container)?.style.minWidth).toBe("8ch");
        h.tick!({ uptime_secs: 86400 });
        expect(chip(container)?.style.minWidth).toBe("12ch");
    });

    it("is not shown while the backend is not running", () => {
        const { container } = render(() => <BackendStatus />);
        h.tick!({ uptime_secs: 90 });
        expect(chip(container)?.textContent).toBe("1:30");
        h.status![1]("crashed");
        expect(chip(container)).toBeNull();
    });
});
