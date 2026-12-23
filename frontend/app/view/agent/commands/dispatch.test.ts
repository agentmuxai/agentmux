// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// What a command answers is said where the person is looking. The log it also goes to is in the shell drawer,
// which is closed by default.

import { beforeEach, describe, expect, it, vi } from "vitest";

const pushed = vi.hoisted(() => [] as { title: string; message: string; type?: string; history?: boolean }[]);
vi.mock("@/app/store/flash-notifications", async (importOriginal) => ({
    ...(await importOriginal<typeof import("@/app/store/flash-notifications")>()),
    pushNotification: (n: (typeof pushed)[number]) => void pushed.push(n),
}));

import { dispatchSlashCommand } from "./dispatch";
import { SlashCommandRegistry } from "./registry";
import type { SlashCommandContext, SlashResult } from "./types";

const log = vi.fn();
let agentName: string | undefined;
const ctx = { log, block: () => ({ meta: { agentName } }) } as unknown as SlashCommandContext;

function registryAnswering(result: SlashResult, arg: "none" | "model" = "none"): SlashCommandRegistry {
    const registry = new SlashCommandRegistry();
    registry.register({
        name: "model",
        category: "runtime",
        description: "",
        arg: arg === "none" ? { kind: "none" } : { kind: "enum", choices: [{ value: "opus", label: "Opus" }], required: false },
        availability: "any-agent",
        handler: async () => result,
    });
    return registry;
}

beforeEach(() => {
    pushed.length = 0;
    agentName = undefined;
    log.mockReset();
});

describe("dispatchSlashCommand, what the person is shown", () => {
    it("says a value it does not know in a notice, and keeps the log line", async () => {
        await dispatchSlashCommand("/model nosuchmodel", registryAnswering({ kind: "ok" }, "model"), ctx);
        expect(pushed).toHaveLength(1);
        expect(pushed[0]).toMatchObject({ title: "/model", type: "warning", history: false });
        expect(pushed[0].message).toContain("nosuchmodel");
        expect(log).toHaveBeenCalledWith("system", pushed[0].message, "warn");
    });

    it("says a command's failure in a notice", async () => {
        await dispatchSlashCommand("/model", registryAnswering({ kind: "error", message: "No effort levels here." }), ctx);
        expect(pushed.map((n) => n.message)).toEqual(["No effort levels here."]);
    });

    it("says an answer that asks to be seen in a notice", async () => {
        await dispatchSlashCommand("/model", registryAnswering({ kind: "ok", message: "Model: opus", show: true }), ctx);
        expect(pushed[0]).toMatchObject({ title: "/model", message: "Model: opus", type: "info" });
    });

    // The notice is the window's, beside other agents' panes: it says whose command this was.
    it("names the agent in the notice's title", async () => {
        agentName = "web-frontend";
        await dispatchSlashCommand("/model", registryAnswering({ kind: "error", message: "No." }), ctx);
        expect(pushed[0].title).toBe("/model · web-frontend");
    });

    it("shows nothing for a command that simply worked", async () => {
        await dispatchSlashCommand("/model", registryAnswering({ kind: "ok", message: "done" }), ctx);
        expect(pushed).toEqual([]);
        expect(log).toHaveBeenCalledWith("system", "done");
    });
});
