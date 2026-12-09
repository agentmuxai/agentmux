// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Tests for `resolveEffectiveLaunchProvider` — the actual fix for the
 * PR #2592 review finding that fixing only the backend layer-3
 * credential gate wasn't sufficient: `launchAgentDefinition` still
 * resolved which CLI to launch from the driftable `agent.provider`
 * column, independent of what the gate validates against the agent's
 * bound bundle. Extracted into its own function specifically so this
 * logic is testable in isolation — `launchAgentDefinition` itself has
 * no existing direct-invocation test anywhere in this codebase (every
 * caller mocks it away).
 */

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const getMemory = vi.fn();
const loggerWarn = vi.fn();
const resolvePrereqs = vi.fn();
/** srv's `resolve.prereqs` answer for node/npm. */
const prereqs = (node: boolean, npm: boolean) => ({
    results: [
        { tool: "node", found: node, path: node ? "/usr/bin/node" : null },
        { tool: "npm", found: npm, path: npm ? "/usr/bin/npm" : null },
    ],
});

const resolveCli = vi.fn();
const ensureAuthDirRpc = vi.fn();
// A plain function, not a vi.fn, for the failure case: vitest reports what a
// vi.fn implementation throws as a test error even when the caller catches it.
let resolveCliImpl: ((...args: unknown[]) => unknown) | null = null;

vi.mock("@/app/store/rpc-api", () => ({
    RpcApi: {
        GetBundleCommand: (...args: unknown[]) => getMemory(...args),
        ResolveCliCommand: (...args: unknown[]) => (resolveCliImpl ?? resolveCli)(...args),
        ResolvePrereqsCommand: (...args: unknown[]) => resolvePrereqs(...args),
        EnsureProviderAuthDirCommand: (...args: unknown[]) => ensureAuthDirRpc(...args),
    },
}));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));
vi.mock("@/util/logger", () => ({
    Logger: { warn: (...args: unknown[]) => loggerWarn(...args) },
}));
vi.mock("@/app/store/global", () => ({
    getApi: () => ({}),
}));

import * as launchEnv from "./agent-launch-env";
import {
    checkNodejsForProvider,
    ensureProviderAuthDir,
    commitLaunch,
    resolveCliBin,
    resolveEffectiveLaunchProvider,
    resolveInitialRuntimeConfig,
} from "./agent-launch-env";
import { DEFAULT_RUNTIME_CONFIG } from "../../agent-model/types";
import type { ProviderDefinition, ProviderModel } from "./providers/types";
import type { AgentDefinition } from "@/app/store/rpc-api";

function agentWith(provider: string, memory_id: string): AgentDefinition {
    return { id: "a1", provider, memory_id } as AgentDefinition;
}

function models(...specs: Array<{ value: string; default?: boolean }>): ProviderModel[] {
    return specs.map((s) => ({ value: s.value, label: s.value, default: s.default }));
}

describe("resolveEffectiveLaunchProvider", () => {
    beforeEach(() => {
        getMemory.mockReset();
        loggerWarn.mockReset();
    });

    afterEach(() => {
        vi.clearAllMocks();
    });

    it("returns agent.provider directly when the agent is unbound", async () => {
        const agent = agentWith("claude", "");
        const result = await resolveEffectiveLaunchProvider(agent);
        expect(result).toBe("claude");
        expect(getMemory).not.toHaveBeenCalled();
    });

    // The agent owns its harness: a bundle that says otherwise is a hint
    // (SPEC_AGENT_BUNDLE_FORMAT_V0_3_2026_10_05.md §3.1).
    it("is the agent's own provider, even when its bundle says otherwise", async () => {
        getMemory.mockResolvedValue({ id: "mem1", provider: "claude" });
        const result = await resolveEffectiveLaunchProvider(agentWith("codex", "mem1"));
        expect(result).toBe("codex");
        expect(getMemory).not.toHaveBeenCalled();
    });

    it("reads the bundle only for an agent with no provider", async () => {
        getMemory.mockResolvedValue({ id: "mem1", provider: "gemini" });
        const result = await resolveEffectiveLaunchProvider(agentWith("", "mem1"));
        expect(result).toBe("gemini");
        expect(getMemory).toHaveBeenCalledWith({}, { id: "mem1" });
    });

    it("falls back to agent.provider when that bundle fetch fails", async () => {
        getMemory.mockImplementation(async () => {
            throw new Error("not found");
        });
        const result = await resolveEffectiveLaunchProvider(agentWith("", "mem-deleted"));
        expect(result).toBe("");
        expect(loggerWarn).toHaveBeenCalled();
    });
});

