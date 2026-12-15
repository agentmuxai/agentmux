// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { describe, expect, it } from "vitest";
import { addressToUrl } from "./browser-nav-address";

describe("what the address bar navigates to", () => {
    it("keeps a data: address, which is the recovery page a pane reloads onto, and never makes it a search", () => {
        const recovery = "data:text/html;charset=utf-8,%3Ctitle%3EAgentMux%20%E2%80%94%20Recovery%3C%2Ftitle%3E";
        expect(addressToUrl(recovery)).toBe(recovery);
        expect(addressToUrl("DATA:text/html,x")).toBe("DATA:text/html,x");
    });

    it("still turns a bare host into https and plain words into a search", () => {
        expect(addressToUrl("example.com")).toBe("https://example.com");
        expect(addressToUrl("about:blank")).toBe("about:blank");
        expect(addressToUrl("two words")).toBe("https://www.google.com/search?q=two%20words");
    });
});
