// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Whether a pane named by a row still exists: held by a tab of the window, or not known yet (the button shows then).

import { describe, expect, it, vi } from "vitest";

vi.mock("@/app/store/agent-runtime-live", () => ({ sharedAgentRuntime: () => ({ rows: () => [] }) }));
vi.mock("@/app/store/global", () => ({ workspace: () => null }));
vi.mock("@/store/mos", () => ({ getMuxObjectAtom: () => () => undefined, makeORef: (a: string, b: string) => a + ":" + b }));
import { paneExistsIn } from "./durable-lookup";

const tabs: Record<string, string[] | undefined> = { t1: ["a", "b"], t2: ["c"], loading: undefined };
const blocks = (id: string) => tabs[id];

describe("paneExistsIn", () => {
    it("finds a pane in any tab of the window, mounted or not", () => {
        expect(paneExistsIn("c", ["t1", "t2"], blocks)).toBe(true);
        expect(paneExistsIn("a", ["t2", "t1"], blocks)).toBe(true);
    });

    it("says gone only when every tab has loaded and none holds it", () => {
        expect(paneExistsIn("zzz", ["t1", "t2"], blocks)).toBe(false);
        expect(paneExistsIn("zzz", [], blocks)).toBe(false);
    });

    it("shows the button while a tab has not loaded, so it can still hold the pane", () => {
        expect(paneExistsIn("zzz", ["t1", "loading"], blocks)).toBe(true);
        expect(paneExistsIn("a", ["loading", "t1"], blocks)).toBe(true);
    });
});
