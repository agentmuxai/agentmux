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
import { omarchyDefaultEntry, omarchyDefaultNote, omarchyEntries, omarchyTags } from "./agent-picker-omarchy";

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
const found = (agents: OmarchyAgent[], defaultAgent: string | null = null): OmarchyDetectResult => ({ present: true, agents, defaultAgent, version: null, localModels: [] });

describe("omarchyEntries", () => {
    const templates = [template("t-claude", "claude"), template("t-codex", "codex"), template("t-pi", "pi")];

    it("is empty off Omarchy, while unanswered, and when srv says it is not there", () => {
        expect(omarchyEntries(undefined, templates)).toEqual([]);
        expect(omarchyEntries({ present: false, agents: [], defaultAgent: null, version: null, localModels: [] }, templates)).toEqual([]);
        // Even an agent list is ignored when Omarchy is not present.
        expect(omarchyEntries({ present: false, agents: [agent("claude")], defaultAgent: null, version: null, localModels: [] }, templates)).toEqual([]);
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

describe("the person's Omarchy default", () => {
    const templates = [template("t-claude", "claude"), template("t-codex", "codex")];

    it("opens first: the default's card, when AgentMux can run this computer's copy", () => {
        const entries = omarchyEntries(found([agent("claude"), agent("codex", { isDefault: true })], "codex"), templates);
        expect(omarchyDefaultEntry(entries)?.omarchy.id).toBe("codex");
    });

    it("takes nothing when the default's copy can't run, and when there is no default", () => {
        const cannot = omarchyEntries(found([agent("claude"), agent("codex", { isDefault: true, runsFromPath: false })], "codex"), templates);
        expect(omarchyDefaultEntry(cannot)).toBeUndefined();
        const none = omarchyEntries(found([agent("claude"), agent("codex")]), templates);
        expect(omarchyDefaultEntry(none)).toBeUndefined();
    });

    it("says nothing while a listed agent is the default", () => {
        const result = found([agent("claude", { isDefault: true })], "claude");
        expect(omarchyDefaultNote(result, omarchyEntries(result, templates))).toBeUndefined();
    });

    it("says there is none when the person has not chosen one", () => {
        const result = found([agent("claude")], null);
        expect(omarchyDefaultNote(result, omarchyEntries(result, templates))).toEqual({ kind: "none" });
    });

    it("names a default AgentMux can't run, in Omarchy's word", () => {
        const result = found([agent("claude")], "amp");
        expect(omarchyDefaultNote(result, omarchyEntries(result, templates))).toEqual({ kind: "unsupported", name: "amp" });
    });

    it("stays quiet off Omarchy and when no agent is listed", () => {
        expect(omarchyDefaultNote(undefined, [])).toBeUndefined();
        expect(omarchyDefaultNote({ present: false, agents: [], defaultAgent: null, version: null, localModels: [] }, [])).toBeUndefined();
        expect(omarchyDefaultNote(found([], null), [])).toBeUndefined();
    });
});

describe("omarchyTags", () => {
    const title = (a: OmarchyAgent) => omarchyTags(a).at(-1)!.title as string;

    it("says an agent of Claude Code, Codex or Grok uses the sign-in the person already has", () => {
        for (const id of ["claude", "codex", "grok"]) {
            expect(title(agent(id, { signedIn: true }))).toBe("agentPicker.omarchy.signedInHomeTitle");
            expect(title(agent(id))).toBe("agentPicker.omarchy.signInNeededHomeTitle");
        }
        expect(title(agent("pi", { signedIn: true }))).toBe("agentPicker.omarchy.signedInTitle");
        expect(title(agent("pi"))).toBe("agentPicker.omarchy.signInNeededTitle");
    });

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
