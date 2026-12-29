// @vitest-environment node
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { describe, expect, it } from "vitest";
import { findings } from "./check-unused-files.mjs";

describe("check-unused-files", () => {
    it("reports an unused file git tracks and leaves out one it does not", () => {
        const report = { files: ["frontend/a.ts", "scratch/try.mjs"], issues: [] };
        expect(findings(report, new Set(["frontend/a.ts"]))).toEqual(["unused file: frontend/a.ts"]);
    });

    it("leaves out what knip says about a file git does not track", () => {
        const issues = [
            { file: "scratch/try.mjs", unlisted: [{ name: "lodash" }], unresolved: [{ name: "./gone" }] },
            { file: "frontend/b.ts", unlisted: [{ name: "left-pad" }] },
        ];
        expect(findings({ files: [], issues }, new Set(["frontend/b.ts"]))).toEqual(["unlisted: left-pad (frontend/b.ts)"]);
    });

    it("reports a dependency that is unused or not listed", () => {
        const issues = [
            { file: "package.json", dependencies: [{ name: "left-pad" }], devDependencies: [] },
            { file: "frontend/b.ts", unlisted: [{ name: "lodash" }] },
        ];
        expect(findings({ files: [], issues }, new Set(["package.json", "frontend/b.ts"]))).toEqual([
            "dependencies: left-pad (package.json)",
            "unlisted: lodash (frontend/b.ts)",
        ]);
    });
});
