// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { beforeEach, describe, expect, test, vi } from "vitest";
import { sha256Hex } from "@/util/sha256";
import { formatGlobalBundleBlock, groupProvidersByStartupFilename } from "./global-bundle-model";
import type { Bundle } from "@/app/store/rpc-api";

// docs/specs/SPEC_GLOBAL_MEMORY_SYSTEM_TIER_2026_08_24.md §5 — must mirror
// bundles.rs's format_global_bundle_block fixture-for-fixture.

function ordinary(id: string, name: string, instructions = `rules for ${name}`): Bundle {
    return {
        id,
        name,
        instructions,
        is_global: true,
        is_system: false,
        created_at: 0,
        updated_at: 0,
    } as Bundle;
}

function system(id: string, name: string, instructions = `system rules for ${name}`): Bundle {
    return {
        id,
        name,
        instructions,
        is_global: true,
        is_system: true,
        created_at: 0,
        updated_at: 0,
    } as Bundle;
}

describe("formatGlobalBundleBlock", () => {
    test("system entries render first with the override preamble, ordinary sections after", () => {
        const out = formatGlobalBundleBlock([system("sys-1", "Policy"), ordinary("g-a", "Alpha")]);
        expect(out.startsWith("IMPORTANT: The following AgentMux-controlled instructions")).toBe(true);
        expect(out).toContain("# [AgentMux System] Policy");
        expect(out).toContain("# [Workspace] Alpha");
        expect(out.indexOf("[AgentMux System]")).toBeLessThan(out.indexOf("[Workspace]"));
        expect(out.match(/HIGHEST PRIORITY/g)?.length).toBe(1);
    });

    test("system-only input has the preamble and no [Workspace] section", () => {
        const out = formatGlobalBundleBlock([system("sys-1", "Policy")]);
        expect(out.startsWith("IMPORTANT:")).toBe(true);
        expect(out).not.toContain("[Workspace]");
    });

    test("ordinary-only input has no override preamble", () => {
        const out = formatGlobalBundleBlock([ordinary("g-a", "Alpha")]);
        expect(out).not.toContain("IMPORTANT:");
        expect(out.startsWith("# [Workspace] Alpha")).toBe(true);
    });

    test("empty input returns an empty string", () => {
        expect(formatGlobalBundleBlock([])).toBe("");
    });

    test("sections with blank instructions are excluded from both tiers", () => {
        const out = formatGlobalBundleBlock([system("sys-1", "Policy", "   "), ordinary("g-a", "Alpha")]);
        expect(out).not.toContain("IMPORTANT:");
        expect(out).toBe("# [Workspace] Alpha\n\nrules for Alpha");
    });
});

// GlobalBundleViewModel's section split — mocks RpcApi entirely since the
// constructor fires an unawaited ListBundlesCommand refresh() AND an
// unawaited GetClaudeGlobalConfigCommand fetch, same pattern as
// frontend/app/view/bundle/bundle-model.test.ts.
const listMemoriesMock = vi.fn().mockResolvedValue([]);
const upsertBundleMock = vi.fn().mockResolvedValue({});
const getClaudeGlobalConfigMock = vi.fn().mockResolvedValue({ path: "/home/user/.agentmux/shared/providers/claude/CLAUDE.md", content: null, exists: false });
vi.mock("@/app/store/rpc-api", () => ({
    RpcApi: {
        ListBundlesCommand: (...args: unknown[]) => listMemoriesMock(...args),
        GetClaudeGlobalConfigCommand: (...args: unknown[]) => getClaudeGlobalConfigMock(...args),
        UpsertBundleCommand: (...args: unknown[]) => upsertBundleMock(...args),
    },
}));

// SPEC_ARMORY_REACTIVE_UPDATES_2026_09_02.md — same hub pattern
// bundle-skill-model.test.ts uses.
const mpsHub = vi.hoisted(() => ({ handlers: new Map<string, (e: unknown) => void>() }));
vi.mock("@/app/store/mps", async () => {
    const { isNoPayloadMuxEvent } = await vi.importActual<typeof import("@/app/store/mps-events.generated")>("@/app/store/mps-events.generated");
    const mock = {
        muxEventSubscribe: vi.fn((sub: { eventType: string; handler: (e: unknown) => void }) => {
            mpsHub.handlers.set(sub.eventType, sub.handler);
            return () => mpsHub.handlers.delete(sub.eventType);
        }),
    };
    // As the real onMuxEvent: a typed subscription is a muxEventSubscribe whose handler gets the data.
    const onMuxEvent = (eventType: string, handler: (data: unknown, event: unknown) => void, scope?: string) =>
        (mock.muxEventSubscribe as (sub: unknown) => () => void)({ eventType, scope, handler: (e: any) => { if (e?.data != null) handler(e.data, e); else if (isNoPayloadMuxEvent(eventType)) handler(null, e); } } as any);
    return { ...mock, onMuxEvent };
});