describe("resolveInitialRuntimeConfig", () => {
    it("a fork carries the source's runtime over the defaults, per setting", () => {
        const r = resolveInitialRuntimeConfig(undefined, models({ value: "sonnet", default: true }), "", {
            model: "opus",
            effort: "max",
            permissionMode: "plan",
        });
        expect(r).toEqual({ model: "opus", effort: "max", permissionMode: "plan" });
        // only what it names
        expect(resolveInitialRuntimeConfig(undefined, models({ value: "sonnet", default: true }), "", { effort: "low" })).toEqual({
            model: "sonnet",
            effort: "low",
            permissionMode: "bypass",
        });
    });

    it("the carried-over runtime beats the definition's flags for effort and mode too", () => {
        const m = models({ value: "sonnet", default: true });
        const r = resolveInitialRuntimeConfig(undefined, m, "--effort low --permission-mode plan", {
            effort: "max",
            permissionMode: "acceptEdits",
        });
        expect(r).toMatchObject({ effort: "max", permissionMode: "acceptEdits" });
        // and with nothing carried over, the definition's flags seed them
        expect(resolveInitialRuntimeConfig(undefined, m, "--effort low --permission-mode plan")).toMatchObject({
            effort: "low",
            permissionMode: "plan",
        });
    });

    it("a model chosen at launch beats the carried-over one, which beats the definition's flags", () => {
        const m = models({ value: "sonnet", default: true });
        expect(resolveInitialRuntimeConfig("haiku", m, "--model opus", { model: "opus" }).model).toBe("haiku");
        expect(resolveInitialRuntimeConfig(undefined, m, "--model haiku", { model: "opus" }).model).toBe("opus");
        expect(resolveInitialRuntimeConfig(undefined, m, "--model haiku", {}).model).toBe("haiku");
    });

    it("seeds the menu from the agent definition's own --model and --effort", () => {
        const r = resolveInitialRuntimeConfig(undefined, models({ value: "sonnet", default: true }), "--model opus --effort max");
        expect(r).toMatchObject({ model: "opus", effort: "max" });
    });

    it("seeds the permission mode from the definition's flags too", () => {
        const m = models({ value: "sonnet", default: true });
        expect(resolveInitialRuntimeConfig(undefined, m, "--permission-mode plan").permissionMode).toBe("plan");
        expect(resolveInitialRuntimeConfig(undefined, m, "--add-dir /tmp").permissionMode).toBe("bypass");
    });

    it("a model chosen at launch still wins over the definition's", () => {
        const r = resolveInitialRuntimeConfig("haiku", models({ value: "sonnet", default: true }), "--model opus");
        expect(r.model).toBe("haiku");
    });

    it("flags that say nothing about the model or effort change nothing", () => {
        const r = resolveInitialRuntimeConfig(undefined, models({ value: "sonnet", default: true }), "--add-dir /tmp");
        expect(r).toMatchObject({ model: "sonnet", effort: "high" });
    });

    // Fixes the latent bug this function exists to close: launchAgentDefinition
    // never set "agent:runtime" meta at all on a fresh launch, so
    // getRuntimeConfig's fallback (DEFAULT_RUNTIME_CONFIG, hardcoded to
    // Claude's "sonnet") silently applied to every launch regardless of
    // harness.
    it("uses an explicit override model when given, even if the provider has its own default", () => {
        const result = resolveInitialRuntimeConfig("gpt-5.5", models({ value: "gpt-5-mini", default: true }));
        expect(result.model).toBe("gpt-5.5");
    });

    it("falls back to the provider's own default model when no override is given", () => {
        const result = resolveInitialRuntimeConfig(
            undefined,
            models({ value: "gpt-5-mini" }, { value: "gpt-5.5", default: true }),
        );
        expect(result.model).toBe("gpt-5.5");
    });

    it("falls back to DEFAULT_RUNTIME_CONFIG.model when the provider declares no models at all", () => {
        const result = resolveInitialRuntimeConfig(undefined, undefined);
        expect(result.model).toBe(DEFAULT_RUNTIME_CONFIG.model);
    });

    it("falls back to DEFAULT_RUNTIME_CONFIG.model when the provider's model list has no default entry", () => {
        const result = resolveInitialRuntimeConfig(undefined, models({ value: "gpt-5-mini" }, { value: "gpt-5.5" }));
        expect(result.model).toBe(DEFAULT_RUNTIME_CONFIG.model);
    });

    it("carries permissionMode and effort from DEFAULT_RUNTIME_CONFIG unchanged", () => {
        const result = resolveInitialRuntimeConfig("gpt-5.5", undefined);
        expect(result.permissionMode).toBe(DEFAULT_RUNTIME_CONFIG.permissionMode);
        expect(result.effort).toBe(DEFAULT_RUNTIME_CONFIG.effort);
    });
});

