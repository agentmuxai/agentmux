// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { describe, expect, it, vi } from "vitest";
import { dispatchSlashCommand } from "./dispatch";
import type { SlashChoice, SlashCommand, SlashCommandContext, SlashResult } from "./types";
import type { SlashCommandRegistry } from "./registry";

function makeContext(overrides: Partial<SlashCommandContext> = {}): SlashCommandContext & {
    logs: Array<{ channel: string; message: string; level?: string }>;
    showLogCalled: number;
} {
    const logs: Array<{ channel: string; message: string; level?: string }> = [];
    let showLogCalled = 0;

    return {
        blockId: "block-1",
        provider: () => ({ id: "claude" }) as any,
        block: () => ({ meta: {} }),
        documentNodes: (() => []) as any,
        setAuthUrl: vi.fn(),
        canRetry: () => false,
        setAuthNotice: vi.fn(),
        notifyControllerHealthy: vi.fn(),
        clearAuthFailure: vi.fn(),
        restartController: vi.fn(),
        log: vi.fn((channel: string, message: string, level?: string) => {
            logs.push({ channel, message, level });
        }),
        showLog: vi.fn(() => {
            showLogCalled++;
        }),
        openPicker: vi.fn(async () => "picked-value"),
        logs,
        get showLogCalled() {
            return showLogCalled;
        },
        ...overrides,
    } as unknown as SlashCommandContext & {
        logs: Array<{ channel: string; message: string; level?: string }>;
        showLogCalled: number;
    };
}

function makeRegistry(commands: SlashCommand[] = []): SlashCommandRegistry {
    const map = new Map<string, SlashCommand>();
    for (const cmd of commands) {
        map.set(cmd.name, cmd);
    }
    return {
        lookup: (name: string) => map.get(name),
        all: () => Array.from(map.values()),
        categories: () => [],
    } as unknown as SlashCommandRegistry;
}

