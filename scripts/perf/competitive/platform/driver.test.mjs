// @vitest-environment node
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { describe, expect, it } from "vitest";
import { DRIVER_METHODS, assertDriver } from "./driver.mjs";

const complete = () => Object.fromEntries(Object.keys(DRIVER_METHODS).map((m) => [m, m === "os" ? "linux" : m === "metric" ? "pss" : () => {}]));

describe("assertDriver", () => {
    it("accepts a complete driver", () => expect(assertDriver(complete()).os).toBe("linux"));
    it("names every missing member", () => {
        const d = complete();
        delete d.firstEcho;
        d.os = undefined;
        d.metric = 3;
        expect(() => assertDriver(d, "fake")).toThrow("fake lacks: os, metric, firstEcho");
        expect(() => assertDriver(undefined)).toThrow(/not an object/);
    });
});