// History (PR #2947): this check once probed the CEF host's own PATH, which
// lacks srv's login-shell enrichment (Homebrew/nvm on macOS), so Claude was
// exempted by id to avoid a false "Node.js is not installed". It now asks srv
// (`resolve.prereqs`), where npm actually runs, so the exemption is gone and
// every npm-installed provider — Claude included — gets the same check.
describe("checkNodejsForProvider", () => {
    beforeEach(() => {
        resolvePrereqs.mockReset();
    });

    afterEach(() => {
        vi.clearAllMocks();
    });

    it("asks srv (resolve.prereqs, the PATH npm actually runs with) for node and npm", async () => {
        resolvePrereqs.mockResolvedValue(prereqs(true, true));
        await checkNodejsForProvider({ id: "codex", npmPackage: "@openai/codex" });
        expect(resolvePrereqs).toHaveBeenCalledWith(expect.anything(), { tools: ["node", "npm"] });
    });

    it("checks claude like every other npm-installed provider (no PATH-mismatch exemption any more)", async () => {
        resolvePrereqs.mockResolvedValue(prereqs(false, false));
        const result = await checkNodejsForProvider({ id: "claude", npmPackage: "@anthropic-ai/claude-code" });
        expect(result).toContain("Node.js is not installed");
    });

    it("skips the check entirely for a provider with no npmPackage (e.g. kimi, pip-based)", async () => {
        const result = await checkNodejsForProvider({ id: "kimi", npmPackage: "" });
        expect(result).toBeNull();
        expect(resolvePrereqs).not.toHaveBeenCalled();
    });

    it("returns null when Node.js and npm are both available", async () => {
        resolvePrereqs.mockResolvedValue(prereqs(true, true));
        const result = await checkNodejsForProvider({ id: "codex", npmPackage: "@openai/codex" });
        expect(result).toBeNull();
    });

    it("returns a friendly Node.js-missing message when Node.js itself is unavailable", async () => {
        resolvePrereqs.mockResolvedValue(prereqs(false, false));
        const result = await checkNodejsForProvider({ id: "codex", npmPackage: "@openai/codex" });
        expect(result).toContain("Node.js is not installed");
    });

    it("returns a friendly npm-missing message when Node.js is present but npm is not", async () => {
        resolvePrereqs.mockResolvedValue(prereqs(true, false));
        const result = await checkNodejsForProvider({ id: "codex", npmPackage: "@openai/codex" });
        expect(result).toContain("npm is not installed");
    });

    it("does not block launch when the check itself fails", async () => {
        resolvePrereqs.mockRejectedValue(new Error("RPC unavailable"));
        const result = await checkNodejsForProvider({ id: "codex", npmPackage: "@openai/codex" });
        expect(result).toBeNull();
    });
});

