// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { describe, expect, it } from "vitest";

const scss = readFileSync(resolve(__dirname, "agent-view.scss"), "utf8");
const tsx = readFileSync(resolve(__dirname, "agent-view-layout.tsx"), "utf8");

describe("--agent-watermark", () => {
    it("is registered as a property that does not inherit, so showing a pane restyles its root alone", () => {
        const rule = /@property\s+--agent-watermark\s*\{([^}]*)\}/.exec(scss);
        expect(rule, "an @property rule for --agent-watermark").not.toBeNull();
        expect(rule![1]).toMatch(/syntax:\s*"\*"/);
        expect(rule![1]).toMatch(/inherits:\s*false/);
    });

    it("is read only by the pane root, which is where the registration cuts the inheritance", () => {
        const readers = scss.split("\n").filter((line) => /var\(--agent-watermark/.test(line));
        expect(readers).toHaveLength(1);
        expect(tsx.match(/--agent-watermark/g)).toHaveLength(1);
    });
});
