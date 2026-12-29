// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The Working row in a tab nobody can see: it stays mounted, and its status line does not type itself out nor its spinner
 * turn. This counts the row's DOM changes over two seconds of a running turn.
 */

import { cleanup, render } from "@solidjs/testing-library";
import { createStore } from "solid-js/store";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { AgentDormancyProvider } from "../agent-dormancy";
import { AgentWorkingRow } from "./working-row";

function changesOverTwoSeconds(dormant: boolean): number {
    const [p, setP] = createStore({ loading: true, activitySummary: "Fix the login redirect loop" });
    const { container } = render(() => (
        <AgentDormancyProvider dormant={() => dormant}>
            <AgentWorkingRow loading={p.loading} activitySummary={p.activitySummary} />
        </AgentDormancyProvider>
    ));
    vi.advanceTimersByTime(5_000); // the first line has settled
    const observer = new MutationObserver(() => {});
    observer.observe(container, { subtree: true, childList: true, characterData: true, attributes: true });
    setP("activitySummary", "Review the changes to the settings page");
    vi.advanceTimersByTime(2_000);
    const changes = observer.takeRecords().length;
    observer.disconnect();
    return changes;
}

describe("the Working row in a hidden tab", () => {
    beforeEach(() => {
        localStorage.clear();
        vi.useFakeTimers({ toFake: ["setInterval", "clearInterval", "setTimeout", "clearTimeout", "Date"] });
        vi.setSystemTime(1_800_000_000_000);
    });
    afterEach(() => {
        cleanup();
        vi.useRealTimers();
    });

    it("animates while it is shown (so the count below is not zero by accident)", () => {
        expect(changesOverTwoSeconds(false)).toBeGreaterThan(20);
    });

    it("changes only for its new line and its seconds while it is hidden", () => {
        expect(changesOverTwoSeconds(true)).toBeLessThanOrEqual(6);
    });
});