describe("commitLaunch (identity M4b-3)", () => {
    function harness(create: () => Promise<{ id: string }>) {
        const calls: string[] = [];
        const setMeta = vi.fn(async (m: Record<string, unknown>) => {
            calls.push(`setMeta:${String(m.agentInstanceId)}`);
        });
        const resync = vi.fn(async () => {
            calls.push("resync");
        });
        const createInstance = vi.fn(async () => {
            calls.push("create");
            return create();
        });
        return { calls, setMeta, resync, createInstance };
    }

    // The ordering the spec requires: the row is recorded and stamped in the
    // same SetMeta as the block meta before any resync — the resync is where
    // a continuation eager-resumes, and it must already be bound.
    it("records the row, then stamps it in the one SetMeta, then resyncs", async () => {
        const h = harness(async () => ({ id: "row-1" }));
        const result = await commitLaunch({
            isTemplate: true,
            meta: { agentId: "tpl" },
            createInstance: h.createInstance,
            setMeta: h.setMeta,
            resync: h.resync,
            warn: () => {},
        });
        expect(h.calls).toEqual(["create", "setMeta:row-1", "resync"]);
        expect(h.setMeta).toHaveBeenCalledWith({ agentId: "tpl", agentInstanceId: "row-1" });
        expect(result).toEqual({ ok: true, instanceId: "row-1" });
    });

    // A template-backed launch whose row cannot be recorded never resyncs
    // unbound: nothing is written, and the error surfaces in the picker.
    it("aborts a template-backed launch whose create fails, writing nothing", async () => {
        const h = harness(async () => {
            throw new Error("db locked");
        });
        const result = await commitLaunch({
            isTemplate: true,
            meta: { agentId: "tpl" },
            createInstance: h.createInstance,
            setMeta: h.setMeta,
            resync: h.resync,
            warn: () => {},
        });
        expect(h.calls).toEqual(["create"]);
        expect(result.ok).toBe(false);
        expect(result.ok === false && result.error).toContain("db locked");
    });

    // A user agent's block already names its row, so a failed create stays
    // best-effort — but the stamp is cleared (null), never left stale.
    it("continues a user-agent launch whose create fails, clearing the stamp", async () => {
        const h = harness(async () => {
            throw new Error("db locked");
        });
        const result = await commitLaunch({
            isTemplate: false,
            meta: { agentId: "row-user" },
            createInstance: h.createInstance,
            setMeta: h.setMeta,
            resync: h.resync,
            warn: () => {},
        });
        expect(h.calls).toEqual(["create", "setMeta:null", "resync"]);
        expect(result).toEqual({ ok: true, instanceId: null });
    });
});

