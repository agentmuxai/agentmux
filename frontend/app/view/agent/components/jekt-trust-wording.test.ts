// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { describe, expect, it } from "vitest";
import type { JektMessageNode } from "../../../agent-model/types";
import { deliveryDetail, trustDetail, trustLine } from "./jekt-trust-wording";

describe("a sender that was not checked is said in words", () => {
    const node = { deliveryTier: "host", trust: "not-checked" } as JektMessageNode;

    it.each([
        ["the origin row", trustDetail("not-checked")],
        ["the delivery tag", deliveryDetail(node)],
        ["the needs-you card", trustLine("not-checked", undefined)],
    ])("in %s", (_, text) => {
        expect(text).toContain("Sender not checked: this is from saved history");
        expect(text).not.toContain("not-checked");
    });

    it("leaves a checked sender's label as it is", () => {
        expect(trustDetail("host-verified")).toBe("Trust: host-verified");
        expect(deliveryDetail({ ...node, trust: "host-verified" })).toBe("Delivery: host (host-verified)");
        expect(trustLine("host-verified", undefined)).toBe("Sender proven (host-verified)");
    });
});
