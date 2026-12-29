// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { describe, expect, it } from "vitest";
import en from "@/app/i18n/locales/en.json";
import { agentsShown, AGENTS_SHOWN, groupLabel, groupsAnswerOf, levelKey, levelTone, runnerLabel } from "./dream-groups-model";

const answer = {
    groups: [
        {
            id: "muse",
            name: "",
            preview: {
                count: 10,
                agents: Array.from({ length: 10 }, (_, i) => ({ id: `a${i}`, name: `Agent ${i}` })),
                dreams_here: [{ id: "a0", also: ["all"] }],
            },
            proposers: [{ id: "bedrock-haiku", kind: "route", route: "bedrock", model: "haiku", level: "private" }],
            checkers: [{ id: "chk", kind: "route", route: "openrouter", model: "gpt-oss", level: "limited" }],
        },
    ],
    never: ["agent-x", ""],
    error: null,
};

describe("dream groups model", () => {
    it("reads a group with its runners and who dreams under it", () => {
        const a = groupsAnswerOf(answer);
        expect(a.error).toBeNull();
        expect(a.never).toEqual(["agent-x"]);
        const g = a.groups[0];
        expect(groupLabel(g)).toBe("muse");
        expect(g.picked).toBe(10);
        expect(g.dreamsHere).toEqual([{ id: "a0", also: ["all"] }]);
        expect(runnerLabel(g.proposers[0])).toBe("bedrock · haiku");
        expect(g.checkers[0].level).toBe("limited");
    });

    it("lists the first agents and says how many are left out", () => {
        const g = groupsAnswerOf(answer).groups[0];
        const { shown, more } = agentsShown(g);
        expect(shown).toHaveLength(AGENTS_SHOWN);
        expect(more).toBe(2);
    });

    it("says which picked agents dream under the group, which under another and which never do", () => {
        const picked = (...ids: string[]) => ids.map((id) => ({ id, name: id.toUpperCase() }));
        const { groups } = groupsAnswerOf({
            groups: [
                {
                    id: "all",
                    name: "Everyone",
                    preview: { count: 3, agents: picked("away", "quiet", "stays"), dreams_here: [{ id: "stays", also: [] }] },
                },
                { id: "muse", name: "", preview: { count: 1, agents: picked("away"), dreams_here: [{ id: "away", also: ["all"] }] } },
            ],
        });
        // Those who dream here come first, so the card's short list names them.
        expect(agentsShown(groups[0], groups).shown.map((a) => [a.id, a.here, a.elsewhere])).toEqual([
            ["stays", true, null],
            ["away", false, "muse"],
            ["quiet", false, null],
        ]);
        expect(agentsShown(groups[1], groups).shown.map((a) => [a.id, a.here])).toEqual([["away", true]]);
    });

    it("reads an error and anything missing without throwing", () => {
        expect(groupsAnswerOf({ groups: [], error: "dreams:groups: a group has no id" }).error).toContain("no id");
        expect(groupsAnswerOf(null)).toEqual({ groups: [], never: [], error: null });
        expect(groupsAnswerOf({ groups: [{}] }).groups[0].proposers).toEqual([]);
    });

    it("tones the privacy levels so the lower ones stand out", () => {
        expect(levelTone("private")).toBe("ok");
        expect(levelTone("trusted")).toBe("neutral");
        expect(levelTone("limited")).toBe("warn");
        expect(levelTone("")).toBe("warn");
        expect(levelKey("private")).toBe("memory.dreams.groups.level.private");
    });

    it("writes every placeholder in its strings the way t() fills it, with double braces", () => {
        const strings = Object.entries(en as Record<string, string>).filter(([key]) => key.startsWith("memory.dreams.groups."));
        expect(strings.length).toBeGreaterThan(5);
        for (const [key, text] of strings) {
            expect(text.replace(/\{\{\w+\}\}/g, ""), key).not.toMatch(/[{}]/);
        }
    });
});