describe("resolveCliBin", () => {
    // Agent3 on 0.57.0 (2026-09-24): the frontend built the CLI path itself as
    // `<global ~/.agentmux>/instances/v<ver>/cli/<p>/node_modules/.bin/<cli>`,
    // but since v0.56.7 the backend installs CLIs under the channel's data dir,
    // and the path had no `.cmd` on Windows. The backend spawns whatever the
    // pane's `cmd` meta says, so every spawn failed "path not found".
    const provider = {
        id: "claude",
        cliCommand: "claude",
        npmPackage: "@anthropic-ai/claude-code",
        pinnedVersion: "latest",
        windowsInstallCommand: "irm https://example/install.ps1 | iex",
        unixInstallCommand: "curl -fsSL https://example/install.sh | bash",
    } as unknown as ProviderDefinition;
    const channelCli = String.raw`C:\Users\u\.agentmux\channels\local-main-x\versions\0.57.0\data\instances\v0.57.0\cli\claude/node_modules/.bin/claude.cmd`;

    beforeEach(() => {
        resolveCli.mockReset();
        resolveCliImpl = null;
    });

    it("returns the path the backend resolved, not one built from the host's home dir", async () => {
        resolveCli.mockResolvedValue({ cli_path: channelCli, version: "2.1.280", source: "local_install" });
        await expect(resolveCliBin(provider, "block-1")).resolves.toBe(channelCli);
    });

    it("asks ResolveCli with the provider's install fields and the pane's block id", async () => {
        resolveCli.mockResolvedValue({ cli_path: channelCli, version: "x", source: "local_install" });
        await resolveCliBin(provider, "block-1");
        expect(resolveCli).toHaveBeenCalledTimes(1);
        const [, data, opts] = resolveCli.mock.calls[0];
        expect(data).toEqual({
            provider_id: "claude",
            cli_command: "claude",
            npm_package: "@anthropic-ai/claude-code",
            pinned_version: "latest",
            windows_install_command: provider.windowsInstallCommand,
            unix_install_command: provider.unixInstallCommand,
            block_id: "block-1",
            notice_block_id: "block-1",
            agent_id: undefined,
        });
        // A first launch may npm-install; same budget as launch-flow.ts.
        expect(opts).toEqual({ timeout: 300000 });
    });

    it("sends CLI notices to the pane being launched, for the agent being launched", async () => {
        // A quick fork resolves from its source pane but launches into a new
        // one, before that pane's agentId meta exists (cli_notice.rs).
        resolveCli.mockResolvedValue({ cli_path: channelCli, version: "x", source: "local_install" });
        await resolveCliBin(provider, "source-block", "fork-block", "agent-uid");
        const [, data] = resolveCli.mock.calls[0];
        expect(data).toMatchObject({ block_id: "source-block", notice_block_id: "fork-block", agent_id: "agent-uid" });
    });

    it("throws instead of returning an empty path", async () => {
        resolveCli.mockResolvedValue({ cli_path: "", version: "", source: "" });
        await expect(resolveCliBin(provider, "block-1")).rejects.toThrow(/no CLI path/);
    });

    it("propagates a backend failure (e.g. CLI missing and not installable)", async () => {
        resolveCliImpl = async () => {
            throw new Error('{"code":"AMX-CLI-001"}');
        };
        let caught: unknown = null;
        try {
            await resolveCliBin(provider, "block-1");
        } catch (e) {
            caught = e;
        }
        expect(String(caught)).toContain("AMX-CLI-001");
    });

    // ReAgent P1 on #3939: a quick fork resolves the CLI with the source pane's
    // block id but launches into another block; the `cli` phase belongs to
    // the launch target's [agent-open] trace, not the source pane's.
    it("marks the cli phase on the trace block, not the ResolveCli block", async () => {
        const trace = await import("./open-trace");
        const lines: string[] = [];
        const savedLog = trace.openTraceEnv.log;
        trace.openTraceEnv.log = (l) => lines.push(l);
        try {
            trace.beginAgentOpen("source-pane", "Src", "my-agents");
            trace.beginAgentOpen("fork-target", "Fork", "my-agents");
            resolveCli.mockResolvedValue({ cli_path: channelCli, version: "x", source: "installed" });
            await resolveCliBin(provider, "source-pane", "fork-target");
            expect(resolveCli.mock.calls[0][1].block_id).toBe("source-pane");
            trace.finishAgentOpen("source-pane", "closed");
            trace.finishAgentOpen("fork-target", "closed");
            expect(lines[0]).toContain('agent="Src"');
            expect(lines[0]).not.toContain("cli=");
            expect(lines[1]).toContain('agent="Fork"');
            expect(lines[1]).toContain("cli_source=installed");
        } finally {
            trace.openTraceEnv.log = savedLog;
            trace.resetAgentOpenTracesForTests();
        }
    });

    it("no longer exports the host-home path builder", () => {
        expect((launchEnv as Record<string, unknown>).resolveCliDir).toBeUndefined();
    });
});

describe("ensureProviderAuthDir", () => {
    it("asks srv (provider.ensureauthdir) for the provider and returns the path", async () => {
        ensureAuthDirRpc.mockResolvedValue({ path: "/home/u/.agentmux/shared/providers/claude" });
        await expect(ensureProviderAuthDir("claude")).resolves.toBe("/home/u/.agentmux/shared/providers/claude");
        expect(ensureAuthDirRpc).toHaveBeenCalledWith(expect.anything(), { provider_id: "claude" });
    });

    it("passes srv's refusal through (an unknown provider is an error, not a path)", async () => {
        ensureAuthDirRpc.mockRejectedValue(new Error("provider.ensureauthdir: unknown provider \"x\""));
        await expect(ensureProviderAuthDir("x")).rejects.toThrow("unknown provider");
    });
});

