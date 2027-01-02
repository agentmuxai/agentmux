// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";
import { addedFlags, IGNORED_EVENTS, KNOWN_EVENTS, launchArgs, Session, stopARunningTurn } from "./claude-version-contract.mjs";

const ROOT = join(dirname(fileURLToPath(import.meta.url)), "..", "..");

describe("the Claude version contract", () => {
    it("runs the CLI with the arguments AgentMux starts an agent with", () => {
        const args = launchArgs(readFileSync(join(ROOT, "crates/srv-core/src/backend/providers/claude.rs"), "utf8"));
        expect(args).toContain("--permission-prompt-tool");
        expect(args.slice(0, 4)).toEqual(["--input-format", "stream-json", "--output-format", "stream-json"]);
        const catalog = readFileSync(join(ROOT, "frontend/app/view/agent/providers/catalog.ts"), "utf8");
        expect(catalog).toContain(`persistentLaunchArgs: [${args.map((a) => JSON.stringify(a)).join(", ")}]`);
    });

    it("tries every flag a tool limit puts on a launch", () => {
        const limit = readFileSync(join(ROOT, "crates/srv-core/src/agents/tool_limit.rs"), "utf8");
        const passed = [...limit.split("#[cfg(test)]")[0].matchAll(/"(--[a-zA-Z-]+)"/g)].map((m) => m[1]);
        const tried = [...addedFlags({}), "--strict-mcp-config"];
        expect(passed.length).toBeGreaterThan(0);
        expect(passed.filter((flag) => !tried.includes(flag))).toEqual([]);
    });

    it("does not take a result sent before the stop for one that answers it", async () => {
        let stopped = false;
        const session = { events: [{ type: "result" }], interrupt: () => (stopped = true), next: async () => ({}) };
        await expect(stopARunningTurn(session, 0, () => true)).rejects.toThrow("ended before it could be stopped");
        expect(stopped).toBe(false);
    });

    it("reports a CLI that exits at once and does not crash on the broken pipe", async () => {
        const session = new Session(process.execPath, ["-e", "process.exit(1)"], {});
        session.say("x".repeat(8 << 20));
        await expect(session.next((e) => e.type === "result", 0, "a result")).rejects.toThrow("the CLI exited before");
    });

    it("does not count a line as read and passed over at once", () => {
        expect([...IGNORED_EVENTS].filter((type) => KNOWN_EVENTS.has(type))).toEqual([]);
    });
});
