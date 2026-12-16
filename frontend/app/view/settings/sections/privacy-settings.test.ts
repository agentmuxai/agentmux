// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";

import { PRIVACY_SETTINGS, PRIVACY_SUBJECTS, privacyShown } from "./privacy-settings";

const ROOT = join(dirname(fileURLToPath(import.meta.url)), "../../../../..");
const schema = JSON.parse(readFileSync(join(ROOT, "schema/settings.json"), "utf8"));
const entries: Record<string, any> = {};
(function collect(o: any) {
    if (!o || typeof o !== "object") return;
    for (const [k, v] of Object.entries(o)) {
        if (/^(model|provider):privacy:/.test(k)) entries[k] = v;
        else collect(v);
    }
})(schema);

describe("the privacy level rows", () => {
    it("have exactly the keys the schema lists, each with the schema's default", () => {
        expect(PRIVACY_SUBJECTS.map((s) => s.key).sort()).toEqual(Object.keys(entries).sort());
        for (const s of PRIVACY_SUBJECTS) expect(s.defaultLevel, s.key).toBe(entries[s.key].default);
    });

    it("keeps the model routes under model:privacy: and the harnesses under provider:privacy:", () => {
        for (const s of PRIVACY_SUBJECTS) expect(s.key).toBe(`${s.kind === "route" ? "model" : "provider"}:privacy:${s.id}`);
    });

    it("has a search entry for each row, found by its setting key", () => {
        expect(Object.keys(PRIVACY_SETTINGS)).toHaveLength(PRIVACY_SUBJECTS.length);
        for (const s of PRIVACY_SUBJECTS) {
            expect(s.entry.id).toBe(`advanced.privacy.${s.id}`);
            expect(s.entry.keywords).toContain(s.key);
        }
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
