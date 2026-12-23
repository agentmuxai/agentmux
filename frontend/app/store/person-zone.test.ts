// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
// @vitest-environment jsdom

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const { say } = vi.hoisted(() => ({ say: vi.fn() }));
vi.mock("./rpc-api", () => ({ RpcApi: { PersonTimeZoneCommand: say } }));
vi.mock("./rpc-util", () => ({ TabRpcClient: {} }));

import { startPersonZone } from "./person-zone";
import { noteSrvConnectionOpened, onSrvInfo } from "./srv-info";

const connect = (caps: Record<string, string>) => {
    noteSrvConnectionOpened();
    onSrvInfo({ version: "1.0.0", serverKind: "web", caps });
};
const comeBack = () => document.dispatchEvent(new Event("visibilitychange"));
const zones = () => say.mock.calls.map((c) => c[1].zone);

describe("the page says the person's time zone", () => {
    let zone = "America/Los_Angeles";
    let stop: () => void;

    beforeEach(() => {
        zone = "America/Los_Angeles";
        say.mockReset().mockResolvedValue(null);
        const real = Intl.DateTimeFormat;
        vi.spyOn(Intl, "DateTimeFormat").mockImplementation(function (...args: ConstructorParameters<typeof Intl.DateTimeFormat>) {
            const f = new real(...args);
            const options = f.resolvedOptions();
            f.resolvedOptions = () => ({ ...options, timeZone: zone });
            return f;
        } as unknown as typeof Intl.DateTimeFormat);
        noteSrvConnectionOpened();
        stop = startPersonZone();
    });
    afterEach(() => {
        stop();
        vi.restoreAllMocks();
    });

    it("on every connect to a server that goes by the page's zone", () => {
        connect({ "time.zone": "page" });
        expect(zones()).toEqual(["America/Los_Angeles"]);
        connect({ "time.zone": "page" });
        expect(zones()).toEqual(["America/Los_Angeles", "America/Los_Angeles"]);
    });

    it("never to a server that goes by its own computer's, or one that doesn't say", () => {
        connect({ "time.zone": "computer" });
        connect({});
        comeBack();
        expect(zones()).toEqual([]);
    });

    it("again on every return to the page: the server may have kept another page's zone, and that page may be gone", () => {
        connect({ "time.zone": "page" });
        comeBack();
        expect(zones()).toEqual(["America/Los_Angeles", "America/Los_Angeles"]);
        zone = "Europe/Berlin";
        comeBack();
        expect(zones()).toEqual(["America/Los_Angeles", "America/Los_Angeles", "Europe/Berlin"]);
    });

    it("again after a refusal, on the next return to the page", async () => {
        vi.spyOn(console, "warn").mockImplementation(() => {});
        say.mockRejectedValueOnce(new Error("not yet"));
        connect({ "time.zone": "page" });
        await Promise.resolve();
        await Promise.resolve();
        comeBack();
        expect(zones()).toEqual(["America/Los_Angeles", "America/Los_Angeles"]);
    });
});
