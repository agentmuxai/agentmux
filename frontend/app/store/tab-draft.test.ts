// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** AgentMux reloads an idle window by itself to free memory: words typed on an empty tab must hold that back. */

import { afterEach, describe, expect, it, vi } from "vitest";

const hub = vi.hoisted(() => ({ tabids: ["t1"] }));
vi.mock("./window-identity", () => ({ workspace: () => ({ tabids: hub.tabids }) }));

import { recycleBlockers } from "./recycle-blockers";
import { setDraft } from "./tab-draft";

afterEach(() => {
    hub.tabids = ["t1"];
    setDraft("t1", "");
});

describe("words typed on an empty tab", () => {
    it("keep the window from reloading itself until they are sent or cleared", () => {
        expect(recycleBlockers()).toEqual([]);
        setDraft("t1", "plan the release");
        expect(recycleBlockers()).toHaveLength(1);
        setDraft("t1", "");
        expect(recycleBlockers()).toEqual([]);
    });

    it("no longer hold the window once their tab is closed", () => {
        setDraft("t1", "plan the release");
        hub.tabids = ["t2"];
        expect(recycleBlockers()).toEqual([]);
    });
});
