// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { describe, expect, it } from "vitest";
import {
    resolveToolRowLineHeight,
    TOOL_ROW_LINE_HEIGHT_DEFAULT,
    TOOL_ROW_LINE_HEIGHT_MAX,
    TOOL_ROW_LINE_HEIGHT_MIN,
} from "./tool-row-line-height";

describe("resolveToolRowLineHeight", () => {
    it("is a bit shorter by default than the 1.35 the rows took before the setting", () => {
        expect(TOOL_ROW_LINE_HEIGHT_DEFAULT).toBe(1.25);
        expect(TOOL_ROW_LINE_HEIGHT_DEFAULT).toBeLessThan(1.35);
        expect(resolveToolRowLineHeight(undefined)).toBe(TOOL_ROW_LINE_HEIGHT_DEFAULT);
    });

    it("takes a number in range as it is", () => {
        expect(resolveToolRowLineHeight(1.1)).toBe(1.1);
        expect(resolveToolRowLineHeight(1.5)).toBe(1.5);
    });

    it("holds a number outside the range to its edge", () => {
        expect(resolveToolRowLineHeight(0.2)).toBe(TOOL_ROW_LINE_HEIGHT_MIN);
        expect(resolveToolRowLineHeight(-3)).toBe(TOOL_ROW_LINE_HEIGHT_MIN);
        expect(resolveToolRowLineHeight(40)).toBe(TOOL_ROW_LINE_HEIGHT_MAX);
    });

    it("takes anything that is not a finite number as the default", () => {
        for (const bad of [null, "1.5", true, NaN, Infinity, {}, []]) {
            expect(resolveToolRowLineHeight(bad)).toBe(TOOL_ROW_LINE_HEIGHT_DEFAULT);
        }
    });
});
