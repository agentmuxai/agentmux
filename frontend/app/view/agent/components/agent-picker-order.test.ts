// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** The order of the New from template cards: A to Z for a new person; what they use, then what is installed, moves up. */

import { describe, expect, it, vi } from "vitest";

vi.mock("../defaults/cli-catalog", () => ({
    getCliCatalogEntry: (provider: string) => ({ claude: { displayName: "Claude Code" }, codex: { displayName: "Codex" } })[provider],
}));

import type { AgentDefinition } from "@/app/store/rpc-api";
import { orderTemplates } from "./agent-picker-order";

const template = (id: string, name: string, provider = id): AgentDefinition =>
    ({ id, name, provider, is_seeded: 1, created_at: 0, updated_at: 0 }) as unknown as AgentDefinition;
const mine = (provider: string, updated_at = 1): AgentDefinition =>
    ({ id: `own-${provider}-${updated_at}`, name: "Mine", provider, is_seeded: 0, created_at: updated_at, updated_at }) as unknown as AgentDefinition;

const cards = [template("pi", "Pi"), template("claude", "Claude (seed)"), template("aider", "aider"), template("codex", "Codex"), template("opencode", "OpenCode")];
const ids = (list: AgentDefinition[]) => list.map((a) => a.id);

describe("orderTemplates", () => {
    it("is A to Z by the shown name, ignoring case, for a person who has used and installed nothing", () => {
        expect(ids(orderTemplates(cards, cards, {}, true))).toEqual(["aider", "claude", "codex", "opencode", "pi"]);
    });

    it("keeps A to Z while the install checks are still coming in", () => {
        const half = { pi: true, opencode: undefined, aider: false, claude: undefined, codex: undefined };
        expect(ids(orderTemplates(cards, cards, half, false))).toEqual(["aider", "claude", "codex", "opencode", "pi"]);
    });

    it("lifts the installed ones, A to Z among themselves, once every check has answered", () => {
        const answered = { pi: true, opencode: false, aider: false, claude: false, codex: true };
        expect(ids(orderTemplates(cards, cards, answered, true))).toEqual(["codex", "pi", "aider", "claude", "opencode"]);
    });

    it("lifts a harness the person has an agent on above the installed ones", () => {
        const answered = { pi: true, opencode: false, aider: false, claude: false, codex: true };
        const agents = [...cards, mine("opencode")];
        expect(ids(orderTemplates(cards, agents, answered, true))).toEqual(["opencode", "codex", "pi", "aider", "claude"]);
    });

    it("puts a used harness up even before the install checks answer, since use does not depend on them", () => {
        expect(ids(orderTemplates(cards, [...cards, mine("pi")], {}, false))[0]).toBe("pi");
    });

    it("orders the used ones by how many agents, then by the latest change, then A to Z", () => {
        const agents = [...cards, mine("pi", 5), mine("pi", 6), mine("codex", 9), mine("claude", 3), mine("aider", 3)];
        // pi has two; codex is the most recent of the single ones; aider and claude tie on both, so A to Z.
        expect(ids(orderTemplates(cards, agents, {}, true)).slice(0, 4)).toEqual(["pi", "codex", "aider", "claude"]);
    });

    it("counts only the person's own agents, never another seeded template, as use", () => {
        expect(ids(orderTemplates(cards, cards, {}, true))[0]).toBe("aider");
    });

    it("does not change the list it is given", () => {
        const before = ids(cards);
        orderTemplates(cards, cards, {}, true);
        expect(ids(cards)).toEqual(before);
    });
});