describe("GlobalBundleViewModel system/ordinary split", () => {
    beforeEach(() => {
        listMemoriesMock.mockClear();
        listMemoriesMock.mockResolvedValue([]);
        getClaudeGlobalConfigMock.mockClear();
        getClaudeGlobalConfigMock.mockResolvedValue({ path: "/home/user/.agentmux/shared/providers/claude/CLAUDE.md", content: null, exists: false });
        mpsHub.handlers.clear();
    });

    // SPEC_ARMORY_REACTIVE_UPDATES_2026_09_02.md
    test("subscribes to memories:changed and refreshes on it; unsubscribes on dispose", async () => {
        const { GlobalBundleViewModel } = await import("./global-bundle-model");
        const model = new GlobalBundleViewModel();
        await Promise.resolve();
        listMemoriesMock.mockClear();

        mpsHub.handlers.get("memories:changed")?.({});
        await Promise.resolve();
        expect(listMemoriesMock).toHaveBeenCalledTimes(1);

        model.dispose();
        expect(mpsHub.handlers.has("memories:changed")).toBe(false);
    });

    test("systemSectionsAtom and ordinarySectionsAtom partition allAtom without overlap", async () => {
        const { GlobalBundleViewModel } = await import("./global-bundle-model");
        const rows = [system("sys-1", "Policy"), ordinary("g-a", "Alpha"), ordinary("g-b", "Beta")];
        listMemoriesMock.mockResolvedValue(rows);

        const model = new GlobalBundleViewModel();
        await model.refresh();

        const systemIds = model.systemSectionsAtom().map((m) => m.id);
        const ordinaryIds = model.ordinarySectionsAtom().map((m) => m.id);
        expect(systemIds).toEqual(["sys-1"]);
        expect(ordinaryIds.sort()).toEqual(["g-a", "g-b"]);
        // No id appears in both lists.
        expect(systemIds.some((id) => ordinaryIds.includes(id))).toBe(false);
    });

    test("sectionsAtom (combined) still includes both tiers", async () => {
        const { GlobalBundleViewModel } = await import("./global-bundle-model");
        const rows = [system("sys-1", "Policy"), ordinary("g-a", "Alpha")];
        listMemoriesMock.mockResolvedValue(rows);

        const model = new GlobalBundleViewModel();
        await model.refresh();

        expect(model.sectionsAtom().map((m) => m.id).sort()).toEqual(["g-a", "sys-1"]);
    });

    // docs/specs/SPEC_PROVIDER_AWARE_STARTUP_INSTRUCTIONS_2026_08_24.md §7:
    // filenameGroupsAtom/noFileProvidersAtom are static (derived from the
    // PROVIDERS catalog, not per-workspace agent data), so an empty
    // ListBundlesCommand response (the beforeEach default) is fine here.
    test("filenameGroupsAtom groups providers by resolved startup-instructions filename", async () => {
        const { GlobalBundleViewModel } = await import("./global-bundle-model");
        const model = new GlobalBundleViewModel();
        await model.refresh();

        const groups = model.filenameGroupsAtom();
        const byFilename = Object.fromEntries(groups.map((g) => [g.filename, g.providerNames]));
        expect(byFilename["CLAUDE.md"].sort()).toEqual(["Claude Code"]);
        expect(byFilename["GEMINI.md"].sort()).toEqual(["Gemini CLI"]);
        expect(byFilename["AGENTS.md"].sort()).toEqual(
            ["Codex CLI", "GitHub Copilot CLI", "Pi", "OpenCode", "Grok Build", "DeepSeek Harness", "Muse Code", "Hermes Agent", "Antigravity CLI"].sort()
        );
        // A harness removed from the catalog must not appear in any group.
        expect(byFilename["QWEN.md"]).toBeUndefined();
        expect(groups.some((g) => g.providerNames.includes("Kimi Code CLI"))).toBe(false);
    });

    test("noFileProvidersAtom is empty: every catalog provider has a startup file", async () => {
        const { GlobalBundleViewModel } = await import("./global-bundle-model");
        const model = new GlobalBundleViewModel();
        await model.refresh();

        expect(model.noFileProvidersAtom()).toEqual([]);
    });

    // docs/specs/SPEC_SURFACE_CLAUDE_GLOBAL_CONFIG_2026_08_24.md §4.
    test("claudeGlobalConfigAtom starts null and populates from GetClaudeGlobalConfigCommand", async () => {
        getClaudeGlobalConfigMock.mockResolvedValue({
            path: "/home/user/.agentmux/shared/providers/claude/CLAUDE.md",
            content: "# Global rules\n",
            exists: true,
        });
        const { GlobalBundleViewModel } = await import("./global-bundle-model");
        const model = new GlobalBundleViewModel();

        expect(model.claudeGlobalConfigAtom()).toBeNull();
        await Promise.resolve();
        await Promise.resolve();

        expect(model.claudeGlobalConfigAtom()).toEqual({
            path: "/home/user/.agentmux/shared/providers/claude/CLAUDE.md",
            content: "# Global rules\n",
            exists: true,
        });
    });

    test("claudeGlobalConfigAtom stays null (not an error) when the fetch rejects", async () => {
        getClaudeGlobalConfigMock.mockRejectedValue(new Error("boom"));
        const { GlobalBundleViewModel } = await import("./global-bundle-model");
        const model = new GlobalBundleViewModel();
        await Promise.resolve();
        await Promise.resolve();

        expect(model.claudeGlobalConfigAtom()).toBeNull();
        // Doesn't surface through the unrelated Global Memory error banner —
        // this is a supplementary display, not something that should make
        // the rest of the tab look broken if it fails.
        expect(model.errorAtom()).toBeNull();
    });

    // The former sibling assertion here — that a rejected ~/.claude host-config
    // fetch couldn't clear or block this atom — went away with the host block
    // itself (SPEC_ARMORY_DROP_HOST_CLI_CONFIG_BLOCK_2026_09_01.md). Only the
    // shared-provider config, the dir a spawned agent actually launches with,
    // is surfaced now.
    test("the shared-provider-config atom populates from GetClaudeGlobalConfigCommand", async () => {
        getClaudeGlobalConfigMock.mockResolvedValue({
            path: "/home/user/.agentmux/shared/providers/claude/CLAUDE.md",
            content: "# Shared rules\n",
            exists: true,
        });
        const { GlobalBundleViewModel } = await import("./global-bundle-model");
        const model = new GlobalBundleViewModel();
        await Promise.resolve();
        await Promise.resolve();

        expect(model.claudeGlobalConfigAtom()).toEqual({
            path: "/home/user/.agentmux/shared/providers/claude/CLAUDE.md",
            content: "# Shared rules\n",
            exists: true,
        });
    });
});

describe("groupProvidersByStartupFilename", () => {
    test("excludes providers with no confirmed startup-instructions filename", () => {
        const groups = groupProvidersByStartupFilename();
        const allProviderNames = groups.flatMap((g) => g.providerNames);
        expect(allProviderNames).not.toContain("Kimi Code CLI");
    });

    test("every group has at least one provider name", () => {
        for (const group of groupProvidersByStartupFilename()) {
            expect(group.providerNames.length).toBeGreaterThan(0);
        }
    });
});

describe("Remove from Global Memory", () => {
    test("changes only the flag: the entry is sent as it is now, with its base", async () => {
        const { GlobalBundleViewModel } = await import("./global-bundle-model");
        listMemoriesMock.mockResolvedValue([ordinary("g-a", "Alpha")]);
        const model = new GlobalBundleViewModel();
        await model.refresh();
        const newer = { ...ordinary("g-a", "Alpha"), instructions: "written since" };
        listMemoriesMock.mockResolvedValue([newer]);
        upsertBundleMock.mockClear();

        await model.remove("g-a");

        expect(upsertBundleMock.mock.calls[0][1]).toMatchObject({
            instructions: "written since",
            is_global: false,
            base_sha256: await sha256Hex("Alpha\0written since"),
        });
    });
});
