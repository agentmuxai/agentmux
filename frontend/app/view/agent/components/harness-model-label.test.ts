// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { describe, expect, it } from "vitest";
import { harnessModelLabel } from "./harness-model-label";

describe("harnessModelLabel", () => {
    it("shows the model of the DeepSeek Harness's route-and-model pair, not the JSON", () => {
        expect(harnessModelLabel('["deepseek-official","deepseek-v4-flash"]')).toBe("deepseek-v4-flash");
        expect(harnessModelLabel('["deepseek-official", "deepseek-v4-pro"]')).toBe("deepseek-v4-pro");
    });

    it("leaves every other value as it is", () => {
        for (const v of ["deepseek-v4-flash", "amazon-bedrock/us.anthropic.claude-opus-5-5", "", "[not json", "[]", "[1,2]", '["a",""]', "[\"a\", 3]"]) {
            expect(harnessModelLabel(v)).toBe(v);
        }
    });
});
