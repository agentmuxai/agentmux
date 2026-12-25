// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";
import { IGNORED_EVENTS, KNOWN_EVENTS, launchArgs } from "./claude-version-contract.mjs";

const ROOT = join(dirname(fileURLToPath(import.meta.url)), "..", "..");

describe("the Claude version contract", () => {
    it("runs the CLI with the arguments AgentMux starts an agent with", () => {
        const args = launchArgs(readFileSync(join(ROOT, "crates/srv-core/src/backend/providers/claude.rs"), "utf8"));
        expect(args).toContain("--permission-prompt-tool");
        expect(args.slice(0, 4)).toEqual(["--input-format", "stream-json", "--output-format", "stream-json"]);
        const catalog = readFileSync(join(ROOT, "frontend/app/view/agent/providers/catalog.ts"), "utf8");
        expect(catalog).toContain(`persistentLaunchArgs: [${args.map((a) => JSON.stringify(a)).join(", ")}]`);
    });

    it("does not count a line as read and passed over at once", () => {
        expect([...IGNORED_EVENTS].filter((type) => KNOWN_EVENTS.has(type))).toEqual([]);
    });
});