describe("resolveLaunchRuntime — what the agent remembers sits between a fork and the definition", () => {
    const models = [
        { value: "sonnet", label: "Sonnet", default: true },
        { value: "opus", label: "Opus" },
        { value: "haiku", label: "Haiku" },
    ] as unknown as ProviderModel[];
    const claude = { id: "claude", models } as any;
    const flags = "--model opus --effort max --add-dir /tmp";

    it("keeps an ACP harness's own --model: the pane's model never becomes its flag", () => {
        const pi = { id: "pi", models: undefined, controllerType: "acp" } as any;
        const r = launchEnv.resolveLaunchRuntime("llama3.2:1b", pi, "--model llama3.2:1b", undefined, undefined, false);
        expect(r.paneFlags).toBe("--model llama3.2:1b");
    });

    it("with nothing remembered it is the definition, as before", () => {
        const r = launchEnv.resolveLaunchRuntime(undefined, claude, flags, undefined, undefined);
        expect(r.runtimeConfig).toMatchObject({ model: "opus", effort: "max" });
        expect(r.paneFlags).toBe(flags); // returned exactly as defined
    });

    it("a remembered pick beats the definition's flags, and those flags are taken out of the pane", () => {
        const r = launchEnv.resolveLaunchRuntime(undefined, claude, flags, { model: "sonnet", effort: "low" }, undefined);
        expect(r.runtimeConfig).toMatchObject({ model: "sonnet", effort: "low" });
        expect(r.paneFlags).toBe("--add-dir /tmp");
    });

    it("a setting that was not picked still comes from the definition", () => {
        const r = launchEnv.resolveLaunchRuntime(undefined, claude, flags, { model: "sonnet" }, undefined);
        expect(r.runtimeConfig).toMatchObject({ model: "sonnet", effort: "max" });
        expect(r.paneFlags).toBe("--effort max --add-dir /tmp");
    });

    it("a fork's runtime beats what was remembered, setting by setting", () => {
        const r = launchEnv.resolveLaunchRuntime(undefined, claude, "", { model: "opus", effort: "low" }, { model: "haiku" });
        expect(r.runtimeConfig).toMatchObject({ model: "haiku", effort: "low" });
    });

    it("a choice made when creating the agent beats everything, and the definition's --model cannot override it", () => {
        const r = launchEnv.resolveLaunchRuntime("haiku", claude, "--model opus", { model: "sonnet" }, { model: "opus" });
        expect(r.runtimeConfig.model).toBe("haiku");
        expect(r.paneFlags).toBe("");
    });

    it("Haiku takes no --effort, so the definition's is taken out too", () => {
        const r = launchEnv.resolveLaunchRuntime(undefined, claude, "--effort max", { model: "haiku" }, undefined);
        expect(r.paneFlags).toBe("");
    });

    it("only Claude's flags are judged by the Haiku rule", () => {
        const other = { id: "codex", models: [{ value: "haiku", label: "x" }] } as any;
        const r = launchEnv.resolveLaunchRuntime(undefined, other, "--effort max", { model: "haiku" }, undefined);
        expect(r.paneFlags).toBe("--effort max");
    });

    it("a remembered permission mode takes the definition's mode flag out", () => {
        const r = launchEnv.resolveLaunchRuntime(undefined, claude, "--dangerously-skip-permissions --add-dir /x", { permissionMode: "plan" }, undefined);
        expect(r.runtimeConfig.permissionMode).toBe("plan");
        expect(r.paneFlags).toBe("--add-dir /x");
    });

    // Codex before its account's list is known (SPEC_CODEX_OAUTH_IN_CONNECTORS_AND_EMAIL_LABELS_2026_10_22.md §4).
    it("names no model while the provider's list is unknown and nobody chose one, so the CLI picks", () => {
        const codex = { id: "codex", models: [{ value: "gpt-6-astra", label: "GPT-6-Astra", default: true }] } as any;
        expect(launchEnv.resolveLaunchRuntime(undefined, codex, "", undefined, undefined, false).runtimeConfig.model).toBe("");
        // A model chosen anywhere still holds.
        expect(launchEnv.resolveLaunchRuntime("gpt-6-astra", codex, "", undefined, undefined, false).runtimeConfig.model).toBe("gpt-6-astra");
        expect(launchEnv.resolveLaunchRuntime(undefined, codex, "-m gpt-6-astra", undefined, undefined, false).runtimeConfig.model).toBe("gpt-6-astra");
        expect(launchEnv.resolveLaunchRuntime(undefined, codex, "", { model: "gpt-6-astra" }, undefined, false).runtimeConfig.model).toBe("gpt-6-astra");
        // Known: the list's default, as before.
        expect(launchEnv.resolveLaunchRuntime(undefined, codex, "", undefined, undefined, true).runtimeConfig.model).toBe("gpt-6-astra");
    });
});
