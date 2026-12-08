// @vitest-environment node
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { describe, expect, it } from "vitest";
import { assertRun, check, loadSchema, SCHEMA_VERSION } from "./schema.mjs";
import { sampleRun } from "./testdata.mjs";

describe("check", () => {
    const schema = { type: "object", required: ["a"], properties: { a: { type: "integer", minimum: 1 }, b: { enum: ["x", "y"] }, c: { type: ["string", "null"] }, d: { type: "array", items: { type: "number" } } }, additionalProperties: false };

    it("accepts a conforming value", () => {
        expect(check(schema, { a: 2, b: "x", c: null, d: [1, 2.5] })).toEqual([]);
    });
    it("names every problem with its path", () => {
        const problems = check(schema, { a: 0, b: "z", c: 3, d: [1, "q"], e: 1 });
        expect(problems).toEqual(
            expect.arrayContaining([
                "$.a: 0 is below 1",
                "$.b: \"z\" is not one of x, y",
                "$.c: expected string or null, got integer",
                "$.d[1]: expected number, got string",
                "$: unexpected e",
            ]),
        );
        expect(check(schema, {})).toEqual(["$: missing a"]);
    });
    it("tells an integer from a fraction", () => {
        expect(check({ type: "integer" }, 1.5)).toEqual(["$: expected integer, got number"]);
        expect(check({ type: "number" }, 1)).toEqual([]);
    });
});

describe("the run schema", () => {
    it("is at the current version, and the sample run conforms", () => {
        expect(sampleRun().schemaVersion).toBe(SCHEMA_VERSION);
        expect(() => assertRun(sampleRun())).not.toThrow();
    });
    it("rejects a run with a missing host, a wrong os, or a stray marker", () => {
        const run = sampleRun();
        delete run.host;
        expect(() => assertRun(run)).toThrow(/missing host/);
        expect(() => assertRun({ ...sampleRun(), host: { ...sampleRun().host, os: "beos" } })).toThrow(/beos/);
        expect(() => assertRun({ ...sampleRun(), markers: { t9Ms: 1 } })).toThrow(/unexpected t9Ms/);
    });
    it("lists the same required keys as the schema file's properties", () => {
        const schema = loadSchema("run");
        for (const key of schema.required) expect(schema.properties).toHaveProperty(key);
    });
});
