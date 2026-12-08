// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// A small JSON Schema checker for the benchmark's result files, and the schema files' loader. It supports the subset the
// schemas use (type, enum, required, properties, additionalProperties, items, minimum) so the harness has no dependency.

import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));

/** The newest result-file schema version. A change to the run or summary shape bumps it. */
export const SCHEMA_VERSION = 1;

/** Loads `schema/<name>.schema.json` ("run" or "summary"). */
export function loadSchema(name) {
    return JSON.parse(readFileSync(join(here, "..", "schema", `${name}.schema.json`), "utf8"));
}

function typeOf(value) {
    if (value === null) return "null";
    if (Array.isArray(value)) return "array";
    if (Number.isInteger(value)) return "integer";
    return typeof value;
}

const typeMatches = (want, value) => {
    const got = typeOf(value);
    return want === got || (want === "number" && got === "integer");
};

/** The problems of `value` against `schema`, as "path: what" strings; an empty list means it conforms. */
export function check(schema, value, path = "$") {
    const problems = [];
    if (schema.type) {
        const wants = Array.isArray(schema.type) ? schema.type : [schema.type];
        if (!wants.some((w) => typeMatches(w, value))) return [`${path}: expected ${wants.join(" or ")}, got ${typeOf(value)}`];
    }
    if (schema.enum && !schema.enum.includes(value)) problems.push(`${path}: ${JSON.stringify(value)} is not one of ${schema.enum.join(", ")}`);
    if (typeof value === "number" && schema.minimum !== undefined && value < schema.minimum) problems.push(`${path}: ${value} is below ${schema.minimum}`);
    if (Array.isArray(value) && schema.items) value.forEach((item, i) => problems.push(...check(schema.items, item, `${path}[${i}]`)));
    if (value && typeof value === "object" && !Array.isArray(value)) {
        for (const key of schema.required ?? []) if (!(key in value)) problems.push(`${path}: missing ${key}`);
        const props = schema.properties ?? {};
        for (const [key, v] of Object.entries(value)) {
            if (props[key]) problems.push(...check(props[key], v, `${path}.${key}`));
            else if (schema.additionalProperties === false) problems.push(`${path}: unexpected ${key}`);
            else if (schema.additionalProperties && typeof schema.additionalProperties === "object") problems.push(...check(schema.additionalProperties, v, `${path}.${key}`));
        }
    }
    return problems;
}

/** Throws an Error listing every problem when `run` is not a valid run file of the current schema version. */
export function assertRun(run) {
    const problems = check(loadSchema("run"), run);
    if (problems.length) throw new Error(`run file is not valid:\n  ${problems.join("\n  ")}`);
}

/** Throws an Error listing every problem when `summary` is not a valid summary file. */
export function assertSummary(summary) {
    const problems = check(loadSchema("summary"), summary);
    if (problems.length) throw new Error(`summary file is not valid:\n  ${problems.join("\n  ")}`);
}
