// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The frontend uses String.replaceAll, Object.hasOwn, Array.findLastIndex, Intl.ListFormat and Error's `cause`. The
// type check must name a library that has them; it once got them only because a development dependency's types pulled in
// a newer one, and the check broke when that dependency went away.
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";

const ROOT = join(dirname(fileURLToPath(import.meta.url)), "..");

describe("tsconfig.json", () => {
    it("names a library with the language features the frontend uses", () => {
        const text = readFileSync(join(ROOT, "tsconfig.json"), "utf8");
        const lib = JSON.parse(text.replace(/^\s*\/\/.*$/gm, "")).compilerOptions.lib.map((l) => l.toLowerCase());
        expect(lib.some((l) => l === "esnext" || /^es(202[3-9]|20[3-9]\d)$/.test(l)), lib.join(",")).toBe(true);
    });
});
