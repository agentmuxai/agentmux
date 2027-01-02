// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** The stylesheet that draws a harness's logo before an agent's link. */

import { describe, expect, it } from "vitest";
import { PROVIDERS } from "@/app/view/agent/providers/catalog";
import { hasMark, markStyles } from "./agent-marks";

/** The declarations of the rule that draws `harness`'s logo, with its picture decoded. */
function rule(harness: string): string {
    const line = markStyles()
        .split("\n")
        .find((l) => l.startsWith(`a.link-icon--agent[data-harness="${harness}"]::before{`));
    return decodeURIComponent(line ?? "");
}

describe("the harness logos", () => {
    it("there is one for every harness in the catalog", () => {
        expect(Object.keys(PROVIDERS).filter((id) => !hasMark(id))).toEqual([]);
    });

    it("holds each logo once", () => {
        const rules = markStyles().split("\n");
        expect(rules).toHaveLength(Object.keys(PROVIDERS).length);
        expect(new Set(rules.map((r) => r.split("::before")[0])).size).toBe(rules.length);
    });

    it("draws a logo with colours in its own", () => {
        expect(rule("claude")).toContain("#D97757");
        expect(rule("claude")).not.toContain("currentColor;mask");
    });

    it("draws GitHub Copilot with the monochrome mark in the link's theme colour", () => {
        expect(rule("copilot")).toContain("GitHub Copilot");
        expect(rule("copilot")).toContain("background:currentColor;mask:");
    });

    it("draws a logo with no colours in the link's, so it reads on a dark and a light theme", () => {
        for (const harness of ["grok", "opencode", "hermes"]) expect(rule(harness)).toContain("background:currentColor;mask:");
    });

    it("leaves off the white tile behind the Codex logo", () => {
        expect(rule("codex")).toContain("linearGradient");
        expect(rule("codex")).not.toContain('fill="#fff"');
    });
});
