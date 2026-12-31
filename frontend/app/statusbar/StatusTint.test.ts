// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { describe, expect, it } from "vitest";
import { tintParts } from "./StatusTint";

const kinds = (text: string) => tintParts(text).map((p) => `${p.kind}:${p.text}`);

describe("a readout cut into name, number and unit", () => {
    it.each([
        ["CPU 12%", ["l:CPU ", "n:12", "u:%"]],
        ["9.6G/63G", ["n:9.6", "u:G", "u:/", "n:63", "u:G"]],
        ["1.2 MB/s", ["n:1.2", "u: MB", "u:/", "l:s"]],
    ])("%s", (text, parts) => {
        expect(kinds(text)).toEqual(parts);
    });

    it("keeps every character", () => {
        const text = "Free 12% (34 GB) 1,5 Go";
        expect(tintParts(text).map((p) => p.text).join("")).toBe(text);
    });
});
