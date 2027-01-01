// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// The browser host (headless and AgentMux Web) has no start time to give and no host events to listen to: its
// `getBackendInfo` answers only the version and its `listen` never fires. The backend must still come up as
// running from that answer, and the chip must then show the same live clock as the desktop from srv's sysinfo ticks.

import { cleanup, render } from "@solidjs/testing-library";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const h = vi.hoisted(() => ({ tick: null as null | ((data: unknown) => void) }));

vi.mock("@/store/global", async () => {
    const store = await import("@/store/backendStatus");
    return {
        atoms: { backendStatusAtom: store.backendStatusAtom },
        backendDeathInfoAtom: store.backendDeathInfoAtom,
        getApi: () => ({ getBackendInfo: async () => ({ version: "0.0.0" }) }),
        setBackendStatusAtom: store.setBackendStatusAtom,
        termRendererAtom: () => "dom",
    };
});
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

import { backendStatusAtom, initBackendStatusListeners, setBackendStatusAtom } from "@/store/backendStatus";
import { BackendStatus } from "./BackendStatus";

/** The browser host's AppApi, as far as the backend chip reads it (frontend/web-host/web-api.ts). */
const browserHostApi = {
    listen: async () => () => {},
    getBackendInfo: async () => ({ version: "0.0.0" }),
};

beforeEach(() => {
    h.tick = null;
    setBackendStatusAtom("connecting");
});
afterEach(cleanup);

describe("the backend chip on the browser host", () => {
    it("comes up as running from a version-only answer, with no host event", async () => {
        initBackendStatusListeners(browserHostApi, () => {});
        await vi.waitFor(() => expect(backendStatusAtom()).toBe("running"));
    });

    it("then shows the live clock from the sysinfo ticks, with no start time", async () => {
        initBackendStatusListeners(browserHostApi, () => {});
        await vi.waitFor(() => expect(backendStatusAtom()).toBe("running"));
        const { container } = render(() => <BackendStatus />);
        const chip = () => container.querySelector<HTMLElement>(".stat-uptime");
        expect(chip()).toBeNull();
        h.tick!({ ts: 1, values: {}, uptime_secs: 59 });
        expect(chip()?.textContent).toBe("0:59");
        h.tick!({ ts: 2, values: {}, uptime_secs: 3725 });
        expect(chip()?.textContent).toBe("1:02:05");
    });
});
