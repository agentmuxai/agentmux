// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { describe, expect, it } from "vitest";
import { fitChipLabel, unknownAccount } from "./account-unknown";

describe("the unknown-address chip", () => {
    it("names Muse, Copilot and Grok, and no other provider", () => {
        expect(unknownAccount("muse")?.label).toBe("Muse account (email unknown)");
        expect(unknownAccount("copilot")?.label).toBe("Copilot account (email unknown)");
        expect(unknownAccount("grok")?.why).toContain("Grok has not told AgentMux which address");
        expect(unknownAccount("claude")).toBeUndefined();
        expect(unknownAccount(undefined)).toBeUndefined();
    });

    it("keeps the whole label when it fits, else gives way to a short statement before cutting", () => {
        const long = unknownAccount("muse")!.label;
        expect(fitChipLabel(long, 40, "muse")).toBe(long);
        expect(fitChipLabel(long, 15, "muse")).toBe("Muse (no email)");
        expect(fitChipLabel(long, 12, "muse")).toBe("Muse (no em…");
        expect(fitChipLabel(long, 7, "muse")).toBe("Muse (…");
    });

    it("cuts an address in the middle as before", () => {
        expect(fitChipLabel("taylor.m@mail.dev", 15, "muse")).toBe("taylo…@mail.dev");
        expect(fitChipLabel("taylor.m@mail.dev", 15, "claude")).toBe("taylo…@mail.dev");
    });
});
