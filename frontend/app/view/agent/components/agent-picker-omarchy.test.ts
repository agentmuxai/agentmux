// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { describe, expect, it, vi } from "vitest";

vi.mock("@/app/store/rpc-api", () => ({ RpcApi: { OmarchyDetectCommand: vi.fn() } }));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));
vi.mock("@/app/i18n/i18n", () => ({
    t: (key: string, params?: Record<string, string>) => (params ? `${key} ${JSON.stringify(params)}` : key),
}));

import type { AgentDefinition } from "@/app/store/rpc-api";
import type { OmarchyAgent } from "@/types/rpc/OmarchyAgent";
import type { OmarchyDetectResult } from "@/types/rpc/OmarchyDetectResult";
import { omarchyEntries, omarchyTags } from "./agent-picker-omarchy";

const template = (id: string, provider: string) => ({ id, provider, is_seeded: 1 }) as unknown as AgentDefinition;
const agent = (id: string, over: Partial<OmarchyAgent> = {}): OmarchyAgent => ({
    id,
    providerId: id,
    isDefault: false,
    signedIn: false,
    tierLabel: null,
    runsFromPath: true,
    ...over,
});
const found = (agents: OmarchyAgent[]): OmarchyDetectResult => ({ present: true, agents });

describe("omarchyEntries", () => {
    const templates = [template("t-claude", "claude"), template("t-codex", "codex"), template("t-pi", "pi")];

    it("is empty off Omarchy, while unanswered, and when srv says it is not there", () => {
        expect(omarchyEntries(undefined, templates)).toEqual([]);
        expect(omarchyEntries({ present: false, agents: [] }, templates)).toEqual([]);
        // Even an agent list is ignored when Omarchy is not present.
        expect(omarchyEntries({ present: false, agents: [agent("claude")] }, templates)).toEqual([]);
    });

    it("pairs each agent with the template of its harness", () => {
        const entries = omarchyEntries(found([agent("claude"), agent("codex")]), templates);
        expect(entries.map((e) => [e.omarchy.id, e.template.id])).toEqual([
            ["claude", "t-claude"],
            ["codex", "t-codex"],
        ]);
    });

    it("leaves out an agent whose harness has no template to open", () => {
        const entries = omarchyEntries(found([agent("grok"), agent("claude")]), templates);
        expect(entries.map((e) => e.omarchy.id)).toEqual(["claude"]);
    });

    it("puts Omarchy's default first and keeps the rest in Omarchy's order", () => {
        const entries = omarchyEntries(found([agent("claude"), agent("codex", { isDefault: true }), agent("pi")]), templates);
        expect(entries.map((e) => e.omarchy.id)).toEqual(["codex", "claude", "pi"]);
    });
});

describe("omarchyTags", () => {
    const ids = (a: OmarchyAgent) => omarchyTags(a).map((t) => t.id);

    it("stars the default and says whether Omarchy has the agent signed in", () => {
        expect(ids(agent("claude", { isDefault: true, signedIn: true }))).toEqual(["omarchy-default", "omarchy-signed-in"]);
        expect(ids(agent("claude"))).toEqual(["omarchy-sign-in-needed"]);
    });

    it("names the plan when Omarchy's record has one", () => {
        const [tag] = omarchyTags(agent("claude", { signedIn: true, tierLabel: "Max 5x" }));
        expect(String(tag.label)).toContain("Max 5x");
        const [plain] = omarchyTags(agent("claude", { signedIn: true }));
        expect(String(plain.label)).toBe("agentPicker.omarchy.signedIn");
    });
});
