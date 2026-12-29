// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** The line a turn leaves behind says "Worked" only when the turn was not cut off by the end of its process. */

import { cleanup, render } from "@solidjs/testing-library";
import { afterEach, describe, expect, it } from "vitest";

import { parseTurnLedger } from "@/app/store/agent-pane-state/turn-ledger";
import { AgentWorkingRow } from "./working-row";

type Props = Parameters<typeof AgentWorkingRow>[0];

/** The row after a turn of three seconds that ended as `end`, in a pane that has had a result before. */
function lineOf(end: "completed" | "exited", failed = false): string {
    const ledger = parseTurnLedger({ turn_id: 7, seq: 3, started_at_ms: 1_000, active: false, passes: 1, ended_at_ms: 4_000, end });
    const stats = { duration_ms: 9_000 } as Props["sessionStats"];
    const { container } = render(() => <AgentWorkingRow loading={false} sessionStats={stats} turnLedger={ledger} failed={failed} />);
    return container.querySelector(".agent-working-row-left")?.textContent ?? "";
}

afterEach(cleanup);

describe("the line of a turn that is over", () => {
    it("says a turn whose process ended under it was stopped", () => {
        expect(lineOf("exited")).toBe("Stopped  ·  3s");
    });

    it("says a turn that ended in an error failed", () => {
        expect(lineOf("completed", true)).toBe("Failed  ·  3s");
    });

    it("says a finished turn worked", () => {
        expect(lineOf("completed")).toBe("✓ Worked  ·  3s");
    });
});
