// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** The age said beside a pane's line is the age of that line, whenever it is the agent's own. */

import { describe, expect, it } from "vitest";
import { META_LIVE_PHRASE, META_LIVE_PHRASE_AT, META_LIVE_PHRASE_SRC, readPaneSummary, readPaneSummaryAgeMs } from "./swarm-line";

const NOW = 1_800_000_000_000;
const HOUR = 60 * 60_000;

describe("the age of a pane's line", () => {
    it("is said for an old status line that stands in for a missing title", () => {
        const meta = { [META_LIVE_PHRASE]: "Fixing the build", [META_LIVE_PHRASE_AT]: NOW - 5 * HOUR, [META_LIVE_PHRASE_SRC]: "agent" };
        expect(readPaneSummary(meta, NOW)).toBe("Fixing the build");
        expect(readPaneSummaryAgeMs(meta, NOW)).toBe(5 * HOUR);
    });
});
