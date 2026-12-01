// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { describe, expect, it } from "vitest";
import { multiIdsOf } from "./drag-types";

describe("multiIdsOf", () => {
    it("is the picked tabs when a pane-tab drag carries several", () => {
        expect(multiIdsOf({ blockId: "b", blockIds: ["a", "b", "c"] })).toEqual(["a", "b", "c"]);
    });

    it("is nothing for a drag of one tab, however it is written", () => {
        expect(multiIdsOf({ blockId: "a" })).toBeUndefined();
        expect(multiIdsOf({ blockId: "a", blockIds: ["a"] })).toBeUndefined();
        expect(multiIdsOf({ blockId: "a", blockIds: [] })).toBeUndefined();
    });

    it("is nothing for a list that is not all block ids", () => {
        expect(multiIdsOf({ blockIds: "a,b" })).toBeUndefined();
        expect(multiIdsOf({ blockIds: ["a", 2, "c"] })).toBeUndefined();
    });
});
