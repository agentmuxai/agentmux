// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { describe, expect, it } from "vitest";
import { accountKindLabel, googleAccountKind } from "./google-account-kind";

describe("googleAccountKind", () => {
    it("takes gmail.com and googlemail.com for personal, in any case", () => {
        expect(googleAccountKind("a@gmail.com")).toBe("personal");
        expect(googleAccountKind("A@GoogleMail.com")).toBe("personal");
    });

    it("takes any other domain for a Workspace account", () => {
        expect(googleAccountKind("a@example.org")).toBe("workspace");
        expect(googleAccountKind(" a@sub.example.org ")).toBe("workspace");
    });

    it("reads no kind from what is not an address", () => {
        for (const bad of [undefined, "", "gmail.com", "@gmail.com", "a@", "no at"]) expect(googleAccountKind(bad), String(bad)).toBeUndefined();
    });
});

describe("accountKindLabel", () => {
    const label = (k: "personal" | "workspace") => (k === "personal" ? "personal Google account" : "Workspace account");

    it("says it for an agy agent only", () => {
        expect(accountKindLabel("agy", "a@gmail.com", label)).toBe("personal Google account");
        expect(accountKindLabel("agy", "a@example.org", label)).toBe("Workspace account");
        expect(accountKindLabel("claude", "a@gmail.com", label)).toBeUndefined();
        expect(accountKindLabel("agy", undefined, label)).toBeUndefined();
    });
});
