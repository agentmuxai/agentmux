// @vitest-environment jsdom
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { afterEach, describe, expect, it } from "vitest";
import { publishReport, reportRequested, startFromQuery } from "./tour";
import { createLog } from "./transport/log";

afterEach(() => {
    document.body.innerHTML = "";
    delete document.documentElement.dataset.demoSpike;
});

describe("the demo report node", () => {
    it("is only requested by the tour or report query", () => {
        expect(reportRequested("")).toBeNull();
        expect(reportRequested("?mode=seed")).toBeNull();
        expect(reportRequested("?tour=1")).toBe("tour");
        expect(reportRequested("?report=1")).toBe("report");
    });

    it("leaves no visible report node on a plain load", () => {
        const log = createLog();
        startFromQuery(log, "seed", "?mode=seed");
        expect(document.getElementById("demo-spike-report")).toBeNull();
        expect(document.documentElement.dataset.demoSpike).toBeUndefined();
    });

    it("writes the report hidden from the page", () => {
        const log = createLog();
        log.mark("booted");
        publishReport(log, { mode: "seed", tour: false });
        const node = document.getElementById("demo-spike-report") as HTMLPreElement | null;
        expect(node).not.toBeNull();
        expect(node?.hidden).toBe(true);
        expect(node?.textContent).toContain('"marker":"booted"');
        expect(document.documentElement.dataset.demoSpike).toBe("done");
    });
});
