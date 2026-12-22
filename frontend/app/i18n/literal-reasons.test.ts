// Every file that still holds English, in either literal baseline, says why in `literals.reasons.json`: the baselines
// are at their floor, so what is left is meant to stay (names, example values, code, text for agents). New text
// belongs in the dictionary; a string that must stay literal is listed with its reason.
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";

const here = dirname(fileURLToPath(import.meta.url));
const read = (name: string): Record<string, unknown> => JSON.parse(readFileSync(join(here, name), "utf8"));

describe("the strings that stay literal", () => {
    const listed = new Set([...Object.keys(read("literals.baseline.json")), ...Object.keys(read("literals.code.baseline.json"))]);
    const reasons = read("literals.reasons.json");

    it("have a reason for every file in a baseline", () => {
        expect([...listed].filter((file) => !reasons[file])).toEqual([]);
    });

    it("have no reason left over for a file that is clean now", () => {
        expect(Object.keys(reasons).filter((file) => !listed.has(file))).toEqual([]);
    });
});
