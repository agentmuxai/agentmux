// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";

import { agentPrivacy, privacyShown } from "./privacy-level";

const ROOT = join(dirname(fileURLToPath(import.meta.url)), "../../../..");
const cases: { settings: Record<string, unknown>; provider: string; route: string | null; level: string }[] = JSON.parse(
    readFileSync(join(ROOT, "crates/srv-core/src/privacy_cases.json"), "utf8"),
);

describe("agentPrivacy", () => {
    it("gives the answers the Rust function gives, on the cases both read", () => {
        expect(cases.length).toBeGreaterThan(20);
        for (const c of cases) expect(agentPrivacy(c.settings, c.provider, c.route), JSON.stringify(c)).toBe(c.level);
    });
});

describe("privacyShown", () => {
    it("shows a stored level, in any case, and the default for anything else", () => {
        expect(privacyShown("private", "limited")).toBe("private");
        expect(privacyShown(" Trusted ", "limited")).toBe("trusted");
        expect(privacyShown(undefined, "trusted")).toBe("trusted");
        expect(privacyShown("public", "limited")).toBe("limited");
        expect(privacyShown(3, "private")).toBe("private");
    });
});