describe("dispatchSlashCommand", () => {
    it("returns passthrough when input is not a command without looking up registry", async () => {
        const ctx = makeContext();
        const emptyCmd: SlashCommand = {
            name: "",
            description: "Empty",
            category: "session",
            arg: { kind: "none" },
            handler: vi.fn(),
        };
        const lookup = vi.fn((name: string) => (name === "" ? emptyCmd : undefined));
        const registry = {
            lookup,
            all: () => [],
            categories: () => [],
        } as unknown as SlashCommandRegistry;

        const res1 = await dispatchSlashCommand("hello world", registry, ctx);
        expect(res1).toEqual({ kind: "passthrough" });
        expect(lookup).not.toHaveBeenCalled();
        expect(emptyCmd.handler).not.toHaveBeenCalled();
        expect(ctx.log).not.toHaveBeenCalled();
        expect(ctx.showLog).not.toHaveBeenCalled();

        const res2 = await dispatchSlashCommand("", registry, ctx);
        expect(res2).toEqual({ kind: "passthrough" });
        expect(lookup).not.toHaveBeenCalled();

        const res3 = await dispatchSlashCommand("/", registry, ctx);
        expect(res3).toEqual({ kind: "passthrough" });
        expect(lookup).not.toHaveBeenCalled();
    });

    it("returns passthrough when command is unknown in registry", async () => {
        const ctx = makeContext();
        const registry = makeRegistry();

        const res = await dispatchSlashCommand("/unknown arg", registry, ctx);
        expect(res).toEqual({ kind: "passthrough" });
        expect(ctx.log).not.toHaveBeenCalled();
        expect(ctx.showLog).not.toHaveBeenCalled();
    });

    describe("arg kind: none", () => {
        it("invokes handler with empty string and ignores input arg", async () => {
            const ctx = makeContext();
            const handler = vi.fn(async (): Promise<SlashResult> => ({ kind: "ok", message: "cleared" }));
            const cmd: SlashCommand = {
                name: "clear",
                description: "Clear screen",
                category: "session",
                arg: { kind: "none" },
                handler,
            };
            const registry = makeRegistry([cmd]);

            const res = await dispatchSlashCommand("/clear some-arg", registry, ctx);
            expect(res).toEqual({ kind: "handled" });
            expect(handler).toHaveBeenCalledWith(ctx, "");
            expect(ctx.logs).toEqual([{ channel: "system", message: "cleared", level: undefined }]);
            expect(ctx.showLog).not.toHaveBeenCalled();
        });
    });

    describe("arg kind: enum", () => {
        it("opens picker when required enum has empty arg, passes chosen value to handler", async () => {
            const ctx = makeContext({
                openPicker: vi.fn(async () => "choice-b"),
            });
            const handler = vi.fn(async (_ctx, arg): Promise<SlashResult> => ({ kind: "ok", message: `set to ${arg}` }));
            const choices: SlashChoice[] = [
                { value: "choice-a", label: "Choice A" },
                { value: "choice-b", label: "Choice B" },
            ];
            const cmd: SlashCommand = {
                name: "model",
                description: "Select model",
                category: "runtime",
                arg: { kind: "enum", choices, required: true },
                handler,
            };
            const registry = makeRegistry([cmd]);

            const res = await dispatchSlashCommand("/model", registry, ctx);
            expect(res).toEqual({ kind: "handled" });
            expect(ctx.openPicker).toHaveBeenCalledWith({
                title: "Select model",
                choices,
            });
            expect(handler).toHaveBeenCalledWith(ctx, "choice-b");
            expect(ctx.logs).toEqual([{ channel: "system", message: "set to choice-b", level: undefined }]);
        });

        it("surfaces picker dismissal as silent ok without calling handler or logging", async () => {
            const ctx = makeContext({
                openPicker: vi.fn(async () => {
                    throw new Error("dismissed");
                }),
            });
            const handler = vi.fn();
            const cmd: SlashCommand = {
                name: "model",
                description: "Select model",
                category: "runtime",
                arg: {
                    kind: "enum",
                    choices: [{ value: "choice-a", label: "Choice A" }],
                    required: true,
                },
                handler,
            };
            const registry = makeRegistry([cmd]);

            const res = await dispatchSlashCommand("/model", registry, ctx);
            expect(res).toEqual({ kind: "handled" });
            expect(handler).not.toHaveBeenCalled();
            expect(ctx.log).not.toHaveBeenCalled();
            expect(ctx.showLog).not.toHaveBeenCalled();
        });

        it("calls handler with empty string when optional enum has empty arg without opening picker", async () => {
            const ctx = makeContext();
            const handler = vi.fn(async (_ctx, arg): Promise<SlashResult> => ({ kind: "ok", message: `arg is '${arg}'` }));
            const cmd: SlashCommand = {
                name: "optional-enum",
                description: "Optional enum command",
                category: "runtime",
                arg: {
                    kind: "enum",
                    choices: [{ value: "choice-a", label: "Choice A" }],
                    required: false,
                },
                handler,
            };
            const registry = makeRegistry([cmd]);

            const res = await dispatchSlashCommand("/optional-enum", registry, ctx);
            expect(res).toEqual({ kind: "handled" });
            expect(ctx.openPicker).not.toHaveBeenCalled();
            expect(handler).toHaveBeenCalledWith(ctx, "");
        });

        it("matches enum value case-insensitively", async () => {
            const ctx = makeContext();
            const handler = vi.fn(async (_ctx, arg): Promise<SlashResult> => ({ kind: "ok", message: arg }));
            const cmd: SlashCommand = {
                name: "mode",
                description: "Mode",
                category: "runtime",
                arg: {
                    kind: "enum",
                    choices: [{ value: "Architect", label: "Architect Mode" }],
                    required: true,
                },
                handler,
            };
            const registry = makeRegistry([cmd]);

            const res = await dispatchSlashCommand("/mode architect", registry, ctx);
            expect(res).toEqual({ kind: "handled" });
            expect(handler).toHaveBeenCalledWith(ctx, "Architect");
        });

        it("matches enum alias case-insensitively and passes canonical value to handler", async () => {
            const ctx = makeContext();
            const handler = vi.fn(async (_ctx, arg): Promise<SlashResult> => ({ kind: "ok", message: arg }));
            const cmd: SlashCommand = {
                name: "model",
                description: "Select model",
                category: "runtime",
                arg: {
                    kind: "enum",
                    choices: [
                        { value: "claude-3-7-sonnet", label: "Sonnet 3.7", aliases: ["sonnet", "sonnet-3.7"] },
                    ],
                    required: true,
                },
                handler,
            };
            const registry = makeRegistry([cmd]);

            const res = await dispatchSlashCommand("/model SONNET", registry, ctx);
            expect(res).toEqual({ kind: "handled" });
            expect(handler).toHaveBeenCalledWith(ctx, "claude-3-7-sonnet");
        });

        it("matches enum alias written with uppercase in definition against lowercase input", async () => {
            const ctx = makeContext();
            const handler = vi.fn(async (_ctx, arg): Promise<SlashResult> => ({ kind: "ok", message: arg }));
            const cmd: SlashCommand = {
                name: "greet",
                description: "Greet",
                category: "runtime",
                arg: {
                    kind: "enum",
                    choices: [
                        { value: "greeting-canonical", label: "Greeting", aliases: ["Hi", "HELLO"] },
                    ],
                    required: true,
                },
                handler,
            };
            const registry = makeRegistry([cmd]);

            const res = await dispatchSlashCommand("/greet hi", registry, ctx);
            expect(res).toEqual({ kind: "handled" });
            expect(handler).toHaveBeenCalledWith(ctx, "greeting-canonical");
        });

        it("supports enum choices provided as a factory function receiving ctx", async () => {
            const ctx = makeContext();
            const choicesFactory = vi.fn((_c: SlashCommandContext) => [
                { value: "dyn-val", label: "Dynamic Value" },
            ]);
            const handler = vi.fn(async (_ctx, arg): Promise<SlashResult> => ({ kind: "ok", message: arg }));
            const cmd: SlashCommand = {
                name: "factory-enum",
                description: "Factory enum",
                category: "runtime",
                arg: { kind: "enum", choices: choicesFactory, required: true },
                handler,
            };
            const registry = makeRegistry([cmd]);

            const res = await dispatchSlashCommand("/factory-enum dyn-val", registry, ctx);
            expect(res).toEqual({ kind: "handled" });
            expect(choicesFactory).toHaveBeenCalledWith(ctx);
            expect(handler).toHaveBeenCalledWith(ctx, "dyn-val");
        });

        it("errors when input does not match choices or aliases", async () => {
            const ctx = makeContext();
            const handler = vi.fn();
            const cmd: SlashCommand = {
                name: "model",
                description: "Select model",
                category: "runtime",
                arg: {
                    kind: "enum",
                    choices: [
                        { value: "sonnet", label: "Sonnet", aliases: ["sonnet-3.7", "claude-sonnet"] },
                    ],
                    required: true,
                },
                handler,
            };
            const registry = makeRegistry([cmd]);

            const res = await dispatchSlashCommand("/model haiku", registry, ctx);
            expect(res).toEqual({ kind: "handled" });
            expect(handler).not.toHaveBeenCalled();
            expect(ctx.logs).toEqual([
                {
                    channel: "system",
                    message: "/model: unknown value 'haiku'. Try: sonnet",
                    level: "warn",
                },
            ]);
        });

        it("errors with allowed choices when enum value does not match", async () => {
            const ctx = makeContext();
            const handler = vi.fn();
            const cmd: SlashCommand = {
                name: "model",
                description: "Select model",
                category: "runtime",
                arg: {
                    kind: "enum",
                    choices: [
                        { value: "sonnet", label: "Sonnet" },
                        { value: "opus", label: "Opus" },
                    ],
                    required: true,
                },
                handler,
            };
            const registry = makeRegistry([cmd]);

            const res = await dispatchSlashCommand("/model gpt-4", registry, ctx);
            expect(res).toEqual({ kind: "handled" });
            expect(handler).not.toHaveBeenCalled();
            expect(ctx.logs).toEqual([
                {
                    channel: "system",
                    message: "/model: unknown value 'gpt-4'. Try: sonnet | opus",
                    level: "warn",
                },
            ]);
            expect(ctx.showLogCalled).toBe(1);
        });
    });

    describe("arg kind: freeform", () => {
        it("returns error with placeholder when required freeform has empty arg", async () => {
            const ctx = makeContext();
            const handler = vi.fn();
            const cmd: SlashCommand = {
                name: "rename",
                description: "Rename agent",
                category: "runtime",
                arg: { kind: "freeform", placeholder: "<new-name>", required: true },
                handler,
            };
            const registry = makeRegistry([cmd]);

            const res = await dispatchSlashCommand("/rename", registry, ctx);
            expect(res).toEqual({ kind: "handled" });
            expect(handler).not.toHaveBeenCalled();
            expect(ctx.logs).toEqual([
                {
                    channel: "system",
                    message: "/rename requires an argument: <new-name>",
                    level: "warn",
                },
            ]);
            expect(ctx.showLogCalled).toBe(1);
        });

        it("passes arg to handler when required freeform has non-empty arg", async () => {
            const ctx = makeContext();
            const handler = vi.fn(async (_ctx, arg): Promise<SlashResult> => ({ kind: "ok", message: `renamed to ${arg}` }));
            const cmd: SlashCommand = {
                name: "rename",
                description: "Rename agent",
                category: "runtime",
                arg: { kind: "freeform", placeholder: "<new-name>", required: true },
                handler,
            };
            const registry = makeRegistry([cmd]);

            const res = await dispatchSlashCommand("/rename agent-smith", registry, ctx);
            expect(res).toEqual({ kind: "handled" });
            expect(handler).toHaveBeenCalledWith(ctx, "agent-smith");
            expect(ctx.logs).toEqual([{ channel: "system", message: "renamed to agent-smith", level: undefined }]);
        });

        it("allows empty arg for optional freeform", async () => {
            const ctx = makeContext();
            const handler = vi.fn(async (_ctx, arg): Promise<SlashResult> => ({ kind: "ok", message: `arg='${arg}'` }));
            const cmd: SlashCommand = {
                name: "optional-freeform",
                description: "Optional freeform",
                category: "runtime",
                arg: { kind: "freeform", placeholder: "[note]", required: false },
                handler,
            };
            const registry = makeRegistry([cmd]);

            const res = await dispatchSlashCommand("/optional-freeform", registry, ctx);
            expect(res).toEqual({ kind: "handled" });
            expect(handler).toHaveBeenCalledWith(ctx, "");
        });
    });

    describe("arg kind: dynamic", () => {
        it("resolves completions and opens picker when arg is empty", async () => {
            const choices: SlashChoice[] = [{ value: "session-1", label: "Session 1" }];
            const completions = vi.fn(async () => choices);
            const ctx = makeContext({
                openPicker: vi.fn(async () => "session-1"),
            });
            const handler = vi.fn(async (_ctx, arg): Promise<SlashResult> => ({ kind: "ok", message: `resumed ${arg}` }));
            const cmd: SlashCommand = {
                name: "resume",
                description: "Resume session",
                category: "session",
                arg: { kind: "dynamic", placeholder: "<session-id>", completions },
                handler,
            };
            const registry = makeRegistry([cmd]);

            const res = await dispatchSlashCommand("/resume", registry, ctx);
            expect(res).toEqual({ kind: "handled" });
            expect(completions).toHaveBeenCalledWith(ctx);
            expect(ctx.openPicker).toHaveBeenCalledWith({
                title: "Select resume",
                choices,
            });
            expect(handler).toHaveBeenCalledWith(ctx, "session-1");
        });

        it("returns silent ok when picker rejects upon dismissal", async () => {
            const choices: SlashChoice[] = [{ value: "session-1", label: "Session 1" }];
            const completions = vi.fn(async () => choices);
            const ctx = makeContext({
                openPicker: vi.fn(async () => {
                    throw new Error("picker dismissed");
                }),
            });
            const handler = vi.fn();
            const cmd: SlashCommand = {
                name: "resume",
                description: "Resume session",
                category: "session",
                arg: { kind: "dynamic", placeholder: "<session-id>", completions },
                handler,
            };
            const registry = makeRegistry([cmd]);

            const res = await dispatchSlashCommand("/resume", registry, ctx);
            expect(res).toEqual({ kind: "handled" });
            expect(completions).toHaveBeenCalledWith(ctx);
            expect(ctx.openPicker).toHaveBeenCalled();
            expect(handler).not.toHaveBeenCalled();
            expect(ctx.log).not.toHaveBeenCalled();
            expect(ctx.showLog).not.toHaveBeenCalled();
        });

        it("logs warning and opens log without opening picker when completions lookup fails", async () => {
            const completions = vi.fn(async () => {
                throw new Error("network failed to fetch choices");
            });
            const ctx = makeContext();
            const handler = vi.fn();
            const cmd: SlashCommand = {
                name: "resume",
                description: "Resume session",
                category: "session",
                arg: { kind: "dynamic", placeholder: "<session-id>", completions },
                handler,
            };
            const registry = makeRegistry([cmd]);

            const res = await dispatchSlashCommand("/resume", registry, ctx);
            expect(res).toEqual({ kind: "handled" });
            expect(ctx.openPicker).not.toHaveBeenCalled();
            expect(handler).not.toHaveBeenCalled();
            expect(ctx.logs).toEqual([
                {
                    channel: "system",
                    message: "/resume: choices couldn't be loaded: network failed to fetch choices",
                    level: "warn",
                },
            ]);
            expect(ctx.showLogCalled).toBe(1);
        });

        it("handles non-Error thrown string in completions lookup with readable text", async () => {
            const completions = vi.fn(async () => {
                throw "backend offline";
            });
            const ctx = makeContext();
            const cmd: SlashCommand = {
                name: "resume",
                description: "Resume session",
                category: "session",
                arg: { kind: "dynamic", placeholder: "<session-id>", completions },
                handler: vi.fn(),
            };
            const registry = makeRegistry([cmd]);

            const res = await dispatchSlashCommand("/resume", registry, ctx);
            expect(res).toEqual({ kind: "handled" });
            expect(ctx.logs).toEqual([
                {
                    channel: "system",
                    message: "/resume: choices couldn't be loaded: backend offline",
                    level: "warn",
                },
            ]);
            expect(ctx.logs[0].message).not.toContain("undefined");
            expect(ctx.showLogCalled).toBe(1);
        });

        it("invokes handler directly with arg when dynamic arg is provided", async () => {
            const completions = vi.fn(async () => []);
            const ctx = makeContext();
            const handler = vi.fn(async (_ctx, arg): Promise<SlashResult> => ({ kind: "ok", message: `resumed ${arg}` }));
            const cmd: SlashCommand = {
                name: "resume",
                description: "Resume session",
                category: "session",
                arg: { kind: "dynamic", placeholder: "<session-id>", completions },
                handler,
            };
            const registry = makeRegistry([cmd]);

            const res = await dispatchSlashCommand("/resume direct-id", registry, ctx);
            expect(res).toEqual({ kind: "handled" });
            expect(completions).not.toHaveBeenCalled();
            expect(ctx.openPicker).not.toHaveBeenCalled();
            expect(handler).toHaveBeenCalledWith(ctx, "direct-id");
        });
    });

    describe("formatting and outcomes", () => {
        it("logs ok result with answer by opening log", async () => {
            const ctx = makeContext();
            const handler = vi.fn(async (): Promise<SlashResult> => ({
                kind: "ok",
                message: "Current runtime: docker-v2",
                answer: true,
            }));
            const cmd: SlashCommand = {
                name: "runtime",
                description: "Runtime info",
                category: "runtime",
                arg: { kind: "none" },
                handler,
            };
            const registry = makeRegistry([cmd]);

            const res = await dispatchSlashCommand("/runtime", registry, ctx);
            expect(res).toEqual({ kind: "handled" });
            expect(ctx.logs).toEqual([
                { channel: "system", message: "Current runtime: docker-v2", level: undefined },
            ]);
            expect(ctx.showLogCalled).toBe(1);
        });

        it("logs ok result without message without calling log or showLog", async () => {
            const ctx = makeContext();
            const handler = vi.fn(async (): Promise<SlashResult> => ({ kind: "ok" }));
            const cmd: SlashCommand = {
                name: "silent",
                description: "Silent command",
                category: "system",
                arg: { kind: "none" },
                handler,
            };
            const registry = makeRegistry([cmd]);

            const res = await dispatchSlashCommand("/silent", registry, ctx);
            expect(res).toEqual({ kind: "handled" });
            expect(ctx.log).not.toHaveBeenCalled();
            expect(ctx.showLog).not.toHaveBeenCalled();
        });

        it("logs error result at warn level and opens log", async () => {
            const ctx = makeContext();
            const handler = vi.fn(async (): Promise<SlashResult> => ({
                kind: "error",
                message: "Backend unreachable",
            }));
            const cmd: SlashCommand = {
                name: "fail",
                description: "Failing command",
                category: "system",
                arg: { kind: "none" },
                handler,
            };
            const registry = makeRegistry([cmd]);

            const res = await dispatchSlashCommand("/fail", registry, ctx);
            expect(res).toEqual({ kind: "handled" });
            expect(ctx.logs).toEqual([
                { channel: "system", message: "Backend unreachable", level: "warn" },
            ]);
            expect(ctx.showLogCalled).toBe(1);
        });

        it("logs passthrough outcome from handler at warn level", async () => {
            const ctx = makeContext();
            const handler = vi.fn(async (): Promise<SlashResult> => ({
                kind: "passthrough",
            }));
            const cmd: SlashCommand = {
                name: "escape",
                description: "Escape hatch",
                category: "system",
                arg: { kind: "none" },
                handler,
            };
            const registry = makeRegistry([cmd]);

            const res = await dispatchSlashCommand("/escape", registry, ctx);
            expect(res).toEqual({ kind: "handled" });
            expect(ctx.logs).toEqual([
                { channel: "system", message: "/escape: passthrough requested (ignored)", level: "warn" },
            ]);
        });

        it("handles undefined ctx.showLog safely without throwing", async () => {
            const ctx = makeContext({ showLog: undefined });
            const handler = vi.fn(async (): Promise<SlashResult> => ({
                kind: "error",
                message: "some error",
            }));
            const cmd: SlashCommand = {
                name: "no-show-log",
                description: "Test without showLog",
                category: "system",
                arg: { kind: "none" },
                handler,
            };
            const registry = makeRegistry([cmd]);

            await expect(dispatchSlashCommand("/no-show-log", registry, ctx)).resolves.toEqual({
                kind: "handled",
            });
            expect(ctx.logs).toEqual([
                { channel: "system", message: "some error", level: "warn" },
            ]);
        });
    });

    describe("handler errors (throws and rejects)", () => {
        it("catches synchronous handler throw in arg kind none, logs warn, opens log, and returns handled", async () => {
            const ctx = makeContext();
            const handler = vi.fn(() => {
                throw new Error("sync crash in handler");
            });
            const cmd: SlashCommand = {
                name: "boom",
                description: "Boom command",
                category: "system",
                arg: { kind: "none" },
                handler,
            };
            const registry = makeRegistry([cmd]);

            const res = await dispatchSlashCommand("/boom", registry, ctx);
            expect(res).toEqual({ kind: "handled" });
            expect(ctx.logs).toEqual([
                {
                    channel: "system",
                    message: "/boom: failed: sync crash in handler",
                    level: "warn",
                },
            ]);
            expect(ctx.showLogCalled).toBe(1);
        });

        it("catches asynchronous handler rejection in arg kind none", async () => {
            const ctx = makeContext();
            const handler = vi.fn(async () => {
                throw new Error("async failure");
            });
            const cmd: SlashCommand = {
                name: "async-boom",
                description: "Async boom",
                category: "system",
                arg: { kind: "none" },
                handler,
            };
            const registry = makeRegistry([cmd]);

            const res = await dispatchSlashCommand("/async-boom", registry, ctx);
            expect(res).toEqual({ kind: "handled" });
            expect(ctx.logs).toEqual([
                {
                    channel: "system",
                    message: "/async-boom: failed: async failure",
                    level: "warn",
                },
            ]);
            expect(ctx.showLogCalled).toBe(1);
        });

        it("catches handler throwing synchronously AFTER enum pick without swallowing in picker catch", async () => {
            const ctx = makeContext({
                openPicker: vi.fn(async () => "choice-a"),
            });
            const handler = vi.fn(() => {
                throw new Error("handler failed after enum pick");
            });
            const cmd: SlashCommand = {
                name: "enum-boom",
                description: "Enum boom",
                category: "runtime",
                arg: {
                    kind: "enum",
                    choices: [{ value: "choice-a", label: "Choice A" }],
                    required: true,
                },
                handler,
            };
            const registry = makeRegistry([cmd]);

            const res = await dispatchSlashCommand("/enum-boom", registry, ctx);
            expect(res).toEqual({ kind: "handled" });
            expect(ctx.logs).toEqual([
                {
                    channel: "system",
                    message: "/enum-boom: failed: handler failed after enum pick",
                    level: "warn",
                },
            ]);
            expect(ctx.showLogCalled).toBe(1);
        });

        it("catches handler rejecting asynchronously AFTER enum pick", async () => {
            const ctx = makeContext({
                openPicker: vi.fn(async () => "choice-a"),
            });
            const handler = vi.fn(async () => {
                throw new Error("async rejection after enum pick");
            });
            const cmd: SlashCommand = {
                name: "enum-async-boom",
                description: "Enum async boom",
                category: "runtime",
                arg: {
                    kind: "enum",
                    choices: [{ value: "choice-a", label: "Choice A" }],
                    required: true,
                },
                handler,
            };
            const registry = makeRegistry([cmd]);

            const res = await dispatchSlashCommand("/enum-async-boom", registry, ctx);
            expect(res).toEqual({ kind: "handled" });
            expect(ctx.logs).toEqual([
                {
                    channel: "system",
                    message: "/enum-async-boom: failed: async rejection after enum pick",
                    level: "warn",
                },
            ]);
            expect(ctx.showLogCalled).toBe(1);
        });

        it("catches handler throwing synchronously AFTER dynamic completions pick without swallowing in picker catch", async () => {
            const ctx = makeContext({
                openPicker: vi.fn(async () => "dyn-1"),
            });
            const completions = vi.fn(async () => [{ value: "dyn-1", label: "Dyn 1" }]);
            const handler = vi.fn(() => {
                throw new Error("sync failure after dynamic pick");
            });
            const cmd: SlashCommand = {
                name: "dyn-boom",
                description: "Dynamic boom",
                category: "session",
                arg: { kind: "dynamic", placeholder: "<id>", completions },
                handler,
            };
            const registry = makeRegistry([cmd]);

            const res = await dispatchSlashCommand("/dyn-boom", registry, ctx);
            expect(res).toEqual({ kind: "handled" });
            expect(ctx.logs).toEqual([
                {
                    channel: "system",
                    message: "/dyn-boom: failed: sync failure after dynamic pick",
                    level: "warn",
                },
            ]);
            expect(ctx.showLogCalled).toBe(1);
        });

        it("catches handler rejecting asynchronously AFTER dynamic completions pick", async () => {
            const ctx = makeContext({
                openPicker: vi.fn(async () => "dyn-1"),
            });
            const completions = vi.fn(async () => [{ value: "dyn-1", label: "Dyn 1" }]);
            const handler = vi.fn(async () => {
                throw new Error("async rejection after dynamic pick");
            });
            const cmd: SlashCommand = {
                name: "dyn-async-boom",
                description: "Dynamic async boom",
                category: "session",
                arg: { kind: "dynamic", placeholder: "<id>", completions },
                handler,
            };
            const registry = makeRegistry([cmd]);

            const res = await dispatchSlashCommand("/dyn-async-boom", registry, ctx);
            expect(res).toEqual({ kind: "handled" });
            expect(ctx.logs).toEqual([
                {
                    channel: "system",
                    message: "/dyn-async-boom: failed: async rejection after dynamic pick",
                    level: "warn",
                },
            ]);
            expect(ctx.showLogCalled).toBe(1);
        });

        it("catches handler failure in freeform argument command", async () => {
            const ctx = makeContext();
            const handler = vi.fn(() => {
                throw new Error("invalid arg processing");
            });
            const cmd: SlashCommand = {
                name: "free-boom",
                description: "Freeform boom",
                category: "runtime",
                arg: { kind: "freeform", placeholder: "<text>", required: true },
                handler,
            };
            const registry = makeRegistry([cmd]);

            const res = await dispatchSlashCommand("/free-boom some-arg", registry, ctx);
            expect(res).toEqual({ kind: "handled" });
            expect(ctx.logs).toEqual([
                {
                    channel: "system",
                    message: "/free-boom: failed: invalid arg processing",
                    level: "warn",
                },
            ]);
            expect(ctx.showLogCalled).toBe(1);
        });

        it("handles non-Error thrown string from handler with readable text", async () => {
            const ctx = makeContext();
            const handler = vi.fn(() => {
                throw "permission denied by server";
            });
            const cmd: SlashCommand = {
                name: "str-boom",
                description: "String boom",
                category: "system",
                arg: { kind: "none" },
                handler,
            };
            const registry = makeRegistry([cmd]);

            const res = await dispatchSlashCommand("/str-boom", registry, ctx);
            expect(res).toEqual({ kind: "handled" });
            expect(ctx.logs).toEqual([
                {
                    channel: "system",
                    message: "/str-boom: failed: permission denied by server",
                    level: "warn",
                },
            ]);
            expect(ctx.logs[0].message).not.toContain("undefined");
            expect(ctx.showLogCalled).toBe(1);
        });
    });
});
