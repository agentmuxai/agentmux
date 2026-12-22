// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { describe, expect, it } from "vitest";
import { agyRoute, isCloudProjectId, routeChosenByHand, withCloudProject } from "./cloud-project";

describe("isCloudProjectId", () => {
    it("takes Google's project IDs", () => {
        for (const id of ["my-project-123", "sample-project-123", "abcde1", " padded-id-1 "]) expect(isCloudProjectId(id), id).toBe(true);
    });

    it("refuses what is not one", () => {
        for (const id of ["", "short", "Upper-Case-1", "1starts-with-digit", "ends-with-hyphen-", "has_underscore", "has space1", "x".repeat(31)]) {
            expect(isCloudProjectId(id), id).toBe(false);
        }
    });
});

describe("routeChosenByHand", () => {
    it("is true for a key, Google Cloud credentials or a project, as an object or a JSON string", () => {
        for (const name of ["GEMINI_API_KEY", "AGY_ADC_AUTH", "GOOGLE_CLOUD_PROJECT", "AGY_VERTEX_CREDENTIALS_ENTRY"]) {
            expect(routeChosenByHand({ [name]: "x" }), name).toBe(true);
            expect(routeChosenByHand(JSON.stringify({ [name]: "x" })), name).toBe(true);
        }
    });

    it("is false for nothing, an empty value, a location alone, or what is not an environment", () => {
        for (const env of [undefined, null, {}, { GEMINI_API_KEY: " " }, { GOOGLE_CLOUD_LOCATION: "global" }, "not json", "[]", 7]) {
            expect(routeChosenByHand(env), JSON.stringify(env)).toBe(false);
        }
    });
});

describe("agyRoute", () => {
    it("names Google Cloud for ADC or a saved credential, a key for a Gemini key, as an object or a JSON string", () => {
        expect(agyRoute({ AGY_ADC_AUTH: "true", GOOGLE_CLOUD_PROJECT: "proj-12345" })).toBe("vertex");
        expect(agyRoute(JSON.stringify({ AGY_VERTEX_CREDENTIALS_ENTRY: "some-entry" }))).toBe("vertex");
        expect(agyRoute({ GEMINI_API_KEY: "x" })).toBe("key");
        expect(agyRoute({ GEMINI_API_KEY: "x", AGY_ADC_AUTH: "1" }), "ADC wins, as srv's sign_in_of").toBe("vertex");
    });

    it("is undefined for the account's own sign-in: nothing, a project alone, ADC off, or not an environment", () => {
        for (const env of [undefined, {}, { GOOGLE_CLOUD_PROJECT: "proj-12345" }, { AGY_ADC_AUTH: "false" }, { GEMINI_API_KEY: " " }, "not json", 7]) {
            expect(agyRoute(env), JSON.stringify(env)).toBeUndefined();
        }
    });
});

describe("withCloudProject", () => {
    it("adds the four lines to an empty environment", () => {
        expect(withCloudProject("", "proj-12345")).toBe(
            "AGY_ADC_AUTH=true\nGOOGLE_CLOUD_PROJECT=proj-12345\nGOOGLE_CLOUD_QUOTA_PROJECT=proj-12345\nGOOGLE_CLOUD_LOCATION=global\n",
        );
        expect(withCloudProject(undefined, "proj-12345")).toContain("GOOGLE_CLOUD_PROJECT=proj-12345");
    });

    it("keeps every other line and comment, and replaces an earlier project instead of stacking a second", () => {
        const before = "# my notes\nFOO=bar\nGOOGLE_CLOUD_PROJECT=old-project-1\n\nAGY_ADC_AUTH=false\nGEMINI_API_KEY=vault:k\n";
        const after = withCloudProject(before, "new-project-1");
        expect(after.split("\n")).toEqual([
            "# my notes",
            "FOO=bar",
            "",
            "GEMINI_API_KEY=vault:k",
            "AGY_ADC_AUTH=true",
            "GOOGLE_CLOUD_PROJECT=new-project-1",
            "GOOGLE_CLOUD_QUOTA_PROJECT=new-project-1",
            "GOOGLE_CLOUD_LOCATION=global",
            "",
        ]);
        expect(after).not.toContain("old-project-1");
    });

    it("trims the ID and is the same when applied twice", () => {
        const once = withCloudProject("FOO=bar", "  proj-12345 ");
        expect(once).toContain("GOOGLE_CLOUD_PROJECT=proj-12345\n");
        expect(withCloudProject(once, "proj-12345")).toBe(once);
    });
});
