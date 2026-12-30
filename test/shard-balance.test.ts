import { describe, expect, it } from "vitest";
import { dealShards, SLOW_FILES, weightOf } from "./shard-balance";

describe("dealing the test files to CI's shards", () => {
    // The fault this catches: a file that lands in no shard never runs, and CI stays green.
    it("gives every file to exactly one shard, whatever order the files are found in", () => {
        const paths = [
            ...Object.keys(SLOW_FILES),
            ...Array.from({ length: 500 }, (_, i) => `frontend/made-up/${i}.test.ts${i % 3 ? "" : "x"}`),
        ];
        const weight = (p: string) => weightOf(p, p.endsWith("x") ? "jsdom" : "node");
        for (const count of [1, 2, 4, 7]) {
            const dealt = dealShards(paths, count, (p) => p, weight);
            expect(dealt.flat().sort()).toEqual([...paths].sort());
            expect(dealShards([...paths].reverse(), count, (p) => p, weight)).toEqual(dealt);
        }
    });
});
