// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { describe, expect, it } from "vitest";

import type { AgentDefinition } from "@/app/store/rpc-api";

import { AGENT_CHOICES_MAX, agentChoices } from "./drone-agent-choices";

const agent = (slug: string, name: string, over: Partial<AgentDefinition> = {}): AgentDefinition =>
    ({ id: `id-${slug}`, slug, name, provider: "claude", is_seeded: 0, ...over }) as AgentDefinition;

const list = [agent("korp", "Korp"), agent("fenn", "Fenn"), agent("agenty", "AgentY"), agent("seed", "Seeded", { is_seeded: 1 })];

describe("agentChoices", () => {
    it("offers every agent of the person's own, by name, when nothing is typed", () => {
        expect(agentChoices(list, "", "slug").map((c) => c.name)).toEqual(["AgentY", "Fenn", "Korp"]);
    });

    it("filters as the person types, names that start with the text before names that hold it", () => {
        expect(agentChoices(list, "en", "slug").map((c) => c.name)).toEqual(["AgentY", "Fenn"]);
        const more = [agent("joanna", "Joanna"), agent("ann", "Ann")];
        expect(agentChoices(more, "an", "slug").map((c) => c.name)).toEqual(["Ann", "Joanna"]);
        expect(agentChoices(list, "KOR", "slug").map((c) => c.name)).toEqual(["Korp"]);
        expect(agentChoices(list, "zzz", "slug")).toEqual([]);
    });

    it("writes the agent's id, or its name when the field takes a name", () => {
        expect(agentChoices(list, "agenty", "slug")[0].value).toBe("agenty");
        expect(agentChoices(list, "agenty", "name")[0].value).toBe("AgentY");
    });

    it("leaves out AgentMux's own seeded agents, and shows at most a handful", () => {
        expect(agentChoices(list, "seed", "slug")).toEqual([]);
        const many = Array.from({ length: 30 }, (_, i) => agent(`a${i}`, `Agent ${i}`));
        expect(agentChoices(many, "", "slug")).toHaveLength(AGENT_CHOICES_MAX);
    });
});
